//! Serialized construction and atomic publication of immutable generations.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use super::super::{CURRENT, Error, GENERATIONS, Result, file_integrity};
use super::identity::new_generation_id;
use crate::secure_fs::{WriterLock, rename_over};

/// Deletes a file that must not survive this build, if it is there.
pub(super) fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(Error::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Writes a file, tagging any error with the path.
pub(in crate::lexicon) fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(path, bytes).map_err(|source| Error::Io {
        path: path.to_owned(),
        source,
    })
}

/// Locked by the one live writer of a lexicon.
const LOCK_FILE: &str = ".write.lock";

/// One serialized writer constructing an immutable generation.
pub struct GenerationWriter {
    root: PathBuf,
    /// Whether this writer made `root` and takes it away again if it fails.
    created_root: bool,
    generation: String,
    staging: PathBuf,
    final_path: PathBuf,
    /// Held for this writer's lifetime; the OS releases it after a crash.
    lock: Option<WriterLock>,
    sealed: bool,
}

impl GenerationWriter {
    /// Acquires the root writer lock and creates a private staging directory.
    pub(crate) fn begin(root: &Path) -> Result<Self> {
        let created_root = match std::fs::create_dir(root) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(source) => {
                return Err(Error::Io {
                    path: root.to_owned(),
                    source,
                });
            }
        };
        let root_meta = std::fs::symlink_metadata(root).map_err(|source| Error::Io {
            path: root.to_owned(),
            source,
        })?;
        if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
            return Err(Error::Invalid {
                path: root.to_owned(),
                message: "generation root must be a real directory".to_owned(),
            });
        }
        let lock_path = root.join(LOCK_FILE);
        let mut free = false;
        let lock = WriterLock::open(&lock_path, |file| match file.try_lock() {
            Err(TryLockError::WouldBlock) => Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "another process is building or compiling this dictionary",
            )),
            taken => {
                free = true;
                Ok(taken?)
            }
        })
        .map_err(|source| {
            // Stays when another writer has put its lock there.
            if created_root {
                if free {
                    let _ = std::fs::remove_file(&lock_path);
                }
                let _ = std::fs::remove_dir(root);
            }
            Error::Io {
                path: lock_path.clone(),
                source,
            }
        })?;

        let generations = root.join(GENERATIONS);
        let generation = new_generation_id();
        // From here on a failure drops the writer, which cleans up.
        let writer = Self {
            root: root.to_owned(),
            created_root,
            staging: generations.join(format!(".building-{generation}")),
            final_path: generations.join(&generation),
            generation,
            lock: Some(lock),
            sealed: false,
        };

        if let Err(source) = std::fs::create_dir(&generations)
            && source.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(Error::Io {
                path: generations,
                source,
            });
        }
        let generations_meta =
            std::fs::symlink_metadata(&generations).map_err(|source| Error::Io {
                path: generations.clone(),
                source,
            })?;
        if generations_meta.file_type().is_symlink() || !generations_meta.is_dir() {
            return Err(Error::Invalid {
                path: generations,
                message: "generations path must be a real directory".to_owned(),
            });
        }
        crate::secure_fs::remove_abandoned_staging(&generations);
        std::fs::create_dir(&writer.staging).map_err(|source| Error::Io {
            path: writer.staging.clone(),
            source,
        })?;
        Ok(writer)
    }

    /// Identifier to record in the generation metadata.
    pub(crate) fn id(&self) -> &str {
        &self.generation
    }

    /// Private directory into which all files must be written.
    pub(crate) fn directory(&self) -> &Path {
        &self.staging
    }

    /// Replaces the process-unique staging identity with a content address.
    pub(super) fn assign_generation(&mut self, generation: String) {
        self.final_path = self.root.join(GENERATIONS).join(&generation);
        self.generation = generation;
    }

    /// Makes the completed directory immutable by name but does not publish it.
    pub(crate) fn seal(&mut self) -> Result<()> {
        sync_directory(&self.staging)?;
        self.install()
    }

    /// Gives the flushed staging directory its final name.
    fn install(&mut self) -> Result<()> {
        if let Ok(existing) = std::fs::symlink_metadata(&self.final_path) {
            if existing.file_type().is_symlink() || !existing.is_dir() {
                return Err(Error::Invalid {
                    path: self.final_path.clone(),
                    message: "content-addressed generation is not a real directory".to_owned(),
                });
            }
            repair(&self.staging, &self.final_path)?;
        } else {
            std::fs::rename(&self.staging, &self.final_path).map_err(|source| Error::Io {
                path: self.final_path.clone(),
                source,
            })?;
            // Until it is on disk, a failure takes it away under its new name.
            self.staging.clone_from(&self.final_path);
        }
        sync_directory_entry(&self.root.join(GENERATIONS))?;
        self.sealed = true;
        Ok(())
    }

    /// Atomically points new readers at this complete generation. The writer it
    /// returns still holds the lock.
    pub(crate) fn publish(mut self) -> Result<Self> {
        let current = self.root.join(CURRENT);
        if std::fs::symlink_metadata(&current).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(Error::Invalid {
                path: current,
                message: "refusing to replace a symlinked current pointer".to_owned(),
            });
        }
        sync_directory(&self.staging)?;
        if !current.exists() {
            // The first pointer must not reach the disk before the names of
            // `.generations` and of the lexicon itself.
            sync_directory_entry(&self.root)?;
            match sync_directory_entry(&self.root.join("..")) {
                // Who may not list a directory cannot flush it either.
                Err(Error::Io { source, .. })
                    if source.kind() == std::io::ErrorKind::PermissionDenied => {}
                synced => synced?,
            }
        }
        // Written before the generation gets its name: when this fails, a first
        // build must not leave a lexicon without a pointer.
        let mut temporary =
            crate::secure_fs::temporary_in(&self.root).map_err(|source| Error::Io {
                path: self.root.clone(),
                source,
            })?;
        writeln!(temporary, "{}", self.generation).map_err(|source| Error::Io {
            path: current.clone(),
            source,
        })?;
        crate::secure_fs::sync(temporary.as_file()).map_err(|source| Error::Io {
            path: current.clone(),
            source,
        })?;
        self.install()?;
        let switched = rename_over(temporary, &current)
            .map_err(|source| Error::Io {
                path: current.clone(),
                source,
            })
            .and_then(|()| sync_directory_entry(&self.root));
        if switched.is_err() {
            // `current` tells what is live, not the error: the last flush can fail,
            // and over NFS a rename can take effect and still report a failure.
            match std::fs::read_to_string(&current) {
                Ok(live) if live.trim_end() == self.generation => return Ok(self),
                Err(unread) if unread.kind() != std::io::ErrorKind::NotFound => {}
                // Nobody reads it, so the writer removes it.
                _ => self.sealed = false,
            }
        }
        switched.map(|()| self)
    }
}

impl Drop for GenerationWriter {
    fn drop(&mut self) {
        if !self.sealed {
            // A process out of file descriptors can delete only an empty directory.
            let _ = std::fs::remove_dir(&self.staging)
                .or_else(|_| std::fs::remove_dir_all(&self.staging));
            // `udlex verify` takes every directory of a bundle for a lexicon, so
            // a first build that failed leaves none. This removes only an empty
            // `.generations`.
            let generations = self.root.join(GENERATIONS);
            let _ = std::fs::remove_dir(&generations);
            if self.created_root && !generations.exists() {
                let _ = std::fs::remove_file(self.root.join(LOCK_FILE));
                // NFS keeps a deleted file under another name until it is closed.
                drop(self.lock.take());
                let _ = std::fs::remove_dir(&self.root);
            }
        }
    }
}

/// Makes an existing generation equal to the staged one of the same name. A
/// file that differs is damaged, or another version of the compiler wrote it.
/// The rest stays: a running program may have it mapped, and Windows does not
/// replace a mapped file.
fn repair(staging: &Path, kept: &Path) -> Result<()> {
    let failed = |source| Error::Io {
        path: kept.to_owned(),
        source,
    };
    let mut different = Vec::new();
    for entry in std::fs::read_dir(staging).map_err(failed)? {
        let name = entry.map_err(failed)?.file_name();
        let (staged, existing) = (staging.join(&name), kept.join(&name));
        if file_integrity(&existing).ok() != Some(file_integrity(&staged)?) {
            different.push((staged, existing));
        }
    }
    for (staged, existing) in different {
        std::fs::rename(staged, existing).map_err(failed)?;
    }
    sync_directory_entry(kept)?;
    std::fs::remove_dir_all(staging).map_err(failed)
}

/// Opens a regular file to flush it. Windows refuses `FlushFileBuffers` on a
/// read-only handle, so there the file is opened for writing (nothing is written).
fn open_for_sync(path: &Path) -> std::io::Result<File> {
    if cfg!(windows) {
        OpenOptions::new().write(true).open(path)
    } else {
        File::open(path)
    }
}

/// Flushes all regular child files and then the directory entry itself.
fn sync_directory(directory: &Path) -> Result<()> {
    for entry in std::fs::read_dir(directory).map_err(|source| Error::Io {
        path: directory.to_owned(),
        source,
    })? {
        let path = entry
            .map_err(|source| Error::Io {
                path: directory.to_owned(),
                source,
            })?
            .path();
        let metadata = std::fs::symlink_metadata(&path).map_err(|source| Error::Io {
            path: path.clone(),
            source,
        })?;
        if metadata.file_type().is_symlink() {
            return Err(Error::Invalid {
                path,
                message: "generation contains a symlink".to_owned(),
            });
        }
        if metadata.is_file() {
            open_for_sync(&path)
                .and_then(|file| crate::secure_fs::sync(&file))
                .map_err(|source| Error::Io {
                    path: path.clone(),
                    source,
                })?;
        }
    }
    sync_directory_entry(directory)
}

fn sync_directory_entry(directory: &Path) -> Result<()> {
    crate::secure_fs::sync_directory(directory).map_err(|source| Error::Io {
        path: directory.to_owned(),
        source,
    })
}
