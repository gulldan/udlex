//! Compilation, format migration, and source pruning.

use std::collections::BTreeMap;
use std::path::Path;

use indexmap::IndexSet;
use yada::builder::DoubleArrayBuilder;

use super::super::codec::table_codec;
use super::super::{
    Codec, DEFAULT_TRAFFIC, DEFAULT_TRAFFIC_PARADIGM, ENTITY_ENCODING, Error, FORMAT_VERSION,
    GENERATIONS, Lexicon, MODEL_FILES, Meta, NORMALIZATION, PHRASE_CODEC, Result, SOURCES,
    build_phrase_table, file_integrity, read_metadata, resolve_generation, runtime_files,
    validate_meta,
};
use super::identity::{content_generation_id, render_meta};
use super::lookup::{PreparedTable, prepare_table};
use super::source::{
    StringTable, apply_compaction, plan_compaction, read_rows, read_text_rows, stored_string_count,
};
use super::writer::{GenerationWriter, remove, write_file};
use crate::format::{FormatRange, LookupTableKind};
use crate::secure_fs::{OpenRegularError, StabilityError};

/// The share of tokens that reaches one lookup table: 1 for `exact`, else the
/// measured `traffic`, else a default by training source.
fn probe_share(meta: &serde_json::Value, table: LookupTableKind, path: &Path) -> Result<f64> {
    if table == LookupTableKind::Exact {
        return Ok(1.0);
    }
    let name = table.name();
    if let Some(measured) = meta
        .get("traffic")
        .and_then(|traffic| traffic.get(name))
        .and_then(serde_json::Value::as_f64)
    {
        if measured.is_finite() && (0.0..=1.0).contains(&measured) {
            return Ok(measured);
        }
        return Err(Error::Invalid {
            path: path.to_owned(),
            message: format!("traffic.{name} must be finite and in 0..=1, got {measured}"),
        });
    }
    // A corpus-trained lexicon's source is "<treebank>.train"; anything else
    // ("unimorph/tgl", "wiktionary/sah") means external paradigms.
    let corpus_trained = meta
        .get("source")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|source| source.rsplit('.').next() == Some("train"));
    if corpus_trained {
        Ok(DEFAULT_TRAFFIC)
    } else {
        Ok(DEFAULT_TRAFFIC_PARADIGM)
    }
}

/// Builds one double array and writes it, returning whether anything was
/// written; an empty table removes any stale file instead.
fn write_trie(destination: &Path, keyset: &[(&[u8], u32)]) -> Result<bool> {
    if keyset.is_empty() {
        remove(destination)?;
        return Ok(false);
    }
    let bytes = DoubleArrayBuilder::build(keyset).map_err(|source| Error::Trie {
        path: destination.to_owned(),
        source,
    })?;
    write_file(destination, &bytes)?;
    Ok(true)
}

/// What [`compile`] did to one lexicon directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compiled {
    /// How many lookup tables were written.
    pub tables: usize,
    /// Whether the builder's sources were there to compile from; `false`
    /// means the existing generation was only validated.
    pub from_sources: bool,
}

/// Whether a lexicon directory still holds the builder's sources.
///
/// # Errors
///
/// Returns [`Error::Sources`] when some are there and some are not.
fn has_sources(directory: &Path) -> Result<bool> {
    let missing: Vec<&str> = SOURCES
        .into_iter()
        .filter(|name| !directory.join(name).exists())
        .collect();
    match missing.len() {
        0 => Ok(true),
        // Format-3 sources predate the phrase table; migration synthesises it.
        1 if missing == ["phrases.tsv"] => Ok(true),
        count if count == SOURCES.len() => Ok(false),
        _ => Err(Error::Sources {
            path: directory.to_owned(),
            missing: missing.join(", "),
        }),
    }
}

impl GenerationWriter {
    /// Compiles the staged sources and opens the result as a reader would.
    fn compile_staged(&mut self) -> Result<(Compiled, String)> {
        let meta_path = self.directory().join("meta.json");
        let mut meta: serde_json::Value = serde_json::from_str(&read_metadata(&meta_path)?)
            .map_err(|source| Error::Meta {
                path: meta_path.clone(),
                source,
            })?;
        let strings_path = self.directory().join("strings.txt");
        let mut strings = StringTable::normalise(&strings_path, &strings_path)?;
        // Long-key-only lemmas move to the pool's tail before any table stores
        // an ID, so `prune` can cut them. An unreadable source skips this and
        // fails below, in the documented error order.
        if let Ok(Some(plan)) = plan_compaction(self.directory(), &strings) {
            apply_compaction(self.directory(), &mut strings, &plan)?;
        }
        // The identity covers every file in the directory, so it is taken
        // before a table is prepared there under a temporary name.
        let generation = content_generation_id(self.directory(), &meta, "compiled-source", &[])?;
        self.assign_generation(generation);
        let external =
            probe_share(&meta, LookupTableKind::External, &meta_path).and_then(|traffic| {
                prepare_table(
                    self.directory(),
                    LookupTableKind::External,
                    &strings,
                    traffic,
                )
            });
        let prepared_external = match external {
            Ok(prepared) => prepared,
            Err(external_error) => {
                // External is prepared first, but an invalid exact/lower source
                // must still win the diagnostic.
                for table in [LookupTableKind::Exact, LookupTableKind::Lower] {
                    let traffic = probe_share(&meta, table, &meta_path)?;
                    drop(prepare_table(self.directory(), table, &strings, traffic)?);
                }
                return Err(external_error);
            }
        };
        let generation = self.id().to_owned();
        let outcome = compile_generation(
            self.directory(),
            &mut meta,
            &generation,
            &strings,
            prepared_external,
        )?;
        Lexicon::open(self.directory())?;
        Ok((outcome, generation))
    }

    /// Compiles and validates an immutable generation without changing readers.
    pub(crate) fn compile_and_seal(mut self) -> Result<(Compiled, String)> {
        let outcome = self.compile_staged()?;
        self.seal()?;
        Ok(outcome)
    }

    /// Compiles this private source generation, validates the complete leaf,
    /// and only then changes the root pointer.
    pub(crate) fn compile_and_publish_identified(mut self) -> Result<(Compiled, String)> {
        let outcome = self.compile_staged()?;
        self.publish()?;
        Ok(outcome)
    }

    pub(crate) fn compile_and_publish(self) -> Result<Compiled> {
        self.compile_and_publish_identified()
            .map(|(outcome, _generation)| outcome)
    }

    /// Rebuilds the hot tables of a copied older generation and publishes it
    /// under the current format; see [`compile`].
    fn migrate_and_publish(mut self) -> Result<Compiled> {
        let meta_path = self.directory().join("meta.json");
        let mut meta: serde_json::Value = serde_json::from_str(&read_metadata(&meta_path)?)
            .map_err(|source| Error::Meta {
                path: meta_path.clone(),
                source,
            })?;
        let strings_path = self.directory().join("strings.txt");
        let strings = StringTable::normalise(&strings_path, &strings_path)?;
        // An inline external table outlived its compacted source, so it is
        // bound into the identity exactly as a fresh compile binds it.
        let inline_external =
            Codec::Inline.file(self.directory(), LookupTableKind::External.name());
        let external_identity = inline_external
            .exists()
            .then(|| file_integrity(&inline_external))
            .transpose()?;
        let derived = external_identity
            .as_ref()
            .map(|integrity| vec![("external.inline", integrity)])
            .unwrap_or_default();
        let generation =
            content_generation_id(self.directory(), &meta, "compiled-source", &derived)?;
        self.assign_generation(generation);
        let generation = self.id().to_owned();
        let outcome = migrate_generation(self.directory(), &mut meta, &generation, &strings)?;
        Lexicon::open(self.directory())?;
        self.publish()?;
        Ok(outcome)
    }
}

/// Recompiles `exact` and `lower` under the current codec and carries every
/// other table, count and codec of the copied generation forward.
fn migrate_generation(
    directory: &Path,
    meta: &mut serde_json::Value,
    generation: &str,
    strings: &StringTable,
) -> Result<Compiled> {
    let retained = |key: &str| {
        meta.get(key)
            .and_then(serde_json::Value::as_object)
            .cloned()
            .unwrap_or_default()
    };
    let mut codecs = retained("codecs");
    let mut entries = retained("entries");
    initialise_generation_meta(meta, directory, generation)?;
    let mut compiled = 0_usize;
    for table in [LookupTableKind::Exact, LookupTableKind::Lower] {
        let name = table.name();
        let traffic = probe_share(meta, table, &directory.join("meta.json"))?;
        let prepared = prepare_table(directory, table, strings, traffic)?;
        entries.insert(
            name.to_owned(),
            u64::try_from(prepared.entries()).unwrap_or(u64::MAX).into(),
        );
        codecs.remove(name);
        if let Some(codec) = prepared.install(directory, table)? {
            codecs.insert(name.to_owned(), codec.name().into());
            compiled = compiled.saturating_add(1);
        }
    }
    install_table_manifest(meta, directory, codecs, entries)?;
    manifest_generation_files(meta, directory, generation)?;
    Ok(Compiled {
        tables: compiled,
        from_sources: true,
    })
}

/// Starts a writer on a lexicon that exists. Any other directory stays
/// untouched: a writer creates its lock and its staging directory there.
fn begin_rewrite(root: &Path) -> Result<GenerationWriter> {
    read_metadata(&resolve_generation(root)?.directory.join("meta.json"))?;
    GenerationWriter::begin(root)
}

/// Compiles the sorted TSV files a build produced into lookup tables,
/// recording each table's codec under `codecs` in `meta.json`.
///
/// A current compiled generation is only validated. An older one gets every table
/// anew, or, if it is of format 4, `exact` and `lower` alone. Learned models stay as
/// they are. Strings no compiled table stores an ID for leave `strings.txt` or move
/// to its end, where [`prune`] cuts them.
///
/// # Errors
///
/// Returns an error when a source is unreadable, a destination cannot be
/// written, only part of the sources is there, or the bundle declares a format
/// outside [`FormatRange::COMPILE`]. What it writes is always
/// [`FORMAT_VERSION`], so compiling an accepted older source migrates it.
pub fn compile(directory: impl AsRef<Path>) -> Result<Compiled> {
    let root = directory.as_ref();
    let writer = begin_rewrite(root)?;
    // Resolve only after taking the writer lock, so `current` cannot move.
    let resolved = resolve_generation(root)?;
    let source_directory = resolved.directory;
    let source_meta_path = source_directory.join("meta.json");
    let meta: serde_json::Value = serde_json::from_str(&read_metadata(&source_meta_path)?)
        .map_err(|source| Error::Meta {
            path: source_meta_path.clone(),
            source,
        })?;
    let declared = u32::try_from(
        meta.get("format_version")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0),
    )
    .unwrap_or(u32::MAX);
    if !FormatRange::COMPILE.accepts(declared) {
        return Err(Error::Format {
            path: source_directory,
            found: declared,
            supported: FormatRange::COMPILE,
        });
    }
    if declared == 3 && source_directory.join("phrases.tsv").exists() {
        return Err(Error::Invalid {
            path: source_directory.join("phrases.tsv"),
            message: "format-3 did not define phrase patterns; remove the non-standard source or rebuild it with a format-4 writer"
                .to_owned(),
        });
    }
    if FormatRange::READ.accepts(declared)
        && meta
            .get("entity_encoding")
            .and_then(serde_json::Value::as_str)
            != Some(ENTITY_ENCODING)
    {
        return Err(Error::Invalid {
            path: source_meta_path,
            message: format!(
                "entity_encoding must be {ENTITY_ENCODING:?}; legacy format-3 entity tables are ambiguous and must be rebuilt"
            ),
        });
    }
    let compiled_before = meta
        .get("files")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|files| !files.is_empty());
    // Already a current generation rather than a source tree to migrate.
    if declared == FORMAT_VERSION && compiled_before {
        Lexicon::open(root)?;
        return Ok(Compiled {
            tables: 0,
            from_sources: false,
        });
    }
    if !has_sources(&source_directory)? {
        // A no-source directory is a no-op only if the generation opens.
        Lexicon::open(root)?;
        return Ok(Compiled {
            tables: 0,
            from_sources: false,
        });
    }

    let staging = writer.directory().to_owned();
    for name in SOURCES {
        let source = source_directory.join(name);
        if name == "phrases.tsv" && !source.exists() {
            write_file(&staging.join(name), b"")?;
        } else {
            copy_regular(&source, &staging.join(name))?;
        }
    }
    copy_regular(
        &source_directory.join("strings.txt"),
        &staging.join("strings.txt"),
    )?;
    copy_models(&meta, &source_directory, &staging)?;
    write_file(&staging.join("meta.json"), &render_meta(&meta))?;
    if compiled_before && declared == 4 {
        // Keep every compiled table but the hot ones; `external.tsv` cannot be
        // recompiled after inline compaction renumbered the other sources.
        let old: Meta = serde_json::from_value(meta).map_err(|source| Error::Meta {
            path: source_directory.join("meta.json"),
            source,
        })?;
        for name in runtime_files(&old, &source_directory)? {
            if name.starts_with("exact.") || name.starts_with("lower.") || name == "strings.txt" {
                continue;
            }
            copy_regular(&source_directory.join(&name), &staging.join(&name))?;
        }
        return writer.migrate_and_publish();
    }
    writer.compile_and_publish()
}

/// Publishes a copy of the active generation without its sources, then deletes
/// the sources of all others. Returns whether there were any.
///
/// The tables of the others stay: a program that is just loading opens them by
/// path, and one that runs udlex 1.0 does so even later.
///
/// # Errors
///
/// Returns an error when the active generation is invalid, its source set is
/// partial, a runtime file is not regular, publication fails, or a source
/// cannot be deleted.
pub fn prune(directory: impl AsRef<Path>) -> Result<bool> {
    let root = directory.as_ref();
    let mut writer = begin_rewrite(root)?;
    let resolved = resolve_generation(root)?;
    // Verify hashes and table cross-references before copying anything.
    Lexicon::open(root)?;
    if !has_sources(&resolved.directory)? {
        return delete_sources(root);
    }
    let meta_path = resolved.directory.join("meta.json");
    let mut value: serde_json::Value =
        serde_json::from_str(&read_metadata(&meta_path)?).map_err(|source| Error::Meta {
            path: meta_path.clone(),
            source,
        })?;
    let meta: Meta = serde_json::from_value(value.clone()).map_err(|source| Error::Meta {
        path: meta_path,
        source,
    })?;
    for name in runtime_files(&meta, &resolved.directory)? {
        copy_regular(
            &resolved.directory.join(&name),
            &writer.directory().join(name),
        )?;
    }
    copy_models(&value, &resolved.directory, writer.directory())?;
    truncate_pool(&resolved.directory, writer.directory(), &meta, &mut value)?;
    let generation = content_generation_id(writer.directory(), &value, "runtime-only", &[])?;
    writer.assign_generation(generation);
    value
        .as_object_mut()
        .ok_or_else(|| Error::Invalid {
            path: resolved.directory.join("meta.json"),
            message: "metadata root must be a JSON object".to_owned(),
        })?
        .insert("generation".to_owned(), writer.id().into());
    write_file(&writer.directory().join("meta.json"), &render_meta(&value))?;
    Lexicon::open(writer.directory())?;
    // The writer keeps the lock, so nobody compiles from what is deleted.
    let _writer = writer.publish()?;
    delete_sources(root)
}

/// Deletes the sources in every generation of a lexicon whose active one has
/// none, and returns whether there were any.
fn delete_sources(root: &Path) -> Result<bool> {
    let generations = root.join(GENERATIONS);
    let failed = |source| Error::Io {
        path: generations.clone(),
        source,
    };
    // Before there were generations, the root itself held a lexicon.
    let mut directories = Vec::new();
    if root.join("meta.json").exists() {
        directories.push(root.to_owned());
    }
    for entry in std::fs::read_dir(&generations).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        if entry.file_type().map_err(failed)?.is_dir() {
            directories.push(entry.path());
        }
    }
    let mut deleted = false;
    for directory in directories {
        for source in SOURCES.map(|name| directory.join(name)) {
            deleted |= source.exists();
            remove(&source)?;
        }
    }
    Ok(deleted)
}

/// Cuts the pool's tail that only long `hybrid` keys and automata of lemmas
/// referenced: they carry the lemma, and without sources the bundle never recompiles.
fn truncate_pool(
    sources: &Path,
    target: &Path,
    meta: &Meta,
    value: &mut serde_json::Value,
) -> Result<()> {
    // A table carried over from an older format names the lemmas of long keys too.
    let names_all = |file: &String| {
        ["exact.", "lower.", "external."]
            .iter()
            .any(|table| file.starts_with(table))
            && ![".hybrid", ".inline"]
                .iter()
                .any(|codec| file.ends_with(codec))
    };
    if meta.files.keys().any(names_all) {
        return Ok(());
    }
    let meta_path = sources.join("meta.json");
    let count = meta
        .entries
        .get("strings")
        .and_then(|&count| usize::try_from(count).ok())
        .ok_or_else(|| Error::Invalid {
            path: meta_path.clone(),
            message: "metadata declares no string count".to_owned(),
        })?;
    let external = table_codec(&meta.codecs, sources, "external")?;
    let kept = stored_string_count(sources, count, external)?;
    if kept >= count {
        return Ok(());
    }
    let read = |path: &Path| {
        std::fs::read(path).map_err(|source| Error::Io {
            path: path.to_owned(),
            source,
        })
    };
    let index_path = target.join("strings.idx");
    let blob_path = target.join("strings.txt");
    let index = read(&index_path)?;
    let blob = read(&blob_path)?;
    let width = size_of::<u32>();
    let end = kept.saturating_add(1).saturating_mul(width);
    let cut = index
        .get(end.saturating_sub(width)..end)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u32::from_le_bytes)
        .and_then(|cut| usize::try_from(cut).ok())
        .and_then(|cut| blob.get(..cut).zip(index.get(..end)))
        .ok_or_else(|| Error::Invalid {
            path: index_path.clone(),
            message: format!("cannot keep the first {kept} of {count} strings"),
        })?;
    write_file(&blob_path, cut.0)?;
    write_file(&index_path, cut.1)?;
    let invalid = || Error::Invalid {
        path: meta_path.clone(),
        message: "metadata root must be a JSON object".to_owned(),
    };
    let object = value.as_object_mut().ok_or_else(invalid)?;
    object
        .get_mut("entries")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(invalid)?
        .insert(
            "strings".to_owned(),
            u64::try_from(kept).unwrap_or(u64::MAX).into(),
        );
    let files = object
        .get_mut("files")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(invalid)?;
    for path in [&blob_path, &index_path] {
        let integrity =
            serde_json::to_value(file_integrity(path)?).map_err(|source| Error::Meta {
                path: meta_path.clone(),
                source,
            })?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        files.insert(name.to_owned(), integrity);
    }
    Ok(())
}

/// Copies the model files, which no table is compiled from.
fn copy_models(meta: &serde_json::Value, source: &Path, destination: &Path) -> Result<()> {
    let models = meta.get("models");
    for name in MODEL_FILES {
        if models.and_then(|models| models.get(name)).is_some() {
            copy_regular(&source.join(name), &destination.join(name))?;
        }
    }
    Ok(())
}

/// Copies one compiler input without following a symlink.
fn copy_regular(source: &Path, destination: &Path) -> Result<()> {
    copy_regular_with(source, destination, || {})
}

/// Descriptor-copy implementation with a deterministic post-open test hook.
fn copy_regular_with(source: &Path, destination: &Path, after_open: impl FnOnce()) -> Result<()> {
    let (mut input, descriptor_before) =
        crate::secure_fs::open_regular(source).map_err(|error| match error {
            OpenRegularError::Io(source_error) => Error::Io {
                path: source.to_owned(),
                source: source_error,
            },
            OpenRegularError::NotRegular => Error::Invalid {
                path: source.to_owned(),
                message: "compiler inputs must be regular files, not symlinks".to_owned(),
            },
        })?;

    after_open();

    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|source_error| Error::Io {
            path: destination.to_owned(),
            source: source_error,
        })?;
    let copied = std::io::copy(&mut input, &mut output).map_err(|source_error| Error::Io {
        path: destination.to_owned(),
        source: source_error,
    })?;

    crate::secure_fs::verify_stable(source, &descriptor_before, &input, copied).map_err(|error| {
        match error {
            StabilityError::Io(source_error) => Error::Io {
                path: source.to_owned(),
                source: source_error,
            },
            StabilityError::Changed => Error::Invalid {
                path: source.to_owned(),
                message: "compiler input descriptor or path changed while it was copied".to_owned(),
            },
        }
    })
}

#[cfg(all(test, unix))]
pub(in crate::lexicon) fn copy_regular_after_open(
    source: &Path,
    destination: &Path,
    after_open: impl FnOnce(),
) -> Result<()> {
    copy_regular_with(source, destination, after_open)
}

/// Builds and manifests every runtime file inside a fresh generation.
fn compile_generation(
    directory: &Path,
    meta: &mut serde_json::Value,
    generation: &str,
    strings: &StringTable,
    prepared_external: PreparedTable,
) -> Result<Compiled> {
    strings.write_index(directory)?;
    initialise_generation_meta(meta, directory, generation)?;
    let mut codecs = serde_json::Map::new();
    let mut entries = serde_json::Map::new();
    let mut compiled = compile_lookup_tables(
        directory,
        meta,
        strings,
        prepared_external,
        &mut codecs,
        &mut entries,
    )?;
    compiled = compiled
        .saturating_add(compile_phrase_table(directory, &mut entries)?)
        .saturating_add(compile_rule_table(directory, strings.len(), &mut entries)?);
    install_table_manifest(meta, directory, codecs, entries)?;
    manifest_generation_files(meta, directory, generation)?;

    Ok(Compiled {
        tables: compiled,
        from_sources: true,
    })
}

fn initialise_generation_meta(
    meta: &mut serde_json::Value,
    directory: &Path,
    generation: &str,
) -> Result<()> {
    let object = meta.as_object_mut().ok_or_else(|| Error::Invalid {
        path: directory.join("meta.json"),
        message: "metadata root must be a JSON object".to_owned(),
    })?;
    object.insert("format_version".to_owned(), FORMAT_VERSION.into());
    object.insert("entity_encoding".to_owned(), ENTITY_ENCODING.into());
    object.insert("generation".to_owned(), generation.into());
    object.insert("normalization".to_owned(), NORMALIZATION.into());
    object.insert(
        "files".to_owned(),
        serde_json::Value::Object(serde_json::Map::new()),
    );
    Ok(())
}

fn compile_lookup_tables(
    directory: &Path,
    meta: &serde_json::Value,
    strings: &StringTable,
    prepared_external: PreparedTable,
    codecs: &mut serde_json::Map<String, serde_json::Value>,
    entries: &mut serde_json::Map<String, serde_json::Value>,
) -> Result<usize> {
    let mut compiled = 0_usize;
    let mut prepared_external = Some(prepared_external);
    for table in LookupTableKind::ALL {
        let name = table.name();
        let prepared = if table == LookupTableKind::External {
            prepared_external.take().ok_or_else(|| Error::Invalid {
                path: directory.join("external.tsv"),
                message: "external table was prepared more than once".to_owned(),
            })?
        } else {
            let traffic = probe_share(meta, table, &directory.join("meta.json"))?;
            prepare_table(directory, table, strings, traffic)?
        };
        entries.insert(
            name.to_owned(),
            u64::try_from(prepared.entries()).unwrap_or(u64::MAX).into(),
        );
        if let Some(codec) = prepared.install(directory, table)? {
            codecs.insert(name.to_owned(), codec.name().into());
            compiled = compiled.saturating_add(1);
        }
    }
    Ok(compiled)
}

/// Compiles the phrase-pattern source into its single encoding; an empty
/// source means no file.
fn compile_phrase_table(
    directory: &Path,
    entries: &mut serde_json::Map<String, serde_json::Value>,
) -> Result<usize> {
    let source_path = directory.join("phrases.tsv");
    let mut rows = read_text_rows(&source_path)?;
    entries.insert(
        "phrases".to_owned(),
        u64::try_from(rows.len()).unwrap_or(u64::MAX).into(),
    );
    let destination = directory.join(format!("phrases.{PHRASE_CODEC}"));
    if rows.is_empty() {
        remove(&destination)?;
        return Ok(0);
    }
    let bytes = build_phrase_table(&mut rows, &source_path)?;
    write_file(&destination, &bytes)?;
    Ok(1)
}

fn compile_rule_table(
    directory: &Path,
    string_count: usize,
    entries: &mut serde_json::Map<String, serde_json::Value>,
) -> Result<usize> {
    let rows = read_rows(&directory.join("rules.tsv"))?;
    let mut values = IndexSet::new();
    let keyset: Vec<(&[u8], u32)> = rows
        .iter()
        .map(|(key, value)| {
            u32::try_from(values.insert_full(*value).0)
                .map(|index| (key.as_bytes(), index))
                .map_err(|_| Error::Invalid {
                    path: directory.join("rules.tsv"),
                    message: "rule count exceeds the double-array u32 limit".to_owned(),
                })
        })
        .collect::<Result<_>>()?;
    entries.insert(
        "rules".to_owned(),
        u64::try_from(rows.len()).unwrap_or(u64::MAX).into(),
    );
    entries.insert(
        "strings".to_owned(),
        u64::try_from(string_count).unwrap_or(u64::MAX).into(),
    );
    if write_trie(&directory.join("rules.da"), &keyset)? {
        let packed: Vec<u8> = values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        write_file(&directory.join("rules.values"), &packed)?;
        return Ok(1);
    }
    Ok(0)
}

fn install_table_manifest(
    meta: &mut serde_json::Value,
    directory: &Path,
    codecs: serde_json::Map<String, serde_json::Value>,
    entries: serde_json::Map<String, serde_json::Value>,
) -> Result<()> {
    let object = meta.as_object_mut().ok_or_else(|| Error::Invalid {
        path: directory.join("meta.json"),
        message: "metadata root must be a JSON object".to_owned(),
    })?;
    object.insert("codecs".to_owned(), serde_json::Value::Object(codecs));
    object.insert("entries".to_owned(), serde_json::Value::Object(entries));
    Ok(())
}

fn manifest_generation_files(
    meta: &mut serde_json::Value,
    directory: &Path,
    generation: &str,
) -> Result<()> {
    let preliminary: Meta = serde_json::from_value(meta.clone()).map_err(|source| Error::Meta {
        path: directory.join("meta.json"),
        source,
    })?;
    validate_meta(&preliminary, &directory.join("meta.json"), Some(generation))?;
    let mut files = BTreeMap::new();
    for name in runtime_files(&preliminary, directory)? {
        files.insert(name.clone(), file_integrity(&directory.join(name))?);
    }
    meta.as_object_mut()
        .ok_or_else(|| Error::Invalid {
            path: directory.join("meta.json"),
            message: "metadata root must be a JSON object".to_owned(),
        })?
        .insert(
            "files".to_owned(),
            serde_json::to_value(files).map_err(|source| Error::Meta {
                path: directory.join("meta.json"),
                source,
            })?,
        );
    write_file(&directory.join("meta.json"), &render_meta(meta))?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    fn stage_sparse_external(root: &Path, lemma_suffix: &str) -> GenerationWriter {
        const EXTERNAL: usize = 4_096;

        std::fs::create_dir_all(root.parent().unwrap()).unwrap();
        let writer = GenerationWriter::begin(root).unwrap();
        let directory = writer.directory();

        let mut lemmas = vec![String::new(); EXTERNAL];
        let mut external = String::new();
        for index in 0..EXTERNAL {
            let form = format!("lemma{index:04}s");
            let lemma = format!("lemma{index:04}{lemma_suffix}");
            let id = index.saturating_mul(4_051) % EXTERNAL;
            *lemmas.get_mut(id).unwrap() = lemma;
            writeln!(external, "{form}\t{id}").unwrap();
        }
        let exact_id = lemmas.len();
        lemmas.push("known-lemma".to_owned());
        let strings = lemmas.join("\n") + "\n";
        write_file(&directory.join("strings.txt"), strings.as_bytes()).unwrap();
        write_file(
            &directory.join("exact.tsv"),
            format!("known\t{exact_id}\n").as_bytes(),
        )
        .unwrap();
        write_file(&directory.join("lower.tsv"), b"").unwrap();
        write_file(&directory.join("external.tsv"), external.as_bytes()).unwrap();
        write_file(&directory.join("entities.tsv"), b"").unwrap();
        write_file(&directory.join("phrases.tsv"), b"").unwrap();
        write_file(&directory.join("rules.tsv"), b"").unwrap();
        let name = root.file_name().unwrap().to_str().unwrap();
        write_meta(&writer, name, &serde_json::json!({"external": 0.0}));
        writer
    }

    /// Writes a minimal `lookup` metadata file into the staging directory.
    fn write_meta(writer: &GenerationWriter, name: &str, traffic: &serde_json::Value) {
        let meta = serde_json::json!({
            "name": name, "language": "Test", "iso639_3": "zxx",
            "source": "test.train", "training_tokens": 1, "variant": "lookup",
            "selected_on": null, "max_suffix": crate::format::MAX_SUFFIX_LENGTH,
            "format_version": FORMAT_VERSION, "entity_encoding": ENTITY_ENCODING,
            "generation": writer.id(), "normalization": NORMALIZATION,
            "files": {}, "entries": {}, "traffic": traffic,
            "gold_tokens": null, "accuracy": null, "baseline": null,
            "beats_baseline": null, "codecs": {}
        });
        write_file(&writer.directory().join("meta.json"), &render_meta(&meta)).unwrap();
    }

    fn publish_sparse_external(root: &Path, lemma_suffix: &str) -> String {
        stage_sparse_external(root, lemma_suffix)
            .compile_and_publish_identified()
            .unwrap()
            .1
    }

    #[test]
    fn external_compiles_as_an_automaton_and_prune_drops_its_lemmas() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("xx_external_inline");
        publish_sparse_external(&root, "");
        let lexicon = Lexicon::open(&root).unwrap();
        assert_eq!(
            lexicon.meta().codecs.get("external").map(String::as_str),
            Some("inline")
        );
        assert_eq!(lexicon.lemma("lemma0042s", false), "lemma0042");

        // The automaton names no string, so only "known" keeps one.
        assert!(prune(&root).unwrap());
        let lexicon = Lexicon::open(&root).unwrap();
        assert_eq!(lexicon.meta().entries.get("strings"), Some(&1));
        assert_eq!(lexicon.lemma("known", false), "known-lemma");
        for _ in 0..2 {
            let words = ["lemma0042s", "known", "lemma9999s"];
            let lemmas = ["lemma0042", "known-lemma", "lemma9999s"];
            assert_eq!(lexicon.lemmatize(&words), lemmas);
        }
    }

    /// Publishes a lexicon whose external table has the codec that `build` gives
    /// it from the rows and the strings, as an earlier version would.
    fn publish_older_external(
        root: &Path,
        format: u32,
        build: impl FnOnce(&[(String, u64)], &[&str]) -> (Codec, Vec<u8>),
    ) {
        publish_sparse_external(root, "");
        let directory = resolve_generation(root).unwrap().directory;
        let rows = read_rows(&directory.join("external.tsv")).unwrap();
        let strings = std::fs::read_to_string(directory.join("strings.txt")).unwrap();
        let (codec, table) = build(&rows, &strings.lines().collect::<Vec<_>>());
        let path = codec.file(&directory, "external");
        write_file(&path, &table).unwrap();
        let meta_path = directory.join("meta.json");
        let mut meta: serde_json::Value =
            serde_json::from_str(&read_metadata(&meta_path).unwrap()).unwrap();
        *meta.pointer_mut("/format_version").unwrap() = format.into();
        *meta.pointer_mut("/codecs/external").unwrap() = codec.name().into();
        let files = meta.pointer_mut("/files").unwrap();
        let files = files.as_object_mut().unwrap();
        files.remove("external.inline").unwrap();
        let integrity = serde_json::to_value(file_integrity(&path).unwrap()).unwrap();
        files.insert(format!("external.{}", codec.name()), integrity);
        write_file(&meta_path, &render_meta(&meta)).unwrap();
    }

    /// The external table as udlex 1.0 and 1.1 write it, in format 5.
    fn released_external(rows: &[(String, u64)], strings: &[&str]) -> (Codec, Vec<u8>) {
        let lemma = |id| Some((*strings.get(usize::try_from(id).ok()?)?).to_owned());
        let table = super::super::super::table::build_hybrid(rows, lemma);
        (Codec::Hybrid, table.unwrap())
    }

    #[test]
    fn the_external_table_of_released_versions_still_answers() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("xx_external_hybrid");
        publish_older_external(&root, 5, released_external);
        let lexicon = Lexicon::open(&root).unwrap();
        for (form, lemma) in [("lemma0042s", "lemma0042"), ("known", "known-lemma")] {
            assert_eq!(lexicon.lemma(form, false), lemma);
        }
        assert_eq!(lexicon.lemma("lemma9999s", false), "lemma9999s");
    }

    #[test]
    fn compiling_a_dictionary_of_a_released_version_writes_every_table_anew() {
        let temporary = tempfile::tempdir().unwrap();
        let [older, today] = ["older", "today"].map(|name| temporary.path().join(name));
        publish_older_external(&older, 5, released_external);
        publish_sparse_external(&today, "");
        assert!(compile(&older).unwrap().from_sources);
        let [older, today] = [older, today].map(|root| Lexicon::open(root).unwrap());
        assert_eq!(older.meta().files, today.meta().files);
    }

    /// An earlier udlex refuses a later number and says what to do about it, but calls
    /// a file that it cannot read damaged. So whatever changes a file listed here
    /// raises [`FORMAT_VERSION`] and [`MIN_CORE_RELEASE`](crate::format::MIN_CORE_RELEASE)
    /// too, unless the released versions read the changed file.
    #[test]
    fn the_format_number_stands_for_the_files_of_a_large_dictionary() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("xx_large");
        let writer = stage_sparse_external(&root, "");
        let rule = |cut: u64| cut << 56 | 1 << 48;
        let rules = format!("0ies\t{0}\n0oys\t{0}\n0ts\t{1}\n", rule(3), rule(1));
        for (name, rows) in [
            ("lower.tsv", "knowns\t7\n"),
            ("entities.tsv", "0Known\t7\n1known\t7\n"),
            ("rules.tsv", &rules),
        ] {
            write_file(&writer.directory().join(name), rows.as_bytes()).unwrap();
        }
        let meta_path = writer.directory().join("meta.json");
        let meta = read_metadata(&meta_path).unwrap();
        write_file(
            &meta_path,
            meta.replace("\"lookup\"", "\"full\"").as_bytes(),
        )
        .unwrap();
        writer.compile_and_publish().unwrap();
        let lexicon = Lexicon::open(&root).unwrap();
        let files = lexicon.meta().files.iter();
        let files: Vec<_> = files
            .map(|(name, file)| format!("{name} {:.16}", file.sha256))
            .collect();
        let expected = [
            "entities.da 16c99569c59965bc",
            "exact.hybrid 3cb407b41f75df96",
            "external.inline 6fe669ea9c248ab4",
            "lower.hybrid 18031d45ef1ed969",
            "rules.da 55222dabfe752d09",
            "rules.values 9811aea9b81c177c",
            "strings.idx c2338ddde0a2793e",
            "strings.txt 0443e1bf230f4c72",
        ];
        assert_eq!(
            (FORMAT_VERSION, files),
            (6, expected.map(str::to_owned).to_vec())
        );
    }

    #[test]
    fn pruning_keeps_the_strings_a_table_of_an_older_format_names() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("xx_external_map");
        publish_older_external(&root, 4, |rows, _| {
            let map = fst::Map::from_iter(rows.iter().cloned()).unwrap();
            (Codec::Map, map.as_fst().as_bytes().to_vec())
        });

        assert!(compile(&root).unwrap().from_sources);
        assert!(prune(&root).unwrap());
        let lexicon = Lexicon::open(&root).unwrap();
        assert_eq!(lexicon.lemma("lemma0042s", false), "lemma0042");
    }

    #[test]
    fn early_external_failure_preserves_lookup_source_error_order() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("xx_error_order");
        let writer = GenerationWriter::begin(&root).unwrap();
        let directory = writer.directory();
        write_file(&directory.join("strings.txt"), b"lemma\n").unwrap();
        write_file(&directory.join("exact.tsv"), b"missing-tab\n").unwrap();
        for name in [
            "lower.tsv",
            "external.tsv",
            "entities.tsv",
            "phrases.tsv",
            "rules.tsv",
        ] {
            write_file(&directory.join(name), b"").unwrap();
        }
        write_meta(
            &writer,
            "xx_error_order",
            &serde_json::json!({"external": 2.0}),
        );

        let error = writer.compile_and_publish_identified().unwrap_err();
        assert!(
            matches!(&error, Error::Source { path, .. } if path.ends_with("exact.tsv")),
            "expected exact source error, got {error}"
        );
    }

    #[test]
    fn failed_compaction_preserves_phrase_before_rule_error_order() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("xx_compaction_error_order");
        let writer = stage_sparse_external(&root, "");
        let directory = writer.directory();
        write_file(&directory.join("phrases.tsv"), b"missing-tab\n").unwrap();
        write_file(&directory.join("rules.tsv"), b"missing-tab\n").unwrap();

        let error = writer.compile_and_publish_identified().unwrap_err();
        assert!(
            matches!(&error, Error::Source { path, .. } if path.ends_with("phrases.tsv")),
            "expected phrase source error, got {error}"
        );
    }

    #[test]
    fn legacy_migration_is_deterministic_and_recompiling_is_a_noop() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("xx_legacy_reproducible");
        let writer = GenerationWriter::begin(&root).unwrap();
        let directory = writer.directory();
        write_file(
            &directory.join("strings.txt"),
            "caf\u{e9}\ndog\n".as_bytes(),
        )
        .unwrap();
        // A decomposed, unsorted source forces the legacy fallback.
        write_file(
            &directory.join("exact.tsv"),
            "dogs\t1\ncafe\u{301}s\t0\n".as_bytes(),
        )
        .unwrap();
        for name in [
            "lower.tsv",
            "external.tsv",
            "entities.tsv",
            "phrases.tsv",
            "rules.tsv",
        ] {
            write_file(&directory.join(name), b"").unwrap();
        }
        write_meta(&writer, "xx_legacy_reproducible", &serde_json::json!({}));
        writer.publish().unwrap();

        let first = compile(&root).unwrap();
        assert!(first.from_sources);
        let generation = std::fs::read_to_string(root.join("current")).unwrap();
        let snapshot = || -> std::collections::BTreeMap<_, _> {
            std::fs::read_dir(resolve_generation(&root).unwrap().directory)
                .unwrap()
                .filter_map(std::result::Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                .map(|entry| (entry.file_name(), std::fs::read(entry.path()).unwrap()))
                .collect()
        };
        let files_before = snapshot();

        let second = compile(&root).unwrap();
        assert_eq!(second.tables, 0);
        assert!(!second.from_sources);
        assert_eq!(
            std::fs::read_to_string(root.join("current")).unwrap(),
            generation
        );
        assert_eq!(files_before, snapshot());

        let lexicon = Lexicon::open(&root).unwrap();
        assert_eq!(lexicon.lemma("dogs", false), "dog");
        assert_eq!(lexicon.lemma("cafe\u{301}s", false), "caf\u{e9}");
    }
}
