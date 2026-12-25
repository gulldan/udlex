//! Files of udlex 1.1, which hold every vote in one hash table: a neighbour is
//! asked four questions, each by a hash of its own that also covers the word.

use crate::guesser::ending;
use crate::sections::{Row, Sections, find, hash, mix, prefetch, prefetch_slot};

use super::ALTERNATIVES;

/// The sections of the file. The first one is that of today.
mod section {
    /// Of each ambiguous word: how many lemmas there are beside the usual one,
    /// where each starts, and the lemmas.
    pub const FORMS: usize = 1;
    /// What a neighbour says of each of them, one signed byte apiece.
    pub const VOTE_SLOTS: usize = 2;
}
pub const SECTIONS: usize = 3;

const PREVIOUS: u64 = 0x11;
const NEXT: u64 = 0x12;
const PREVIOUS_ENDING: u64 = 0x13;
const NEXT_ENDING: u64 = 0x14;

/// Where the votes of both neighbours are found.
pub fn question(form: u32, previous: &str, next: &str) -> [u64; 4] {
    [
        hash(PREVIOUS, previous),
        hash(NEXT, next),
        hash(PREVIOUS_ENDING, ending(previous, 3)),
        hash(NEXT_ENDING, ending(next, 3)),
    ]
    .map(|feature| mix(feature, u64::from(form)))
}

pub fn expect(sections: &Sections, form: u32, votes: &[u64; 4]) {
    prefetch(sections.get(section::FORMS), form as usize);
    for &key in votes {
        prefetch_slot(sections.get(section::VOTE_SLOTS), key);
    }
}

pub fn lemma<'a>(sections: &'a Sections, form: u32, votes: &[u64; 4]) -> Option<&'a str> {
    let mut row = Row::at(sections.get(section::FORMS), form as usize)?;
    let count = (row.number()? as usize).min(ALTERNATIVES);
    let mut scores = [0_i32; ALTERNATIVES];
    for score in scores.iter_mut().take(count) {
        *score = row.number()?.cast_signed();
    }
    let slots = sections.get(section::VOTE_SLOTS);
    for votes in votes.iter().filter_map(|&key| find(slots, key)) {
        for (score, vote) in scores.iter_mut().zip(votes.to_le_bytes()) {
            *score = score.saturating_add(i32::from(vote.cast_signed()));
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
