//! Guessers of dictionaries before format 6.
//!
//! Candidates come from the edits that words with the same ending or beginning
//! take, from the words and lemmas that differ in diacritics alone, and from
//! the word itself. A sum of weights ranks them; the winner gets compound
//! boundaries where the corpus writes them.
//!
//! Nothing writes such files any more: this module goes with the formats that hold them.

use unicode_normalization::char::{decompose_canonical, is_combining_mark};

use super::{TEXT, Word, known};
use crate::lexicon::Bytes;
use crate::normalization::{Casing, has_lowercase_mapping, joins_backwards};
use crate::rule::CaseAction;
use crate::sections::{Row, Sections, find, hash};

mod ranking;

/// Endings of 0 to 6 letters, then beginnings of 1 to 4, have voted on edits.
const ENDINGS: usize = 7;
const BEGINNINGS: usize = 4;
const LEVELS: usize = ENDINGS + BEGINNINGS;
/// How many edits one ending or beginning lists, the most frequent first.
const MAX_VOTES: usize = 8;
/// Letters of the longest word that is searched for parts.
const LONGEST_COMPOUND: usize = 64;
/// Added to every share, so that an edit that a level never saw has a logarithm.
const UNSEEN: f32 = 0.02;
/// More than the sums of a score's floats are off by.
const SLACK: f32 = 0.01;

/// What a weight is for. A group of several weights is followed by the next.
mod weight {
    use super::{BEGINNINGS, ENDINGS, LEVELS};

    /// Logarithm of the edit's share at a level.
    pub const SHARE: usize = 0;
    /// The same where fewer than three words have voted.
    pub const RARE: usize = SHARE + LEVELS;
    /// The level has no votes.
    pub const MISSING: usize = RARE + LEVELS;
    /// The longest ending with votes.
    pub const LONGEST: usize = MISSING + LEVELS;
    /// Letters of the word that stay, up to five.
    pub const STEM: usize = LONGEST + ENDINGS;
    /// Quarters of the word that stay.
    pub const KEPT: usize = STEM + 6;
    /// The edit leads the longest ending with 2, 5 and 20 votes, then which one.
    pub const LEADS: usize = KEPT + 5;
    pub const LEADS_AT: usize = LEADS + 3;
    /// The word itself, then by its shape.
    pub const COPY: usize = LEADS_AT + 3 * ENDINGS;
    /// The word in lowercase, then by its shape.
    pub const LOWERED: usize = COPY + 1 + 8;
    /// A known lemma that differs from a candidate in diacritics, then its rank.
    pub const RESTORED: usize = LOWERED + 1 + 8;
    /// The lemma of a corpus word that differs in diacritics, then the logarithm
    /// of its share, then its count up to three.
    pub const TWIN: usize = RESTORED + 1 + BEGINNINGS;
    /// How often the corpus has the lemma, in four classes.
    pub const FREQUENCY: usize = TWIN + 2 + 3;
    /// Whether a dictionary lists the lemma.
    pub const LISTED: usize = FREQUENCY + 4;
    /// Both, and whether a dictionary answers for the word.
    pub const KNOWN: usize = LISTED + 2;
    /// Capitals of the lemma by the shape of the word.
    pub const CAPITALS: usize = KNOWN + 16;
    /// Whether the lemma is the word, and whether a dictionary answers for it.
    pub const SAME: usize = CAPITALS + 32;
    /// Capitals of the lemma and of the word, by whether it opens a sentence.
    pub const OPENING: usize = SAME + 4;
    /// The answer of the dictionaries, then its capitals by the word's shape,
    /// then whether they list the word as spelled.
    pub const DICTIONARY: usize = OPENING + 32;
    /// One weight per edit starts here, then one per hashed ending of a lemma.
    pub const EDITS: usize = DICTIONARY + 1 + 32 + 2;
    /// How many weights the hashed endings of lemmas share.
    pub const HASHED: usize = 1 << 16;
}

mod section {
    pub const HEADER: usize = 0;
    pub const EDITS: usize = 1;
    pub const TEXT: usize = 2;
    pub const LEVEL_SLOTS: usize = 3;
    pub const LEVELS: usize = 4;
    pub const LEMMA_SLOTS: usize = 5;
    pub const RESTORED_SLOTS: usize = 6;
    pub const RESTORED: usize = 7;
    pub const TWIN_SLOTS: usize = 8;
    pub const TWINS: usize = 9;
    pub const PART_SLOTS: usize = 10;
    pub const PARTS: usize = 11;
    pub const PART_WEIGHTS: usize = 12;
    pub const WEIGHTS: usize = 13;
}
pub const SECTIONS: usize = 14;

/// What tells apart the keys of one hash table.
mod seed {
    /// Plus the length of the ending.
    pub const ENDING: u64 = 0;
    /// Plus the length of the beginning.
    pub const BEGINNING: u64 = 100;
    /// Plus the length of the lemma's ending.
    pub const LEMMA_ENDING: u64 = 200;
    /// An ending or beginning of a word that a dictionary answers for.
    pub const ANSWERED: u64 = 210;
}

/// A way to turn a form into its lemma: what to cut and add at either end.
struct Edit {
    front_cut: usize,
    back_cut: usize,
    case: CaseAction,
    front: Box<str>,
    back: Box<str>,
    weight: f32,
    /// Neither text changes when lowercased.
    lowercase: bool,
    /// What it adds can compose with the letter before it.
    joins: bool,
}

impl Edit {
    fn read(sections: &Sections, number: usize, weight: f32) -> Option<Self> {
        let mut row = Row::at(sections.get(section::EDITS), number.checked_mul(24)?)?;
        let (front_cut, back_cut) = (row.number()? as usize, row.number()? as usize);
        let case = CaseAction::from_byte(u8::try_from(row.number()?).ok()?)?;
        let mut text = Row::at(sections.get(section::TEXT), row.number()? as usize)?;
        let mut part = |length: u32| std::str::from_utf8(text.bytes(length as usize)?).ok();
        let (front, back) = (part(row.number()?)?, part(row.number()?)?);
        Some(Self {
            front_cut,
            back_cut,
            case,
            front: front.into(),
            back: back.into(),
            weight,
            lowercase: !has_lowercase_mapping(front) && !has_lowercase_mapping(back),
            joins: joins_backwards(back),
        })
    }
}

/// Lowercase text without its combining marks.
fn accentless(text: &str, casing: Casing) -> String {
    let lowered = casing.lowercase(text);
    if lowered.is_ascii() {
        return lowered.into_owned();
    }
    unmarked(&lowered)
}

fn unmarked(text: &str) -> String {
    let mut bare = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii() {
            bare.push(character);
        } else {
            decompose_canonical(character, |part| {
                if !is_combining_mark(part) {
                    bare.push(part);
                }
            });
        }
    }
    bare
}

/// The natural logarithm of a positive number to three digits. The one of the
/// platform is slower, and its last digits differ between platforms.
#[allow(clippy::suboptimal_flops)] // a fused step is a library call on x86-64
fn logarithm(number: f32) -> f32 {
    let bits = number.to_bits();
    let exponent = (bits >> 23).cast_signed() as f32 - 127.0;
    let part = f32::from_bits(bits & 0x7F_FFFF | 0x3F80_0000);
    let power = (((-0.056_570_85 * part + 0.447_179_55) * part - 1.469_956_8) * part + 2.821_202_6)
        * part
        - 1.741_793_9;
    (exponent + power) * std::f32::consts::LN_2
}

/// Calls `visit` with the level and the hash of every ending and beginning.
fn for_each_level(lowered: &str, mut visit: impl FnMut(usize, u64)) {
    visit(0, hash(seed::ENDING, ""));
    let starts = lowered.char_indices().rev().map(|(start, _)| start);
    for (length, start) in (1..ENDINGS).zip(starts) {
        let text = lowered.get(start..).unwrap_or_default();
        visit(
            length,
            hash(seed::ENDING.saturating_add(length as u64), text),
        );
    }
    let ends = lowered
        .char_indices()
        .map(|(start, character)| start.saturating_add(character.len_utf8()));
    for (length, end) in (1..=BEGINNINGS).zip(ends) {
        let text = lowered.get(..end).unwrap_or_default();
        visit(
            length.saturating_add(ENDINGS).saturating_sub(1),
            hash(seed::BEGINNING.saturating_add(length as u64), text),
        );
    }
}

/// The votes of the corpus words that share one ending or beginning.
#[derive(Clone, Copy)]
struct Level {
    total: u32,
    edits: [u32; MAX_VOTES],
    counts: [u32; MAX_VOTES],
}

impl Level {
    /// `None` when no word has voted.
    fn read(mut row: Row<'_>) -> Option<Self> {
        let mut level = Self {
            total: row.number()?,
            edits: [u32::MAX; MAX_VOTES],
            counts: [0; MAX_VOTES],
        };
        let places = level.edits.iter_mut().zip(&mut level.counts);
        for (edit, count) in places.take(row.number()? as usize) {
            (*edit, *count) = (row.number()?, row.number()?);
        }
        (level.total > 0).then_some(level)
    }

    /// The logarithm of what each vote has of all.
    fn shares(&self) -> [f32; MAX_VOTES] {
        let mut shares = [0.0; MAX_VOTES];
        for (share, count) in shares.iter_mut().zip(self.counts) {
            *share = logarithm(count.cast_signed() as f32 / self.total as f32 + UNSEEN);
        }
        shares
    }

    fn votes(&self) -> impl Iterator<Item = (u32, u32)> {
        let votes = self.edits.iter().copied().zip(self.counts);
        votes.take_while(|vote| vote.1 > 0)
    }
}

/// Such a guesser, read from its file.
pub struct Edits {
    pub(super) sections: Sections,
    casing: Casing,
    /// Whether the corpus writes marks in its words but not in their lemmas.
    folds: bool,
    boundary: Option<char>,
    /// The edits, `None` for one that does not read.
    all: Vec<Option<Edit>>,
    /// The weights before those of the edits, which every candidate needs.
    named: Vec<f32>,
    /// The votes of all words.
    everywhere: Option<Level>,
    /// More than the hashed endings of a lemma can add to a score.
    most_from_endings: f32,
    /// More than a lemma gains by being the restored one of another.
    most_from_restoring: f32,
    /// More than the counts of a lemma can add, by whether a dictionary answers for
    /// the word.
    most_from_counts: [f32; 2],
}

impl Edits {
    pub fn open(bytes: Bytes, casing: Casing) -> Option<Self> {
        let sections = Sections::open(bytes, SECTIONS)?;
        let mut header = Row::at(sections.get(section::HEADER), 0)?;
        let (folds, boundary) = (header.number()? != 0, header.number()?);
        let count = header.number()? as usize;
        let (weights, _) = sections.get(section::WEIGHTS).as_chunks::<4>();
        let float = |&weight: &[u8; 4]| f32::from_le_bytes(weight);
        let (named, others) = weights.split_at_checked(weight::EDITS)?;
        let (own, hashed) = others.split_at_checked(count)?;
        if hashed.len() != weight::HASHED {
            return None;
        }
        let edits = (0..).zip(own);
        let edits = edits.map(|(number, weight)| Edit::read(&sections, number, float(weight)));
        let mut guesser = Self {
            all: edits.collect(),
            named: named.iter().map(float).collect(),
            everywhere: None,
            most_from_endings: hashed
                .iter()
                .map(float)
                .fold(f32::MIN, f32::max)
                .mul_add(3.0, SLACK),
            most_from_restoring: 0.0,
            most_from_counts: [0.0; 2],
            casing,
            folds,
            boundary: char::from_u32(boundary).filter(|&mark| mark != '\0'),
            sections,
        };
        guesser.everywhere = guesser.level(hash(seed::ENDING, ""));
        guesser.most_from_restoring = guesser.most(weight::RESTORED, 1, 1)
            + guesser.most(weight::RESTORED.saturating_add(1), 4, 1);
        guesser.most_from_counts = [0, 1].map(|answered| guesser.most_from_counts(answered));
        Some(guesser)
    }

    /// More than the lemma can add to a score for this word.
    fn most_from_lemma(&self, word: &Word<'_>) -> f32 {
        let answered = usize::from(word.dictionary.is_some());
        let opening = usize::from(word.opens).saturating_mul(16);
        [
            (weight::FREQUENCY, 4, 1),
            (weight::LISTED, 2, 1),
            (weight::KNOWN.saturating_add(answered), 8, 2),
            (weight::CAPITALS.saturating_add(word.shape), 4, 8),
            (weight::SAME.saturating_add(answered), 2, 2),
            (
                weight::OPENING
                    .saturating_add(opening)
                    .saturating_add(word.shape >> 1),
                4,
                4,
            ),
        ]
        .into_iter()
        .map(|(first, count, step)| self.most(first, count, step))
        .fold(self.most_from_endings, |sum, most| sum + most)
    }

    /// The largest of `count` named weights, `step` apart.
    fn most(&self, first: usize, count: usize, step: usize) -> f32 {
        let weights = self.named.get(first..).unwrap_or_default();
        let weights = weights.iter().step_by(step).take(count);
        weights.copied().fold(f32::MIN, f32::max)
    }

    /// The weight that a hashed feature shares with others.
    fn hashed(&self, key: u64) -> f32 {
        #[expect(clippy::cast_possible_truncation, reason = "only the low bits matter")]
        let bucket = key as usize & (weight::HASHED - 1);
        let place = weight::EDITS
            .saturating_add(self.all.len())
            .saturating_add(bucket);
        let row = Row::at(self.sections.get(section::WEIGHTS), place.saturating_mul(4));
        row.and_then(|mut row| row.float()).unwrap_or_default()
    }

    /// In how many corpus words the lemma occurs, and whether a dictionary lists it.
    fn lemma(&self, hash: u64) -> (u32, bool) {
        known(find(self.sections.get(section::LEMMA_SLOTS), hash))
    }

    /// The votes for an ending or a beginning.
    fn level(&self, key: u64) -> Option<Level> {
        let slots = self.sections.get(section::LEVEL_SLOTS);
        Level::read(Row::find(slots, self.sections.get(section::LEVELS), key)?)
    }

    /// The lemma with the boundaries between the parts of a compound.
    fn divided(&self, lemma: &str) -> String {
        let Some(mark) = self.boundary else {
            return lemma.to_owned();
        };
        let mut result = String::with_capacity(lemma.len().saturating_add(4));
        for (index, given) in inner_parts(lemma, mark).into_iter().enumerate() {
            if index > 0 {
                result.push(mark);
            }
            let (mut rest, mut first) = (given, true);
            while let Some((part, tail)) = self.first_part(rest, first) {
                result.push_str(part);
                result.push(mark);
                (rest, first) = (tail, false);
            }
            result.push_str(rest);
        }
        result
    }

    /// Splits off the first part of a compound; `None` for a word that is one.
    fn first_part<'t>(&self, text: &'t str, first: bool) -> Option<(&'t str, &'t str)> {
        // Every split reads the whole word again.
        if text.chars().nth(LONGEST_COMPOUND).is_some() {
            return None;
        }
        let (mut best, mut at) = (self.weigh_split(text, None, first)?, None);
        for (split, _) in text.char_indices().skip(1) {
            if let Some(score) = self.weigh_split(text, Some(split), first)
                && score > best
            {
                (best, at) = (score, Some(split));
            }
        }
        text.split_at_checked(at?)
    }

    /// What speaks for a boundary at `split`, or for none in `text`; `None` when the
    /// corpus has neither side as a part.
    #[allow(clippy::suboptimal_flops)] // a fused step is a library call on x86-64
    fn weigh_split(&self, text: &str, split: Option<usize>, first: bool) -> Option<f32> {
        // As a first part, as the last one and as a word of one part.
        let counts = |text: &str| {
            let key = hash(TEXT, text);
            let slots = self.sections.get(section::PART_SLOTS);
            let mut row = Row::find(slots, self.sections.get(section::PARTS), key);
            let mut count = || row.as_mut().and_then(Row::number).unwrap_or(0);
            ([count(), count(), count()], key)
        };
        let logarithm = |count: u32| logarithm(count as f32 + 0.1);
        let listed = |key: u64| f32::from(u8::from(self.lemma(key).1));
        let mut score = 0.0_f32;
        let mut add = |number: usize, value: f32| {
            let weights = self.sections.get(section::PART_WEIGHTS);
            let weight = Row::at(weights, number.saturating_mul(4));
            score += weight.and_then(|mut row| row.float()).unwrap_or_default() * value;
        };
        let Some((head, tail)) = split.and_then(|at| text.split_at_checked(at)) else {
            let ([_, back, whole], key) = counts(text);
            add(part_weight::ONE, 1.0);
            add(part_weight::WHOLE, logarithm(whole));
            add(part_weight::LENGTH, text.chars().count() as f32 / 10.0);
            add(part_weight::LISTED, listed(key));
            add(part_weight::FIRST.saturating_add(usize::from(first)), 1.0);
            add(part_weight::LAST, logarithm(back));
            return Some(score);
        };
        let ([heads, ..], head_key) = counts(head);
        let ([_, back, whole], tail_key) = counts(tail);
        let tails = back.saturating_add(whole);
        if heads == 0 && tails == 0 {
            return None;
        }
        let (short, long) = (head.chars().count(), tail.chars().count());
        add(part_weight::HEADS, logarithm(heads));
        add(part_weight::TAILS, logarithm(tails));
        add(part_weight::HEAD_LETTERS.saturating_add(short.min(6)), 1.0);
        add(part_weight::TAIL_LETTERS.saturating_add(long.min(6)), 1.0);
        add(part_weight::HEAD_LISTED, listed(head_key));
        add(part_weight::TAIL_LISTED, listed(tail_key));
        let seen = usize::from(heads > 0)
            .saturating_mul(2)
            .saturating_add(usize::from(tails > 0));
        add(part_weight::SEEN.saturating_add(seen), 1.0);
        add(part_weight::HEAD_LENGTH, short as f32 / 10.0);
        add(part_weight::TAIL_LENGTH, long as f32 / 10.0);
        Some(score)
    }
}

/// What the weights of the compound splitter are for.
mod part_weight {
    pub const ONE: usize = 0;
    pub const WHOLE: usize = 1;
    pub const LENGTH: usize = 2;
    pub const LISTED: usize = 3;
    pub const FIRST: usize = 4;
    pub const LAST: usize = 6;
    pub const HEADS: usize = 7;
    pub const TAILS: usize = 8;
    pub const HEAD_LETTERS: usize = 9;
    pub const TAIL_LETTERS: usize = 16;
    pub const HEAD_LISTED: usize = 23;
    pub const TAIL_LISTED: usize = 24;
    pub const SEEN: usize = 25;
    pub const HEAD_LENGTH: usize = 29;
    pub const TAIL_LENGTH: usize = 30;
}

/// The parts between the boundaries inside a lemma; a mark at either end is a
/// letter like any other.
fn inner_parts(lemma: &str, mark: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    for (at, _) in lemma.match_indices(mark) {
        let after = at.saturating_add(mark.len_utf8());
        if at > start && after < lemma.len() {
            parts.extend(lemma.get(start..at));
            start = after;
        }
    }
    parts.extend(lemma.get(start..));
    parts
}
