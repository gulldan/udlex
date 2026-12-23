//! Chooses between the lemmas of a word that the corpus saw with several, by
//! the words beside it.
//!
//! A lemma starts from its share among the occurrences of the word. The word
//! before and the word after, and the last letters of both, then speak for it or
//! against it, the more the oftener they stood beside it. Everything is counted
//! relative to the usual lemma, the one the exact table gives, in whole numbers
//! that are the same on every machine.

use crate::guesser::ending;
use crate::lexicon::Bytes;
use crate::sections::{Row, Sections, find, hash, mix};

/// The sections of the file.
pub mod section {
    pub const FORM_SLOTS: usize = 0;
    /// Of each ambiguous word: how many lemmas there are beside the usual one,
    /// where each starts, and the lemmas.
    pub const FORMS: usize = 1;
    /// What a neighbour says of each of them, one signed byte apiece.
    pub const VOTE_SLOTS: usize = 2;
    pub const COUNT: usize = 3;
}

pub mod seed {
    pub const FORM: u64 = 0x10;
    pub const PREVIOUS: u64 = 0x11;
    pub const NEXT: u64 = 0x12;
    pub const PREVIOUS_ENDING: u64 = 0x13;
    pub const NEXT_ENDING: u64 = 0x14;
}

/// Lemmas of one word beside the usual one; rarer ones are left out.
pub const ALTERNATIVES: usize = 4;

/// What is known about the words beside a word.
pub fn features(previous: &str, next: &str) -> [u64; 4] {
    [
        hash(seed::PREVIOUS, previous),
        hash(seed::NEXT, next),
        hash(seed::PREVIOUS_ENDING, ending(previous, 3)),
        hash(seed::NEXT_ENDING, ending(next, 3)),
    ]
}

/// Where the votes of a neighbour for the lemmas of a word are found.
pub const fn vote_key(form: u32, feature: u64) -> u64 {
    mix(feature, form as u64)
}

/// The learned choice between lemmas.
pub struct Neighbours {
    sections: Sections,
}

impl std::fmt::Debug for Neighbours {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Neighbours").finish_non_exhaustive()
    }
}

impl Neighbours {
    /// Opens the bytes that [`Self::file`] gives; `None` for any others.
    pub fn open(bytes: Bytes) -> Option<Self> {
        Sections::open(bytes, section::COUNT).map(|sections| Self { sections })
    }

    /// The bytes to store.
    #[cfg(feature = "train")]
    pub fn file(&self) -> &[u8] {
        self.sections.file()
    }

    /// The number of an ambiguous word.
    pub fn form(&self, word: &str) -> Option<u32> {
        find(
            self.sections.get(section::FORM_SLOTS),
            hash(seed::FORM, word),
        )
    }

    /// The lemma that the neighbours choose; `None` for the usual one.
    pub fn lemma(&self, form: u32, previous: &str, next: &str) -> Option<&str> {
        let mut row = Row::at(self.sections.get(section::FORMS), form as usize)?;
        let count = (row.number()? as usize).min(ALTERNATIVES);
        let mut scores = [0_i32; ALTERNATIVES];
        for score in scores.iter_mut().take(count) {
            *score = row.number()?.cast_signed();
        }
        let slots = self.sections.get(section::VOTE_SLOTS);
        for feature in features(previous, next) {
            if let Some(votes) = find(slots, vote_key(form, feature)) {
                for (score, vote) in scores.iter_mut().zip(votes.to_le_bytes()) {
                    *score = score.saturating_add(i32::from(vote.cast_signed()));
                }
            }
        }
        let mut chosen = None;
        let mut highest = 0;
        for score in scores.into_iter().take(count) {
            let lemma = row.text()?;
            if score > highest {
                (chosen, highest) = (Some(lemma), score);
            }
        }
        chosen
    }
}
