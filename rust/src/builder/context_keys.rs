//! What the corpus shows of the context of its tokens.
//!
//! A form the training split saw with several lemmas always answers with the
//! majority one. Where the UPOS tag of its occurrences reliably picks another
//! lemma, the pair `form + tag` is filed in the exact table under a key no token
//! can spell (see [`crate::format::context_key`]), and only a caller who passes
//! tags ever asks for it. What the neighbouring words say goes into a model of
//! its own, [`crate::neighbours`].

use std::collections::HashMap;

use indexmap::IndexMap;

use super::corpus::{Line, lemma_of};
use crate::format::{CONTEXT_UPOS, context_key};
use crate::normalization::Casing;
use crate::train::{Text, into_most_common, validate_key};

/// Observations a key needs: one occurrence is as likely chance as signal.
const MIN_SUPPORT: u64 = 2;

/// The text that the pairs come from.
pub(super) struct Observations(Text);

impl Observations {
    pub(super) fn new(casing: Casing) -> Self {
        Self(Text::new(casing))
    }

    /// Records the tokens of one sentence, with the lemmas that
    /// [`super::corpus`] pairs.
    pub(super) fn add(&mut self, sentence: &Line) {
        let tags = sentence.upos.as_deref().unwrap_or_default();
        let tokens = sentence.tokens.iter().enumerate().map(|(index, form)| {
            let upos = tags.get(index).and_then(Option::as_deref);
            (form.as_str(), lemma_of(sentence, index, form), upos)
        });
        self.0.add(tokens);
    }

    pub(super) const fn text(&self) -> &Text {
        &self.0
    }

    /// The learned `key -> lemma` rows.
    ///
    /// A key is kept when its form is ambiguous, its own majority lemma is
    /// not the form's, it has at least two observations, and that majority
    /// holds at least three quarters of them. Ties go to the first lemma
    /// seen, as in the exact table.
    pub(super) fn keys(&self) -> Vec<(String, String)> {
        let mut forms: IndexMap<u32, IndexMap<u32, u64>> = IndexMap::new();
        for row in self.0.rows() {
            bump(forms.entry(row.form).or_default().entry(row.lemma));
        }
        let majority: HashMap<u32, u32> = forms
            .into_iter()
            .filter(|(_, lemmas)| lemmas.len() > 1)
            .filter_map(|(form, lemmas)| Some((form, into_most_common(lemmas)?.0)))
            .collect();
        let mut votes: IndexMap<(u32, u32), IndexMap<u32, u64>> = IndexMap::new();
        for row in self.0.rows() {
            if let Some(upos) = row.upos
                && majority.contains_key(&row.form)
            {
                bump(votes.entry((row.form, upos)).or_default().entry(row.lemma));
            }
        }
        let mut keys = Vec::new();
        let mut key = String::new();
        for ((form, upos), lemmas) in votes {
            let total: u64 = lemmas.values().sum();
            let Some((lemma, hits)) = into_most_common(lemmas) else {
                continue;
            };
            if total < MIN_SUPPORT
                || majority.get(&form) == Some(&lemma)
                || hits.saturating_mul(4) < total.saturating_mul(3)
            {
                continue;
            }
            let [Some(form), Some(upos), Some(lemma)] =
                [form, upos, lemma].map(|id| self.0.string(id))
            else {
                continue;
            };
            context_key(&mut key, form, CONTEXT_UPOS, upos);
            if validate_key(&key).is_ok() {
                keys.push((key.clone(), lemma.to_owned()));
            }
        }
        keys
    }
}

fn bump(entry: indexmap::map::Entry<'_, u32, u64>) {
    let count = entry.or_insert(0);
    *count = count.saturating_add(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sentence(tokens: &[&str], lemmas: &[&str], upos: &[&str]) -> Line {
        let owned = |items: &[&str]| items.iter().map(|item| Some((*item).to_owned())).collect();
        Line {
            tokens: tokens.iter().map(|token| (*token).to_owned()).collect(),
            lemmas: Some(owned(lemmas)),
            upos: Some(owned(upos)),
        }
    }

    fn learned(sentences: &[Line]) -> Vec<(String, String)> {
        let mut observations = Observations::new(Casing::Root);
        for line in sentences {
            observations.add(line);
        }
        observations.keys()
    }

    #[test]
    fn a_tag_that_picks_the_minority_lemma_becomes_a_key() {
        // `стали` is mostly the verb; twice a noun.
        let verb = sentence(
            &["Они", "стали", "ждать"],
            &["они", "стать", "ждать"],
            &["PRON", "VERB", "VERB"],
        );
        let noun = sentence(&["Из", "стали"], &["из", "сталь"], &["ADP", "NOUN"]);
        let keys = learned(&[verb.clone(), verb.clone(), verb, noun.clone(), noun]);
        assert_eq!(keys, [("стали\u{1f}u:NOUN".to_owned(), "сталь".to_owned())]);
    }

    #[test]
    fn a_tag_no_table_can_hold_gives_no_key() {
        let verb = sentence(&["стали"], &["стать"], &["VERB"]);
        let noun = sentence(&["стали"], &["сталь"], &["\n"]);
        let keys = learned(&[verb.clone(), verb.clone(), verb, noun.clone(), noun]);
        assert_eq!(keys, []);
    }

    #[test]
    fn weak_or_majority_features_and_unambiguous_forms_learn_nothing() {
        let verb = sentence(&["стали"], &["стать"], &["VERB"]);
        let noun = sentence(&["стали"], &["сталь"], &["NOUN"]);
        let none: Vec<(String, String)> = Vec::new();
        // One observation is not support; the majority lemma needs no key.
        assert_eq!(learned(&[verb.clone(), verb.clone(), noun.clone()]), none);
        // Two of three is under the three-quarter share.
        let mixed = sentence(&["стали"], &["стать"], &["NOUN"]);
        assert_eq!(
            learned(&[verb.clone(), verb.clone(), verb, noun.clone(), noun, mixed]),
            none
        );
        // A form with one lemma has nothing to disambiguate.
        let only = sentence(&["кот"], &["кот"], &["NOUN"]);
        assert_eq!(learned(&[only.clone(), only]), none);
    }
}
