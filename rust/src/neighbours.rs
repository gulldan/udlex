//! Chooses between the lemmas of a word that the corpus saw with several, by
//! the words beside it.
//!
//! A lemma starts from its share among the occurrences of the word. Then the word
//! before and the word after speak for it or against it, and so do the last letters
//! of both and the [usual tags](crate::usual_tags) of the two words on each side.
//! Everything is counted relative to the usual lemma, the one the exact table
//! gives, in whole numbers that are the same on every machine.

use crate::format::{SENTENCE_END, SENTENCE_START};
use crate::guesser::ending;
use crate::lexicon::Bytes;
use crate::sections::{Row, Sections, find, hash, prefetch, prefetch_slot};
use crate::usual_tags::Tag;

mod by_slot;
#[cfg(feature = "train")]
pub mod layout;
#[cfg(all(test, feature = "train"))]
mod tests;

/// The sections of the file.
pub mod section {
    /// Finds the number of an ambiguous word.
    pub const FORM_SLOTS: usize = 0;
    /// The lemmas beside the usual ones, and what brings the votes to the start of a
    /// line.
    pub const LEMMAS: usize = 1;
    /// Of each ambiguous word: a [`Head`](super::Head).
    pub const HEADS: usize = 2;
    /// What the neighbours say, in [lines](super::LINE).
    pub const VOTES: usize = 3;
    pub const COUNT: usize = 4;
}

pub mod seed {
    pub const FORM: u64 = 0x10;
    pub const ENDING: u64 = 0x15;
}

/// Lemmas of one word beside the usual one; rarer ones are left out.
pub const ALTERNATIVES: usize = 4;

/// The bytes that the processor loads together. The votes on an ambiguous word begin
/// with those of all [tags](tag_place), a line of them for each alternative that
/// there may be. The others are spread over a power of two of lines, by the lowest
/// bits of a [`Key`]; an entry of four bytes is the upper 24 bits of a key and the
/// vote for the only alternative. Where there are more of them, the votes for all
/// stand at the same place of a second line.
pub const LINE: usize = 64;
/// The bytes of a [`Head`].
pub const HEAD: usize = 16;

/// What is asked about a word beside another. The lowest [`UNUSED`] bits say nothing.
pub type Key = u32;
pub const UNUSED: u32 = 4;

/// A word as those beside it know it: the upper halves of a hash of the word and of
/// one of its last three letters, and in the lowest bits its usual tag. Zero stands
/// for a word that is unknown or not looked at yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Beside(u64);

impl Beside {
    /// `key` is the [form key](Neighbours::form_key) of the word.
    pub fn of(word: &str, key: u64, tag: Tag) -> Self {
        let ending = hash(seed::ENDING, ending(word, 3)) >> 32 & 0xFFFF_FFF0;
        Self(key >> 32 << 32 | ending | u64::from(tag.number()))
    }

    /// What stands before the first word of a sentence and after the last.
    pub fn edge(name: &str) -> Self {
        Self::of(name, Neighbours::form_key(name), Tag::EDGE)
    }

    const fn tag(self) -> Tag {
        Tag::in_bits(self.0)
    }
}

/// Two words on each side of another, in the order of the text.
pub type Around = [Beside; 4];

/// The questions about the words before and after an ambiguous one.
#[allow(clippy::cast_possible_truncation, reason = "takes the numbers apart")]
pub const fn keys([_, Beside(previous), Beside(next), _]: Around) -> [Key; 4] {
    /// Tells the word after from the word before. The upper half of the factor in
    /// [`mix`](crate::sections::mix) would not do: hashes often differ by that.
    const AFTER: Key = 0x5BD1_E995;
    [
        (previous >> 32) as Key,
        previous as Key,
        (next >> 32) as Key ^ AFTER,
        next as Key ^ AFTER,
    ]
}

/// The tags of the words around an ambiguous one.
pub fn tags(around: Around) -> [Tag; 4] {
    around.map(Beside::tag)
}

/// Where among the votes of a word those of the tag at one of four places stand.
pub const fn tag_place(place: usize, tag: Tag) -> usize {
    place
        .wrapping_mul(Tag::COUNT)
        .wrapping_add(tag.number() as usize)
}

/// The questions about the neighbours, as the file at hand takes them.
#[derive(Clone, Copy)]
pub enum Question {
    Lines(Around),
    Slots([u64; 4]),
}

/// Where the lemmas of a word start and where to read on.
struct Head {
    starts: [i16; ALTERNATIVES],
    /// The first line of its votes.
    first: usize,
    /// How many lines of keys there are beside the first, or pairs of them if `wide`.
    last: Key,
    /// Whether there are several alternatives: a vote then takes four bytes.
    wide: bool,
    lemmas: usize,
}

impl Head {
    #[allow(clippy::cast_possible_truncation, reason = "one bit each")]
    fn read(bytes: &[u8; HEAD]) -> Self {
        let (numbers, _) = bytes.as_chunks::<4>();
        let [low, high, votes, lemmas] = [0, 1, 2, 3].map(|at| {
            numbers
                .get(at)
                .map_or(0, |bytes| u32::from_le_bytes(*bytes))
        });
        let half = |number: u32, shift: u32| ((number >> shift) as u16).cast_signed();
        Self {
            starts: [half(low, 0), half(low, 16), half(high, 0), half(high, 16)],
            first: (votes >> 6) as usize,
            last: (1_u32 << (votes >> 1 & 0x1F)).wrapping_sub(1),
            wide: votes & 1 != 0,
            lemmas: lemmas as usize,
        }
    }

    /// The byte where the votes of a tag start.
    const fn tag(&self, place: usize, tag: Tag) -> usize {
        self.first
            .wrapping_mul(LINE)
            .wrapping_add(tag_place(place, tag) << self.shift())
    }

    /// The line that holds the entry of a key, if any does.
    const fn line(&self, key: Key) -> usize {
        let line = (key >> UNUSED & self.last) as usize;
        self.first
            .wrapping_add(1 << self.shift())
            .wrapping_add(line << self.wide as u32)
    }

    const fn shift(&self) -> u32 {
        (self.wide as u32) << 1
    }
}

/// The learned choice between lemmas.
pub struct Neighbours {
    sections: Sections,
    /// Whether this is a file of udlex 1.1, see [`by_slot`].
    by_slot: bool,
    /// What stands before the first word of a sentence and after the last.
    edges: [Beside; 2],
}

impl std::fmt::Debug for Neighbours {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Neighbours").finish_non_exhaustive()
    }
}

impl Neighbours {
    /// Opens the bytes that [`Self::file`] gives, or a file of udlex 1.1; `None` for
    /// any others.
    pub fn open(bytes: Bytes) -> Option<Self> {
        let by_slot = Sections::count(&bytes)? == by_slot::SECTIONS;
        let count = if by_slot {
            by_slot::SECTIONS
        } else {
            section::COUNT
        };
        Some(Self {
            sections: Sections::open(bytes, count)?,
            by_slot,
            edges: [SENTENCE_START, SENTENCE_END].map(Beside::edge),
        })
    }

    /// The bytes to store.
    #[cfg(feature = "train")]
    pub fn file(&self) -> &[u8] {
        self.sections.file()
    }

    /// Under which key [`Self::form`] finds a word.
    pub fn form_key(word: &str) -> u64 {
        hash(seed::FORM, word)
    }

    /// The number of an ambiguous word.
    pub fn form(&self, key: u64) -> Option<u32> {
        find(self.sections.get(section::FORM_SLOTS), key)
    }

    /// Announces a call of [`Self::form`].
    pub fn expect_form(&self, key: u64) {
        prefetch_slot(self.sections.get(section::FORM_SLOTS), key);
    }

    /// What to ask the words before and after another in a file of udlex 1.1. They are
    /// spelled as in the tables.
    pub fn by_slot(&self, form: u32, previous: &str, next: &str) -> Option<Question> {
        let slots = || Question::Slots(by_slot::question(form, previous, next));
        self.by_slot.then(slots)
    }

    /// What stands before the first word of a sentence and after the last one, if
    /// [`Beside`] is all that this file asks about a word.
    pub fn edges(&self) -> Option<[Beside; 2]> {
        (!self.by_slot).then_some(self.edges)
    }

    /// What to ask the words around another. `None` for a word on its own, which is no
    /// sentence of one word: nothing speaks for a lemma.
    pub fn question(&self, around: Around) -> Option<Question> {
        let [_, previous, next, _] = around;
        let alone = [self.edges, [Beside::default(); 2]].contains(&[previous, next]);
        (!alone).then_some(Question::Lines(around))
    }

    /// Announces a call of [`Self::lemma`].
    pub fn expect_votes(&self, form: u32, question: &Question) {
        match question {
            Question::Slots(votes) => by_slot::expect(&self.sections, form, votes),
            &Question::Lines(around) => {
                if let Some(head) = self.head(form) {
                    let votes = self.sections.get(section::VOTES);
                    for (place, tag) in tags(around).into_iter().enumerate() {
                        prefetch(votes, head.tag(place, tag));
                    }
                    for key in keys(around) {
                        prefetch(votes, head.line(key).wrapping_mul(LINE));
                    }
                }
            }
        }
    }

    /// The lemma that the neighbours choose; `None` for the usual one.
    pub fn lemma(&self, form: u32, question: &Question) -> Option<&str> {
        let around = match question {
            Question::Slots(votes) => return by_slot::lemma(&self.sections, form, votes),
            &Question::Lines(around) => around,
        };
        let head = self.head(form)?;
        let votes = self.sections.get(section::VOTES);
        let (lines, _) = votes.as_chunks::<LINE>();
        let shown = if head.wide { u32::MAX } else { 0xFF };
        let mut scores = head.starts;
        let mut count = |votes: u32| {
            for (score, vote) in scores.iter_mut().zip((votes & shown).to_le_bytes()) {
                *score = score.wrapping_add(i16::from(vote.cast_signed()));
            }
        };
        for (place, tag) in tags(around).into_iter().enumerate() {
            let votes = votes.get(head.tag(place, tag)..)?.first_chunk()?;
            count(u32::from_le_bytes(*votes));
        }
        for key in keys(around) {
            let line = head.line(key);
            let votes = lines.get(line.wrapping_add(usize::from(head.wide)))?;
            count(said(lines.get(line)?, votes, key));
        }
        // The first of the highest: the lowest bits count down.
        let best = scores
            .into_iter()
            .zip([3, 2, 1, 0])
            .map(|(score, left)| i32::from(score) << 2 | left)
            .fold(0, i32::max);
        if best >> 2 == 0 {
            return None;
        }
        let mut lemmas = Row::at(self.sections.get(section::LEMMAS), head.lemmas)?;
        for _ in best & 3..3 {
            lemmas.text()?;
        }
        lemmas.text()
    }

    #[inline]
    fn head(&self, form: u32) -> Option<Head> {
        let (heads, _) = self.sections.get(section::HEADS).as_chunks();
        heads.get(form as usize).map(Head::read)
    }
}

/// What `votes` hold at the place of a key among the `tags`, zero if it is not there.
/// All places are looked at: that costs less than to foresee which of them it is.
/// Written out by fours, which the compiler turns into vector instructions.
#[inline]
fn said(tags: &[u8; LINE], votes: &[u8; LINE], key: Key) -> u32 {
    let four = |bytes: &[u8; 16]| {
        let [a, b, c, d] = std::array::from_fn(|at| {
            let (words, _) = bytes.as_chunks::<4>();
            words.get(at).map_or(0, |word| u32::from_le_bytes(*word))
        });
        [a, b, c, d]
    };
    let mut said = [0; 4];
    let ((tags, _), (votes, _)) = (tags.as_chunks(), votes.as_chunks());
    for (tags, votes) in tags.iter().zip(votes) {
        for ((said, tag), votes) in said.iter_mut().zip(four(tags)).zip(four(votes)) {
            *said |= if (tag ^ key) >> 8 == 0 { votes } else { 0 };
        }
    }
    said.into_iter().fold(0, |all, said| all | said)
}
