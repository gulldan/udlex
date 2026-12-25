//! The part of speech that a word has most often, for whoever has to judge a word
//! by those beside it.
//!
//! A word that the corpus does not hold has the one of its longest ending that rare
//! words of the corpus share. In both tables an answer takes two bytes, twelve bits
//! of a hash and four of a [`Tag`]; one unknown word in about 150 gets that of another.

use crate::lexicon::Bytes;
use crate::sections::{Sections, mix, prefetch};

/// The sections of the file. The first only brings the others, which consist of
/// [lines](LINE), to the start of one.
mod section {
    /// The words of the corpus.
    pub const WORDS: usize = 1;
    /// Endings of no to [`LONGEST`](super::LONGEST) letters.
    pub const ENDINGS: usize = 2;
    pub const COUNT: usize = 3;
}

/// Letters of the longest ending.
const LONGEST: usize = 5;
/// The bytes that the processor loads together: one place for the keys that share it.
pub const LINE: usize = 64;

/// A part of speech as a number below [`Tag::COUNT`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tag(u8);

impl Tag {
    pub const COUNT: usize = 16;
    /// An unknown part of speech, or one of the rare `INTJ`, `SYM` and `X`.
    pub const OTHER: Self = Self(0);
    /// What stands before the first word of a sentence and after the last.
    pub const EDGE: Self = Self(15);

    /// The tag of a UPOS name.
    #[cfg(feature = "train")]
    pub fn named(upos: &str) -> Self {
        const NAMES: [&str; 14] = [
            "ADJ", "ADP", "ADV", "AUX", "CCONJ", "DET", "NOUN", "NUM", "PART", "PRON", "PROPN",
            "PUNCT", "SCONJ", "VERB",
        ];
        let numbered = NAMES.into_iter().zip(1..);
        let mut found = numbered.filter(|&(name, _)| name == upos);
        found.next().map_or(Self::OTHER, |(_, number)| Self(number))
    }

    /// The tag in the lowest four bits of a number.
    pub const fn in_bits(bits: u64) -> Self {
        Self((bits & 0xF) as u8)
    }

    pub const fn number(self) -> u8 {
        self.0
    }
}

/// The learned tags.
pub struct UsualTags {
    sections: Sections,
}

impl std::fmt::Debug for UsualTags {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("UsualTags").finish_non_exhaustive()
    }
}

impl UsualTags {
    /// Opens the bytes that [`Self::file`] gives; `None` for any others.
    pub fn open(bytes: Bytes) -> Option<Self> {
        Some(Self {
            sections: Sections::open(bytes, section::COUNT)?,
        })
    }

    /// The bytes to store.
    #[cfg(feature = "train")]
    pub fn file(&self) -> &[u8] {
        self.sections.file()
    }

    /// Announces a call of [`Self::of`].
    pub fn expect(&self, key: u64) {
        let words = self.sections.get(section::WORDS);
        prefetch(words, place(key, words.len() / LINE).wrapping_mul(LINE));
    }

    /// The usual tag of a word, which is lowercased and spelled as in the tables.
    /// `key` is its [form key](crate::neighbours::Neighbours::form_key).
    pub fn of(&self, word: &str, key: u64) -> Tag {
        find(self.sections.get(section::WORDS), key).unwrap_or_else(|| {
            let known = |ending| find(self.sections.get(section::ENDINGS), ending);
            endings(word).map_while(known).last().unwrap_or_default()
        })
    }
}

/// The keys of the endings of a word, from that of no letters on; a longer one has a
/// tag only where the shorter ones have.
pub fn endings(word: &str) -> impl Iterator<Item = u64> {
    const NOTHING: u64 = 0x16;
    let letters = word.chars().rev().take(LONGEST);
    let longer = letters.scan(NOTHING, |key, letter| {
        *key = mix(*key, u64::from(u32::from(letter)));
        Some(*key)
    });
    std::iter::once(NOTHING).chain(longer)
}

/// Which of `lines` holds the answer for a key.
#[allow(clippy::arithmetic_side_effects, reason = "below 2^64")]
pub const fn place(key: u64, lines: usize) -> usize {
    (((key & 0xFFFF_FFFF) * (lines as u64 & 0xFFFF_FFFF)) >> 32) as usize
}

/// An answer as it is stored: never zero, which is an empty place.
pub const fn answer(key: u64, tag: Tag) -> u16 {
    let mark = (key >> 48) as u16 & 0xFFF0;
    (if mark == 0 { 0x10 } else { mark }) | tag.0 as u16
}

/// All answers of a line are looked at, see `said` in [`crate::neighbours`].
fn find(lines: &[u8], key: u64) -> Option<Tag> {
    let (lines, _) = lines.as_chunks::<LINE>();
    let (eights, _) = lines.get(place(key, lines.len()))?.as_chunks::<16>();
    let wanted = answer(key, Tag::OTHER);
    let mut said = [0; 8];
    for eight in eights {
        let (answers, _) = eight.as_chunks();
        for (said, answer) in said.iter_mut().zip(answers) {
            let answer = u16::from_le_bytes(*answer);
            *said |= if (answer ^ wanted) >> 4 == 0 {
                answer
            } else {
                0
            };
        }
    }
    let said = said.into_iter().fold(0, |all, said| all | said);
    (said != 0).then_some(Tag::in_bits(u64::from(said)))
}
