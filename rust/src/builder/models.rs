//! The learned models beside the tables, and whether they ship.

use std::path::Path;

use indexmap::IndexMap;

use super::context_keys::Observations;
use super::{Error, Result, Spec};
use crate::format::TokenCase;
use crate::guesser::Guesser;
use crate::lexicon::{GUESSER_FILE, NEIGHBOURS_FILE, USUAL_TAGS_FILE};
use crate::neighbours::Neighbours;
use crate::normalization::Casing;
use crate::train::{self, Dictionary, Graded, Pair, Tables, Thresholds, Variant, View};
use crate::usual_tags::UsualTags;

/// What a lexicon has learned beside its tables.
#[derive(Debug, Default)]
pub(super) struct Models {
    guesser: Option<Guesser>,
    neighbours: Option<Neighbours>,
    /// The tags by which the neighbours choose.
    usual_tags: Option<UsualTags>,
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
            train::learn_guesser(training, dictionary, tables.casing)
        });
        if let Some(guesser) = &guesser {
            train::reconsider(guesser, &mut tables.external, tables.casing);
        }
        let (neighbours, usual_tags) = observations
            .filter(|_| self.neighbours)
            .and_then(|observations| train::learn_neighbours(observations.text(), tables))
            .unzip();
        Models {
            guesser,
            neighbours,
            usual_tags: usual_tags.flatten(),
        }
    }

    /// Gives up each model that the development split shows to do harm. `tables` come
    /// from the training split alone and leave as they came.
    ///
    /// Both help in nearly every language, so they stay where a short split cannot
    /// tell; and without a gold lemma nothing speaks against them.
    pub(super) fn drop_harmful(
        &mut self,
        training: &[Pair],
        observations: Option<&Observations>,
        tables: &mut Tables,
        (thresholds, variant): (Thresholds, Variant),
        dev: &[Graded],
    ) {
        let external = tables.external.clone();
        let right = |tables: &Tables, models: &Models| {
            train::right(&models.view(self.spec, tables, thresholds, variant), dev)
        };
        let before = right(tables, &Models::default());
        let learned = self.learn(training, observations, tables, variant);
        let alone = Models {
            guesser: learned.guesser,
            ..Models::default()
        };
        let guesses_badly = train::does_harm(&before, &right(tables, &alone));
        tables.external = external;
        let alone = Models {
            guesser: None,
            ..learned
        };
        let chooses_badly = train::does_harm(&before, &right(tables, &alone));
        self.dictionary.take_if(|_| guesses_badly);
        self.neighbours = !chooses_badly;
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
            .with_neighbours(self.neighbours.as_ref(), self.usual_tags.as_ref())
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
            (
                USUAL_TAGS_FILE,
                self.usual_tags.as_ref().map(UsualTags::file),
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
