//! The learned models beside the tables, and whether they ship.

use std::path::Path;

use indexmap::IndexMap;

use super::context_keys::Observations;
use super::{Error, Result, Spec};
use crate::format::TokenCase;
use crate::guesser::Guesser;
use crate::lexicon::{GUESSER_FILE, NEIGHBOURS_FILE};
use crate::neighbours::Neighbours;
use crate::normalization::Casing;
use crate::train::{self, Dictionary, Graded, Pair, Tables, Thresholds, Variant, View};

/// What a lexicon has learned beside its tables.
#[derive(Debug, Default)]
pub(super) struct Models {
    guesser: Option<Guesser>,
    neighbours: Option<Neighbours>,
}

/// Which models a build learns, and what of the dictionaries the guesser needs.
pub(super) struct Lessons<'a> {
    spec: &'a Spec<'a>,
    dictionary: Option<Dictionary>,
    neighbours: bool,
}

impl<'a> Lessons<'a> {
    /// `external` still holds the words of the corpus, `words`.
    pub(super) fn new<'w>(
        spec: &'a Spec<'a>,
        from_table: bool,
        external: &IndexMap<String, String>,
        words: impl Iterator<Item = &'w str>,
    ) -> Self {
        // A word table is no text: it does not show which words are unknown.
        let guesses = spec.guesser && !from_table;
        let casing = Casing::for_language(spec.iso639_3);
        Self {
            spec,
            dictionary: guesses.then(|| Dictionary::new(external, words, casing)),
            neighbours: true,
        }
    }

    /// Learns from what `tables` were built from. The guesser then also settles
    /// which external lemmas it would give otherwise.
    pub(super) fn learn(
        &self,
        training: &[Pair],
        observations: Option<&Observations>,
        tables: &mut Tables,
        variant: Variant,
    ) -> Models {
        let nothing = Dictionary::default();
        let guesser = self.dictionary.as_ref().and_then(|dictionary| {
            let dictionary = if variant.keeps_external() {
                dictionary
            } else {
                &nothing
            };
            train::learn_guesser(
                training,
                dictionary,
                self.spec.compound_marker,
                tables.casing,
            )
        });
        if let Some(guesser) = &guesser {
            train::reconsider(guesser, &mut tables.external, tables.casing);
        }
        let neighbours = observations
            .filter(|_| self.neighbours)
            .and_then(|observations| train::learn_neighbours(observations.occurrences(), tables));
        Models {
            guesser,
            neighbours,
        }
    }

    /// Gives up each model that makes the development split no better. `tables`
    /// come from the training split alone and leave as they came.
    pub(super) fn drop_useless(
        &mut self,
        training: &[Pair],
        observations: Option<&Observations>,
        tables: &mut Tables,
        (thresholds, variant): (Thresholds, Variant),
        dev: &[Graded],
    ) {
        let external = tables.external.clone();
        let accuracy = |tables: &Tables, models: &Models| {
            let view = models.view(self.spec, tables, thresholds, variant);
            train::score(&view, dev).map(|score| score.accuracy)
        };
        let before = accuracy(tables, &Models::default());
        let learned = self.learn(training, observations, tables, variant);
        let alone = Models {
            guesser: learned.guesser,
            neighbours: None,
        };
        let guesses = accuracy(tables, &alone) > before;
        tables.external = external;
        let alone = Models {
            guesser: None,
            neighbours: learned.neighbours,
        };
        let chooses = accuracy(tables, &alone) > before;
        // Without a gold lemma nothing speaks against them.
        if before.is_some() {
            self.dictionary.take_if(|_| !guesses);
            self.neighbours = chooses;
        }
    }
}

impl Models {
    /// The tables with these models, as a reader sees them.
    pub(super) fn view<'t>(
        &'t self,
        spec: &Spec<'_>,
        tables: &'t Tables,
        thresholds: Thresholds,
        variant: Variant,
    ) -> View<'t> {
        View::new(tables, thresholds, variant)
            .with_guesser(self.guesser.as_ref())
            .with_neighbours(self.neighbours.as_ref())
            .with_surface_case(spec.token_case == Some(TokenCase::Surface.name()))
    }

    /// Writes the model files beside the table sources.
    pub(super) fn write(&self, directory: &Path) -> Result<()> {
        let files = [
            (GUESSER_FILE, self.guesser.as_ref().map(Guesser::file)),
            (
                NEIGHBOURS_FILE,
                self.neighbours.as_ref().map(Neighbours::file),
            ),
        ];
        for (name, bytes) in files {
            let path = directory.join(name);
            if let Some(bytes) = bytes {
                std::fs::write(&path, bytes).map_err(|source| Error::Io { path, source })?;
            }
        }
        Ok(())
    }
}
