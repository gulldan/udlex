use std::borrow::Cow;

use crate::guesser::Guesser;
use crate::neighbours::Neighbours;
use crate::probe::{self, Answer, Options};
use crate::rule::{CaseAction, Rule};
use crate::usual_tags::UsualTags;

use super::{MAX_SUFFIX_LENGTH, Tables, Thresholds, Variant};

/// One configuration of one set of tables, ready to lemmatise; a variant
/// refuses to answer from the tables it does not ship.
#[derive(Debug)]
pub struct View<'a> {
    tables: &'a Tables,
    thresholds: Thresholds,
    variant: Variant,
    surface_case: bool,
    guesser: Option<&'a Guesser>,
    neighbours: Option<&'a Neighbours>,
    usual_tags: Option<&'a UsualTags>,
}

impl<'a> View<'a> {
    /// Restricts `tables` to what `variant` ships.
    #[must_use]
    pub const fn new(tables: &'a Tables, thresholds: Thresholds, variant: Variant) -> Self {
        Self {
            tables,
            thresholds,
            variant,
            surface_case: false,
            guesser: None,
            neighbours: None,
            usual_tags: None,
        }
    }

    /// Answers as a reader does that has this guesser.
    pub(crate) const fn with_guesser(mut self, guesser: Option<&'a Guesser>) -> Self {
        self.guesser = guesser;
        self
    }

    /// Lets the neighbours choose where [`super::score`] knows them, by the usual tags
    /// where there are any.
    pub(crate) const fn with_neighbours(
        mut self,
        neighbours: Option<&'a Neighbours>,
        usual_tags: Option<&'a UsualTags>,
    ) -> Self {
        self.neighbours = neighbours;
        self.usual_tags = usual_tags;
        self
    }

    /// Answers as a reader does under `token_case = surface`.
    pub(crate) const fn with_surface_case(mut self, surface: bool) -> Self {
        self.surface_case = surface;
        self
    }

    /// The lemma of one token.
    #[must_use]
    pub fn lemma<'t>(&'t self, token: &'t str, sentence_initial: bool) -> Cow<'t, str>
    where
        'a: 't,
    {
        self.answer(token, sentence_initial).lemma
    }

    fn answer<'t>(&'t self, token: &'t str, sentence_initial: bool) -> Answer<'t> {
        let mut answer = probe::lemma_with_info(self, token, sentence_initial, Options::default());
        if self.surface_case {
            probe::recase_surface(&mut answer, token, sentence_initial, self.tables.casing);
        }
        answer
    }

    /// The lemma of one token of a sentence.
    pub(super) fn lemma_beside<'t>(
        &'t self,
        token: &'t str,
        sentence_initial: bool,
        beside: impl FnOnce() -> [&'t str; 4],
    ) -> Cow<'t, str> {
        let answer = self.answer(token, sentence_initial);
        let Some(lemma) = probe::chosen_beside(self, token, beside) else {
            return answer.lemma;
        };
        let casing = self.surface_case.then_some(self.tables.casing);
        probe::replaced(answer, lemma, token, sentence_initial, casing).lemma
    }
}

impl probe::Tables for View<'_> {
    fn exact(&self, key: &str) -> Option<Cow<'_, str>> {
        if !self.variant.keeps_corpus() {
            return None;
        }
        self.tables
            .exact
            .get(key)
            .map(|found| Cow::Borrowed(&**found))
    }

    fn lower(&self, key: &str) -> Option<Cow<'_, str>> {
        if !self.variant.keeps_corpus() {
            return None;
        }
        self.tables
            .lower
            .get(key)
            .map(|found| Cow::Borrowed(&**found))
    }

    fn external(&self, key: &str) -> Option<Cow<'_, str>> {
        if !self.variant.keeps_external() {
            return None;
        }
        self.tables
            .external
            .get(key)
            .map(|found| Cow::Borrowed(&**found))
    }

    fn entities(&self, key: &str) -> Option<Cow<'_, str>> {
        self.tables
            .entities
            .get(key)
            .map(|found| Cow::Borrowed(&**found))
    }

    fn entities_lower(&self, key: &str) -> Option<Cow<'_, str>> {
        self.tables
            .entities_lower
            .get(key)
            .map(|found| Cow::Borrowed(&**found))
    }

    /// A rule below its threshold comes back as a stop marker, as compiled.
    fn rule(&self, bucket: u8, suffix: &str) -> Option<(Rule, Cow<'_, str>)> {
        if !self.variant.keeps_rules() {
            return None;
        }
        let mut key = String::with_capacity(suffix.len().saturating_add(1));
        key.push(bucket as char);
        key.push_str(suffix);
        let trained = self.tables.rules.get(&key)?;
        let case = if trained.confidence < self.thresholds.for_bucket(bucket) {
            CaseAction::Stop
        } else {
            trained.case
        };
        let rule = Rule {
            cut: trained.cut,
            add: 0,
            case,
        };
        Some((rule, Cow::Borrowed(&trained.add)))
    }

    fn guesser(&self) -> Option<&Guesser> {
        self.guesser
    }

    fn neighbours(&self) -> Option<&Neighbours> {
        self.neighbours
    }

    fn usual_tags(&self) -> Option<&UsualTags> {
        self.usual_tags
    }

    fn is_empty(&self) -> bool {
        self.variant == Variant::Identity
            && self.tables.entities.is_empty()
            && self.tables.entities_lower.is_empty()
    }

    fn common_is_empty(&self) -> bool {
        (!self.variant.keeps_corpus()
            || (self.tables.exact.is_empty() && self.tables.lower.is_empty()))
            && (!self.variant.keeps_external() || self.tables.external.is_empty())
            && (!self.variant.keeps_rules() || self.tables.rules.is_empty())
    }

    fn max_suffix(&self) -> usize {
        if self.variant.keeps_rules() {
            MAX_SUFFIX_LENGTH
        } else {
            0
        }
    }

    fn casing(&self) -> crate::normalization::Casing {
        self.tables.casing
    }
}
