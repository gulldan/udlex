//! Writes the file that the [reader](super) opens.

use super::{ALTERNATIVES, HEAD, Key, LINE, Neighbours, UNUSED};
use crate::sections::{hash_table, join, offset, put_text};

/// More than any word has: a treebank of a million tokens fills 2^12 lines at most.
const MOST_LINES: u32 = 1 << 20;
/// The entries of a line.
const ENTRIES: usize = LINE / 4;
/// The lowest bits of a key, which its entry leaves out.
const LEFT_OUT: u32 = 8;
/// The start of an alternative that is not there: no votes bring it above zero.
const NONE: i16 = i16::MIN / 2;

/// What a neighbour says of each alternative.
pub type Votes = [i8; ALTERNATIVES];

/// All that is said about an ambiguous word.
pub struct Spoken<'a> {
    /// The lemmas beside the usual one, and where each starts.
    pub lemmas: Vec<(&'a str, i16)>,
    /// By the words beside it and their endings; votes of zero are left out.
    pub by_key: Vec<(Key, Votes)>,
    /// By the tags around it, each at its [place](super::tag_place).
    pub by_tag: [Votes; LINE],
}

/// The sections of a file in the making.
#[derive(Default)]
pub struct Layout {
    forms: Vec<(u64, u32)>,
    heads: Vec<u8>,
    lemmas: Vec<u8>,
    votes: Vec<u8>,
}

impl Layout {
    /// Adds an ambiguous word.
    pub fn put(&mut self, spellings: impl Iterator<Item = String>, mut spoken: Spoken<'_>) {
        let number = offset(self.heads.len() / HEAD);
        self.forms
            .extend(spellings.map(|word| (Neighbours::form_key(&word), number)));
        let mut starts = [NONE; ALTERNATIVES];
        let first_lemma = offset(self.lemmas.len());
        for (to, &(lemma, start)) in starts.iter_mut().zip(&spoken.lemmas) {
            *to = start;
            put_text(&mut self.lemmas, lemma);
        }
        spoken
            .by_key
            .retain(|(_, votes)| *votes != Votes::default());
        spoken.by_key.sort_unstable();
        let wide = spoken.lemmas.len() > 1;
        let lines = fewest_lines(&spoken.by_key);
        let place = offset(self.votes.len() / LINE) << 6 | lines.ilog2() << 1 | u32::from(wide);
        self.heads
            .extend(starts.into_iter().flat_map(i16::to_le_bytes));
        self.heads.extend(place.to_le_bytes());
        self.heads.extend(first_lemma.to_le_bytes());

        let told = if wide { ALTERNATIVES } else { 1 };
        let by_tag = spoken
            .by_tag
            .iter()
            .flat_map(|votes| votes.iter().take(told));
        self.votes.extend(by_tag.map(|vote| vote.cast_unsigned()));
        let mut groups = vec![Vec::new(); lines as usize];
        for (key, votes) in spoken.by_key {
            if let Some(group) = groups.get_mut(line(key, lines)) {
                group.push((key, votes));
            }
        }
        for mut group in groups {
            group.resize(ENTRIES, (0, Votes::default()));
            for (key, [vote, ..]) in &group {
                let vote = if wide { 0 } else { vote.cast_unsigned() };
                self.votes.push(vote);
                self.votes
                    .extend(key.to_le_bytes().get(1..).unwrap_or_default());
            }
            if wide {
                let votes = group.iter().flat_map(|(_, votes)| votes);
                self.votes.extend(votes.map(|vote| vote.cast_unsigned()));
            }
        }
    }

    /// The bytes of the file; `None` if no word was added.
    pub fn file(mut self) -> Option<Vec<u8>> {
        if self.forms.is_empty() {
            return None;
        }
        let forms = hash_table(&mut self.forms);
        // The votes have to start where a line of the cache does.
        let before = join(&[&forms, &self.lemmas, &self.heads, &[]]).len();
        let padding = before.next_multiple_of(LINE).saturating_sub(before);
        self.lemmas.extend(std::iter::repeat_n(0, padding));
        Some(join(&[&forms, &self.lemmas, &self.heads, &self.votes]))
    }
}

/// Which of the lines holds the entry of a key, see [`super::Head::line`].
const fn line(key: Key, lines: u32) -> usize {
    (key >> UNUSED & lines.wrapping_sub(1)) as usize
}

/// Among how many lines the votes, which are in the order of their keys, fall without
/// filling one too full.
fn fewest_lines(votes: &[(Key, Votes)]) -> u32 {
    // Keys that differ only in what their entries leave out need a line each.
    let alike = votes
        .windows(2)
        .any(|two| matches!(two, [(one, _), (other, _)] if one >> LEFT_OUT == other >> LEFT_OUT));
    let mut lines = if alike { 1 << (LEFT_OUT - UNUSED) } else { 1 };
    while lines < MOST_LINES {
        let mut held = vec![0_usize; lines as usize];
        for &(key, _) in votes {
            if let Some(held) = held.get_mut(line(key, lines)) {
                *held = held.saturating_add(1);
            }
        }
        if held.iter().all(|&held| held <= ENTRIES) {
            break;
        }
        lines = lines.saturating_mul(2);
    }
    lines
}
