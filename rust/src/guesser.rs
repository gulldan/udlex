//! Guesses the lemma of a word that no table holds.
//!
//! Candidates come from the edits that words with the same ending or beginning
//! take, from the words and lemmas that differ in diacritics alone, and from
//! the word itself. A sum of weights ranks them, learned at build time from the
//! language's own corpus; the winner gets compound boundaries where the corpus
//! writes them.
//!
//! The same code scores and trains, see [`Evidence`]: what a weight means is
//! written once.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::{Mutex, OnceLock};

use unicode_normalization::char::{decompose_canonical, is_combining_mark};

use crate::lexicon::Bytes;
use crate::normalization::{Casing, has_lowercase_mapping, into_nfc, joins_backwards, nfc};
use crate::rule::CaseAction;
use crate::sections::{Row, Sections, find, hash, mix};

/// Endings of 0 to 6 letters, then beginnings of 1 to 4, have voted on edits.
pub const ENDINGS: usize = 7;
const BEGINNINGS: usize = 4;
const LEVELS: usize = ENDINGS + BEGINNINGS;
/// How many edits one ending or beginning lists, the most frequent first.
pub const MAX_VOTES: usize = 8;
/// How many edits the endings of one word may propose.
const MAX_PROPOSALS: usize = 10;
/// Letters of the longest word that is searched for parts.
const LONGEST_COMPOUND: usize = 64;
/// How many guesses are kept, and the bytes of the longest word that is: names
/// and terms return within a text, and a guess costs as much as fifty lookups.
const REMEMBERED: usize = 1 << 14;
const LONGEST_REMEMBERED: usize = 64;
/// Added to every share, so that an edit that a level never saw has a logarithm.
const UNSEEN: f32 = 0.02;

/// What a weight is for. A group of several weights is followed by the next.
pub mod weight {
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

/// Numbers of the sections in the file.
pub mod section {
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
    pub const COUNT: usize = 14;
}

/// What tells apart the keys of one hash table.
pub mod seed {
    /// Plus the length of the ending.
    pub const ENDING: u64 = 0;
    /// Plus the length of the beginning.
    pub const BEGINNING: u64 = 100;
    /// Plus the length of the lemma's ending.
    pub const LEMMA_ENDING: u64 = 200;
    /// An ending or beginning of a word that a dictionary answers for.
    pub const ANSWERED: u64 = 210;
    pub const TEXT: u64 = 300;
}

/// How many letters stay out of a stored edit.
#[cfg(feature = "train")]
pub const MAX_CUT: usize = 20;

/// A way to turn a form into its lemma: what to cut and add at either end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Edit<T> {
    pub front_cut: usize,
    pub back_cut: usize,
    pub case: CaseAction,
    pub front: T,
    pub back: T,
}

impl<T: AsRef<str>> Edit<T> {
    /// Appends the lemma that the edit makes; `None` when nothing of the word
    /// would stay. `Keep` takes the letters of `original`, spelled like `basis`
    /// but for case.
    pub fn write(
        &self,
        lemma: &mut String,
        basis: &str,
        original: &str,
        casing: Casing,
    ) -> Option<()> {
        let source = if self.case == CaseAction::Keep {
            original
        } else {
            basis
        };
        let start = match self.front_cut {
            0 => 0,
            cut => source.char_indices().nth(cut)?.0,
        };
        let end = match self.back_cut.checked_sub(1) {
            None => source.len(),
            Some(cut) => source.char_indices().rev().nth(cut)?.0,
        };
        let kept = source.get(start..end).filter(|kept| !kept.is_empty())?;
        let parts = [self.front.as_ref(), kept, self.back.as_ref()];
        let cased = matches!(self.case, CaseAction::Title | CaseAction::Upper);
        if cased || joins_backwards(kept) || joins_backwards(self.back.as_ref()) {
            let mut text = parts.concat();
            if cased {
                text = self.case.apply_with(&text, casing);
            }
            lemma.push_str(&into_nfc(text));
        } else {
            lemma.extend(parts);
        }
        Some(())
    }
}

/// Lowercase text without its combining marks.
pub fn accentless(text: &str, casing: Casing) -> String {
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

/// The last `length` characters, or all of them.
pub fn ending(text: &str, length: usize) -> &str {
    length
        .checked_sub(1)
        .map_or("", |last| match text.char_indices().rev().nth(last) {
            Some((start, _)) => text.get(start..).unwrap_or(text),
            None => text,
        })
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

/// All lowercase, one capital in front, all capitals, or any other mixture.
pub fn capitals(text: &str) -> usize {
    if !has_lowercase_mapping(text) {
        return 0;
    }
    let mut characters = text.chars();
    let first = characters.next().is_some_and(char::is_uppercase);
    let further = characters.any(char::is_uppercase);
    match (first, further) {
        (false, false) => 0,
        (true, false) => 1,
        (true, true) if !text.chars().any(char::is_lowercase) => 2,
        _ => 3,
    }
}

/// Calls `visit` with the level and the hash of every ending and beginning.
pub fn for_each_level(lowered: &str, mut visit: impl FnMut(usize, u64)) {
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

/// What speaks for a candidate: a score, or the features a trainer weighs.
pub trait Evidence: Clone + Default {
    fn add(&mut self, guesser: &Guesser, weight: usize, value: f32);
    /// Adds a value of its own to each of `all`.
    fn add_each(all: &mut [Self], guesser: &Guesser, weight: usize, values: &[f32]) {
        for (one, &value) in all.iter_mut().zip(values) {
            one.add(guesser, weight, value);
        }
    }
    fn join(&mut self, other: &Self);
}

/// The weighted sum.
#[derive(Clone, Copy, Default)]
pub struct Score(pub f32);

impl Evidence for Score {
    #[allow(clippy::suboptimal_flops)] // a fused step is a library call on x86-64
    fn add(&mut self, guesser: &Guesser, weight: usize, value: f32) {
        self.0 += guesser.weight(weight) * value;
    }

    #[allow(clippy::suboptimal_flops)] // a fused step is a library call on x86-64
    fn add_each(all: &mut [Self], guesser: &Guesser, weight: usize, values: &[f32]) {
        let weight = guesser.weight(weight);
        for (score, value) in all.iter_mut().zip(values) {
            score.0 += weight * value;
        }
    }

    fn join(&mut self, other: &Self) {
        self.0 += other.0;
    }
}

/// A lemma with what speaks for it.
struct Candidate<E> {
    range: Range<usize>,
    hash: u64,
    evidence: E,
}

/// The candidates of one word, whose text lies in one string.
pub struct Candidates<E> {
    text: String,
    list: Vec<Candidate<E>>,
}

impl<E: Evidence> Candidates<E> {
    fn lemma(&self, candidate: &Candidate<E>) -> &str {
        self.text.get(candidate.range.clone()).unwrap_or_default()
    }

    /// Every candidate with its evidence.
    #[cfg(feature = "train")]
    pub fn into_evidence(self, correct: &str) -> (Vec<E>, Option<usize>) {
        let place = self
            .list
            .iter()
            .position(|candidate| self.lemma(candidate) == correct);
        let evidence = self.list.into_iter().map(|candidate| candidate.evidence);
        (evidence.collect(), place)
    }

    /// The evidence of the lemma written from `start` on, which joins the list
    /// unless it is there.
    fn written(&mut self, start: usize) -> &mut E {
        let lemma = self.text.get(start..).unwrap_or_default();
        let hash = hash(seed::TEXT, lemma);
        let known = self
            .list
            .iter()
            .position(|candidate| candidate.hash == hash && self.lemma(candidate) == lemma);
        let index = if let Some(index) = known {
            self.text.truncate(start);
            index
        } else {
            self.list.push(Candidate {
                range: start..self.text.len(),
                hash,
                evidence: E::default(),
            });
            self.list.len().saturating_sub(1)
        };
        #[expect(clippy::indexing_slicing, reason = "found or pushed just above")]
        &mut self.list[index].evidence
    }

    fn insert(&mut self, lemma: &str) -> &mut E {
        let start = self.text.len();
        self.text.push_str(lemma);
        self.written(start)
    }
}

/// The word to guess for, prepared once for every candidate.
pub struct Word<'a> {
    form: Cow<'a, str>,
    lowered: Cow<'a, str>,
    /// What edits apply to: `lowered`, without marks where lemmas have none.
    basis: Cow<'a, str>,
    /// Twice its [`capitals`], and one more for a digit.
    shape: usize,
    opens: bool,
    /// What the dictionaries answer, and whether for the word as spelled.
    dictionary: Option<(&'a str, bool)>,
}

/// A training pair, whose own votes must not speak for it.
#[derive(Clone, Copy)]
pub struct Held<'a> {
    pub edit: Option<u32>,
    pub lemma: &'a str,
}

/// The votes of the corpus words that share one ending or beginning.
#[derive(Clone, Copy)]
struct Level {
    total: u32,
    edits: [u32; MAX_VOTES],
    counts: [u32; MAX_VOTES],
}

impl Level {
    /// Reads a row without the votes of the pair held out; `None` when no other
    /// word has voted.
    fn read(mut row: Row<'_>, held: Option<Held<'_>>) -> Option<Self> {
        let total = row.number()?;
        let mut level = Self {
            total: total.saturating_sub(u32::from(held.is_some())),
            edits: [u32::MAX; MAX_VOTES],
            counts: [0; MAX_VOTES],
        };
        let held = held.and_then(|held| held.edit);
        let mut places = level.edits.iter_mut().zip(&mut level.counts);
        for _ in 0..row.number()? {
            let (edit, count) = (row.number()?, row.number()?);
            let count = count.saturating_sub(u32::from(held == Some(edit)));
            if count > 0 {
                let Some(place) = places.next() else {
                    break;
                };
                (*place.0, *place.1) = (edit, count);
            }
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

/// A word with what [`Guesser::guess`] answered.
struct Remembered {
    hash: u64,
    form: Box<str>,
    lemma: Option<Box<str>>,
}

type Slot = Mutex<Option<Box<Remembered>>>;

/// A language's guesser, read from its file.
pub struct Guesser {
    sections: Sections,
    casing: Casing,
    edits: usize,
    folds: bool,
    boundary: Option<char>,
    /// The weights before those of the edits, which every candidate needs.
    named: Vec<f32>,
    /// More than the hashed endings of a lemma can add to a score.
    most_from_endings: f32,
    /// More than a lemma gains by being the restored one of another.
    most_from_restoring: f32,
    /// The last guesses; a word may be at the slot of its hash or next to it.
    recent: OnceLock<Box<[Slot]>>,
}

impl std::fmt::Debug for Guesser {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Guesser")
            .field("edits", &self.edits)
            .field("boundary", &self.boundary)
            .finish_non_exhaustive()
    }
}

impl Guesser {
    /// Opens a file that the builder wrote; `None` when it is not one.
    pub fn open(bytes: Bytes, casing: Casing) -> Option<Self> {
        let sections = Sections::open(bytes, section::COUNT)?;
        let mut header = Row::at(sections.get(section::HEADER), 0)?;
        let (folds, boundary) = (header.number()? != 0, header.number()?);
        let edits = header.number()? as usize;
        let weights = weight::EDITS
            .checked_add(edits)?
            .checked_add(weight::HASHED)?;
        let mut row = Row::at(sections.get(section::WEIGHTS), 0)?;
        let named = (0..weight::EDITS).map_while(|_| row.float()).collect();
        if sections.get(section::WEIGHTS).len() != weights.checked_mul(4)? {
            return None;
        }
        let (floats, _) = sections.get(section::WEIGHTS).as_chunks::<4>();
        let hashed = floats.iter().rev().take(weight::HASHED);
        let hashed = hashed.map(|&float| f32::from_le_bytes(float));
        let mut guesser = Self {
            named,
            // The sums of floats are off by less than this.
            most_from_endings: hashed.fold(f32::MIN, f32::max).mul_add(3.0, 0.01),
            most_from_restoring: 0.0,
            casing,
            edits,
            folds,
            boundary: char::from_u32(boundary).filter(|&mark| mark != '\0'),
            recent: OnceLock::new(),
            sections,
        };
        guesser.most_from_restoring = guesser.most(weight::RESTORED, 1, 1)
            + guesser.most(weight::RESTORED.saturating_add(1), 4, 1);
        Some(guesser)
    }

    /// The file it was read from.
    #[cfg(feature = "train")]
    pub fn file(&self) -> &[u8] {
        self.sections.file()
    }

    fn weight(&self, number: usize) -> f32 {
        if let Some(&weight) = self.named.get(number) {
            return weight;
        }
        Row::at(
            self.sections.get(section::WEIGHTS),
            number.saturating_mul(4),
        )
        .and_then(|mut row| row.float())
        .unwrap_or_default()
    }

    /// The lemma of a word outside the tables, or of one that the dictionaries
    /// know in lowercase only. `None` when it is the word, or their answer.
    pub fn guess(
        &self,
        form: &str,
        lowered: &str,
        opens: bool,
        dictionary: Option<&str>,
    ) -> Option<String> {
        if !lowered.chars().any(char::is_alphabetic) {
            return None;
        }
        let new = || {
            let word = self.word(form, lowered, opens, dictionary.map(|lemma| (lemma, false)));
            let known = dictionary.unwrap_or(&word.form);
            self.best(&word).filter(|lemma| lemma != known)
        };
        if form.len() > LONGEST_REMEMBERED {
            return new();
        }
        let state = mix(
            u64::from(opens),
            dictionary.map_or(0, |lemma| hash(1, lemma)),
        );
        let hash = hash(state, form);
        let recent = self
            .recent
            .get_or_init(|| (0..REMEMBERED).map(|_| Mutex::new(None)).collect());
        #[expect(clippy::cast_possible_truncation, reason = "only the low bits matter")]
        let place = hash as usize & (REMEMBERED - 1);
        let slots = [recent.get(place), recent.get(place ^ 1)];
        // Another thread may be at a slot, or was when the process forked.
        for slot in slots.into_iter().flatten() {
            if let Ok(slot) = slot.try_lock()
                && let Some(known) = slot.as_deref()
                && known.hash == hash
                && *known.form == *form
            {
                return known.lemma.as_deref().map(str::to_owned);
            }
        }
        let lemma = new();
        let free = |slot: &&Slot| slot.try_lock().is_ok_and(|slot| slot.is_none());
        let slot = slots.into_iter().flatten().find(free).or(slots[0]);
        if let Some(mut slot) = slot.and_then(|slot| slot.try_lock().ok()) {
            *slot = Some(Box::new(Remembered {
                hash,
                form: form.into(),
                lemma: lemma.as_deref().map(Box::from),
            }));
        }
        lemma
    }

    /// The candidate with the highest score, the earlier one of equals. Most
    /// cannot reach the best one so far, whatever they would still gain, and are
    /// not weighed to the end.
    pub fn best(&self, word: &Word<'_>) -> Option<String> {
        let mut list = self.proposed::<Score>(word, None);
        let leading = list.list.iter().map(|candidate| candidate.evidence.0);
        let leader = leading
            .enumerate()
            .reduce(|best, next| if next.1 > best.1 { next } else { best })?;
        let gain = self.most_from_lemma(word);
        let mut best = (leader.0, f32::NEG_INFINITY);
        let weigh = |list: &Candidates<Score>, index: usize, best: &mut (usize, f32)| {
            let Some(candidate) = list.list.get(index) else {
                return;
            };
            let (mut score, lemma) = (candidate.evidence, list.lemma(candidate));
            if score.0 + gain < best.1 {
                return;
            }
            self.weigh_lemma(&mut score, lemma, candidate.hash, word, None);
            if score.0 + self.most_from_endings < best.1 {
                return;
            }
            self.weigh_endings(&mut score, lemma);
            if score.0 > best.1 || (score.0 >= best.1 && index < best.0) {
                *best = (index, score.0);
            }
        };
        weigh(&list, leader.0, &mut best);
        let proposed = list.list.len();
        for index in (0..proposed).filter(|&index| index != leader.0) {
            weigh(&list, index, &mut best);
        }
        let gain = gain + self.most_from_restoring;
        for index in 0..proposed {
            let beaten = |score: &Score| score.0 + gain < best.1;
            if list
                .list
                .get(index)
                .is_some_and(|source| !beaten(&source.evidence))
            {
                self.restored(&mut list, index, beaten);
            }
        }
        for index in proposed..list.list.len() {
            weigh(&list, index, &mut best);
        }
        Some(self.divided(list.lemma(list.list.get(best.0)?)))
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

    pub fn word<'a>(
        &self,
        form: &'a str,
        lowered: &'a str,
        opens: bool,
        dictionary: Option<(&'a str, bool)>,
    ) -> Word<'a> {
        let (form, lowered) = (nfc(form), nfc(lowered));
        let basis = if self.folds {
            into_nfc(unmarked(&lowered)).into()
        } else {
            lowered.clone()
        };
        let shape = capitals(&form)
            .saturating_mul(2)
            .saturating_add(usize::from(form.contains(|c: char| c.is_ascii_digit())));
        Word {
            form,
            lowered,
            basis,
            shape,
            opens,
            dictionary,
        }
    }

    /// Whether the edit cuts or adds anything in front, read without the rest of it.
    fn changes_front(&self, edit: u32) -> bool {
        let edits = self.sections.get(section::EDITS);
        let number = |field: usize| {
            let at = (edit as usize).checked_mul(24)?.checked_add(field)?;
            Row::at(edits, at)?.number()
        };
        // How many letters it cuts, and how many bytes it adds.
        number(0) > Some(0) || number(16) > Some(0)
    }

    fn edit(&self, number: u32) -> Option<Edit<&str>> {
        let mut row = Row::at(
            self.sections.get(section::EDITS),
            (number as usize).checked_mul(24)?,
        )?;
        let (front_cut, back_cut) = (row.number()? as usize, row.number()? as usize);
        let case = CaseAction::from_byte(u8::try_from(row.number()?).ok()?)?;
        let mut text = Row::at(self.sections.get(section::TEXT), row.number()? as usize)?;
        let mut part = |length: u32| std::str::from_utf8(text.bytes(length as usize)?).ok();
        Some(Edit {
            front_cut,
            back_cut,
            case,
            front: part(row.number()?)?,
            back: part(row.number()?)?,
        })
    }

    /// Every candidate with what speaks for it. `held` leaves the votes of one
    /// training pair out, or the pair would vote for itself.
    #[cfg(feature = "train")]
    pub fn candidates<E: Evidence>(
        &self,
        word: &Word<'_>,
        held: Option<Held<'_>>,
    ) -> Candidates<E> {
        let mut list = self.proposed(word, held);
        for index in 0..list.list.len() {
            self.restored(&mut list, index, |_| false);
        }
        let Candidates {
            text,
            list: entries,
        } = &mut list;
        for entry in entries {
            let lemma = text.get(entry.range.clone()).unwrap_or_default();
            self.weigh_lemma(&mut entry.evidence, lemma, entry.hash, word, held);
            self.weigh_endings(&mut entry.evidence, lemma);
        }
        list
    }

    /// The candidates that the word itself gives, before their lemmas are
    /// weighed.
    fn proposed<E: Evidence>(&self, word: &Word<'_>, held: Option<Held<'_>>) -> Candidates<E> {
        let mut levels = [None; LEVELS];
        let mut keys = [0; LEVELS];
        for_each_level(&word.lowered, |number, key| {
            if let (Some(level), Some(kept)) = (levels.get_mut(number), keys.get_mut(number)) {
                *kept = key;
                *level = Row::find(
                    self.sections.get(section::LEVEL_SLOTS),
                    self.sections.get(section::LEVELS),
                    key,
                )
                .and_then(|row| Level::read(row, held));
            }
        });

        let mut list: Candidates<E> = Candidates {
            text: String::with_capacity(word.form.len().saturating_mul(16)),
            list: Vec::with_capacity(24),
        };
        self.edited(&mut list, word, &levels);
        if let Some((lemma, as_spelled)) = word.dictionary {
            let evidence = list.insert(lemma);
            evidence.add(self, weight::DICTIONARY, 1.0);
            let shaped = capitals(lemma).saturating_mul(8).saturating_add(word.shape);
            let shaped = weight::DICTIONARY.saturating_add(1).saturating_add(shaped);
            evidence.add(self, shaped, 1.0);
            let spelled = usize::from(as_spelled).saturating_add(33);
            evidence.add(self, weight::DICTIONARY.saturating_add(spelled), 1.0);
            for key in keys.into_iter().filter(|&key| key != 0) {
                evidence.add(self, self.hashed(mix(seed::ANSWERED, key)), 1.0);
            }
        }
        let copies = [
            (weight::COPY, &*word.form),
            (weight::LOWERED, &*word.lowered),
        ];
        let different = if word.form == word.lowered { 1 } else { 2 };
        for (number, lemma) in copies.into_iter().take(different) {
            let evidence = list.insert(lemma);
            evidence.add(self, number, 1.0);
            let shaped = number.saturating_add(1).saturating_add(word.shape);
            evidence.add(self, shaped, 1.0);
        }
        self.twins(&mut list, word, held);
        list
    }

    /// Candidates of the edits that the word's endings and beginnings took.
    fn edited<E: Evidence>(
        &self,
        list: &mut Candidates<E>,
        word: &Word<'_>,
        levels: &[Option<Level>; LEVELS],
    ) {
        let (endings, beginnings) = levels.split_at(ENDINGS);
        let mut proposals: Vec<u32> = Vec::with_capacity(16);
        // The longest ending proposes first.
        let longest_first = endings.iter().rev().flatten();
        for (edit, _) in longest_first.flat_map(Level::votes) {
            if proposals.len() == MAX_PROPOSALS {
                break;
            }
            if !proposals.contains(&edit) {
                proposals.push(edit);
            }
        }
        // Beginnings only speak for the edits that change the beginning.
        let beginnings = beginnings.iter().rev().flatten();
        for (edit, _) in beginnings.flat_map(Level::votes) {
            if self.changes_front(edit) && !proposals.contains(&edit) {
                proposals.push(edit);
            }
        }

        // What speaks for every proposal alike, and for each.
        let mut shared = E::default();
        let mut evidence = vec![E::default(); proposals.len()];
        let mut values = vec![0.0; proposals.len()];
        let unseen = logarithm(UNSEEN);
        for (at, level) in levels.iter().enumerate() {
            let Some(level) = level else {
                shared.add(self, weight::MISSING.saturating_add(at), 1.0);
                continue;
            };
            values.fill(unseen);
            for ((edit, _), seen) in level.votes().zip(level.shares()) {
                for (share, &proposed) in values.iter_mut().zip(&proposals) {
                    // Without a branch a compiler compares several at once.
                    *share = if proposed == edit { seen } else { *share };
                }
            }
            let weight = weight::SHARE.saturating_add(at);
            E::add_each(&mut evidence, self, weight, &values);
            if level.total < 3 {
                let weight = weight::RARE.saturating_add(at);
                E::add_each(&mut evidence, self, weight, &values);
            }
        }
        let longest = endings.iter().rposition(Option::is_some).unwrap_or(0);
        shared.add(self, weight::LONGEST.saturating_add(longest), 1.0);

        self.leads(&proposals, &mut evidence, endings);

        let bare;
        let original = if self.folds {
            bare = into_nfc(unmarked(&word.form));
            &*bare
        } else {
            &*word.form
        };
        let letters = word.lowered.chars().count();
        for (number, mut evidence) in proposals.into_iter().zip(evidence) {
            let start = list.text.len();
            let Some(edit) = self.edit(number) else {
                continue;
            };
            if edit
                .write(&mut list.text, &word.basis, original, self.casing)
                .is_none()
            {
                continue;
            }
            evidence.join(&shared);
            evidence.add(self, weight::EDITS.saturating_add(number as usize), 1.0);
            let stem = letters.saturating_sub(edit.front_cut.saturating_add(edit.back_cut));
            evidence.add(self, weight::STEM.saturating_add(stem.min(5)), 1.0);
            let quarters = stem.saturating_mul(4).checked_div(letters).unwrap_or(0);
            evidence.add(self, weight::KEPT.saturating_add(quarters), 1.0);
            list.written(start).join(&evidence);
        }
    }

    /// Marks the edits that lead at the longest endings with enough words.
    fn leads<E: Evidence>(&self, proposals: &[u32], evidence: &mut [E], endings: &[Option<Level>]) {
        for (rank, least) in [2, 5, 20].into_iter().enumerate() {
            let leader = endings
                .iter()
                .enumerate()
                .rev()
                .find_map(|(length, level)| {
                    let level = level.as_ref()?;
                    (level.total >= least).then_some((length, level))
                });
            let Some((length, level)) = leader else {
                continue;
            };
            let first = level.votes().reduce(|best, next| {
                if (next.1, best.0) > (best.1, next.0) {
                    next
                } else {
                    best
                }
            });
            let place = proposals
                .iter()
                .position(|&known| first.is_some_and(|first| first.0 == known));
            if let Some(evidence) = place.and_then(|place| evidence.get_mut(place)) {
                evidence.add(self, weight::LEADS.saturating_add(rank), 1.0);
                let at = rank.saturating_mul(ENDINGS).saturating_add(length);
                evidence.add(self, weight::LEADS_AT.saturating_add(at), 1.0);
            }
        }
    }

    /// Lemmas of the corpus words that differ from this one in marks alone.
    fn twins<E: Evidence>(
        &self,
        list: &mut Candidates<E>,
        word: &Word<'_>,
        held: Option<Held<'_>>,
    ) {
        let slots = self.sections.get(section::TWIN_SLOTS);
        if slots.is_empty() {
            return;
        }
        let key = hash(seed::TEXT, &unmarked(&word.lowered));
        let Some(mut row) = Row::find(slots, self.sections.get(section::TWINS), key) else {
            return;
        };
        let (Some(total), Some(count)) = (row.number(), row.number()) else {
            return;
        };
        let total = total.saturating_sub(u32::from(held.is_some()));
        for _ in 0..count {
            let (Some(count), Some(lemma)) = (row.number(), row.text()) else {
                return;
            };
            let own = held.is_some_and(|held| held.lemma == lemma);
            let count = count.saturating_sub(u32::from(own));
            if count == 0 {
                continue;
            }
            let share = logarithm(count as f32 / total as f32);
            let evidence = list.insert(lemma);
            evidence.add(self, weight::TWIN, 1.0);
            evidence.add(self, weight::TWIN.saturating_add(1), share);
            let class = weight::TWIN
                .saturating_add(1)
                .saturating_add(count.min(3) as usize);
            evidence.add(self, class, 1.0);
        }
    }

    /// Known lemmas that differ from the candidate at `index` in marks alone;
    /// what speaks for the candidate speaks for them, unless an earlier one that
    /// is `beaten` has the same lemmas.
    fn restored<E: Evidence>(
        &self,
        list: &mut Candidates<E>,
        index: usize,
        beaten: impl Fn(&E) -> bool,
    ) {
        let slots = self.sections.get(section::RESTORED_SLOTS);
        let bare = |candidate: &Candidate<E>| {
            let lemma = list.lemma(candidate);
            if lemma.is_ascii() && !lemma.bytes().any(|byte| byte.is_ascii_uppercase()) {
                candidate.hash
            } else {
                hash(seed::TEXT, &accentless(lemma, self.casing))
            }
        };
        let Some(source) = list.list.get(index).filter(|_| !slots.is_empty()) else {
            return;
        };
        let key = bare(source);
        let Some(mut row) = Row::find(slots, self.sections.get(section::RESTORED), key) else {
            return;
        };
        let mut earlier = list.list.iter().take(index);
        if earlier.any(|earlier| beaten(&earlier.evidence) && bare(earlier) == key) {
            return;
        }
        let evidence = source.evidence.clone();
        for rank in 0..row.number().unwrap_or(0).min(4) {
            let Some(lemma) = row.text() else {
                return;
            };
            let key = hash(seed::TEXT, lemma);
            if list.list.iter().any(|known| known.hash == key) {
                continue;
            }
            let restored = list.insert(lemma);
            restored.join(&evidence);
            restored.add(self, weight::RESTORED, 1.0);
            let ranked = weight::RESTORED
                .saturating_add(1)
                .saturating_add(rank as usize);
            restored.add(self, ranked, 1.0);
        }
    }

    /// What the lemma itself says, wherever it came from.
    fn weigh_lemma<E: Evidence>(
        &self,
        evidence: &mut E,
        lemma: &str,
        hash: u64,
        word: &Word<'_>,
        held: Option<Held<'_>>,
    ) {
        let (count, listed) = self.lemma(hash);
        let own = held.is_some_and(|held| held.lemma == lemma);
        let frequency = match count.saturating_sub(u32::from(own)) {
            0 => 0,
            1 => 1,
            2..=4 => 2,
            _ => 3_usize,
        };
        let listed = usize::from(listed);
        let answered = usize::from(word.dictionary.is_some());
        let written = capitals(lemma);
        let pair =
            |high: usize, low: usize, size: usize| high.saturating_mul(size).saturating_add(low);
        for (group, member) in [
            (weight::FREQUENCY, frequency),
            (weight::LISTED, listed),
            (weight::KNOWN, pair(pair(frequency, listed, 2), answered, 2)),
            (weight::CAPITALS, pair(written, word.shape, 8)),
            (
                weight::SAME,
                pair(usize::from(lemma == word.form), answered, 2),
            ),
            (
                weight::OPENING,
                pair(
                    pair(usize::from(word.opens), written, 4),
                    word.shape >> 1,
                    4,
                ),
            ),
        ] {
            evidence.add(self, group.saturating_add(member), 1.0);
        }
    }

    /// What the last letters of a lemma say.
    fn weigh_endings<E: Evidence>(&self, evidence: &mut E, lemma: &str) {
        for length in 1..=3 {
            let key = hash(
                seed::LEMMA_ENDING.saturating_add(length as u64),
                ending(lemma, length),
            );
            evidence.add(self, self.hashed(key), 1.0);
        }
    }

    /// The weight that a hashed feature shares with others.
    const fn hashed(&self, key: u64) -> usize {
        #[expect(clippy::cast_possible_truncation, reason = "only the low bits matter")]
        let bucket = key as usize & (weight::HASHED - 1);
        weight::EDITS
            .saturating_add(self.edits)
            .saturating_add(bucket)
    }

    /// In how many corpus words the lemma occurs, up to seven, and whether a
    /// dictionary lists it.
    fn lemma(&self, hash: u64) -> (u32, bool) {
        let value = find(self.sections.get(section::LEMMA_SLOTS), hash).unwrap_or(0);
        (value & 7, value & 8 != 0)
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
    #[allow(clippy::suboptimal_flops)] // a fused step is a library call on x86-64
    fn first_part<'t>(&self, text: &'t str, first: bool) -> Option<(&'t str, &'t str)> {
        // Every split reads the whole word again.
        if text.chars().nth(LONGEST_COMPOUND).is_some() {
            return None;
        }
        let weights = self.sections.get(section::PART_WEIGHTS);
        let score = |split: Option<usize>| {
            let mut score = 0.0_f32;
            self.weigh_split(text, split, first, None, |number, value| {
                let weight = Row::at(weights, number.saturating_mul(4))
                    .and_then(|mut row| row.float())
                    .unwrap_or_default();
                score += weight * value;
            })
            .then_some(score)
        };
        let mut best = (score(None)?, None);
        for (at, _) in text.char_indices().skip(1) {
            if let Some(score) = score(Some(at)).filter(|&score| score > best.0) {
                best = (score, Some(at));
            }
        }
        text.split_at_checked(best.1?)
    }

    /// What speaks for a boundary at `split`, or for none in `text`. `own` are
    /// the counts of the training compound itself. False when the corpus has
    /// neither side as a part.
    pub fn weigh_split(
        &self,
        text: &str,
        split: Option<usize>,
        first: bool,
        own: Option<&OwnParts<'_>>,
        mut add: impl FnMut(usize, f32),
    ) -> bool {
        // As a first part, as the last one and as a word of one part.
        let counts = |text: &str| {
            let key = hash(seed::TEXT, text);
            let mut row = Row::find(
                self.sections.get(section::PART_SLOTS),
                self.sections.get(section::PARTS),
                key,
            );
            let own = own.map_or([None; 3], |own| own.0);
            let counts = own.map(|own| {
                let counted = row.as_mut().and_then(Row::number).unwrap_or(0);
                counted.saturating_sub(u32::from(own == Some(text)))
            });
            (counts, key)
        };
        let logarithm = |count: u32| logarithm(count as f32 + 0.1);
        let listed = |key: u64| f32::from(u8::from(self.lemma(key).1));
        let Some((head, tail)) = split.and_then(|at| text.split_at_checked(at)) else {
            let ([_, back, whole], key) = counts(text);
            add(part_weight::ONE, 1.0);
            add(part_weight::WHOLE, logarithm(whole));
            add(part_weight::LENGTH, text.chars().count() as f32 / 10.0);
            add(part_weight::LISTED, listed(key));
            add(part_weight::FIRST.saturating_add(usize::from(first)), 1.0);
            add(part_weight::LAST, logarithm(back));
            return true;
        };
        let ([heads, ..], head_key) = counts(head);
        let ([_, back, whole], tail_key) = counts(tail);
        let tails = back.saturating_add(whole);
        if heads == 0 && tails == 0 {
            return false;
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
        true
    }
}

/// What a training compound itself adds to the counts of its parts, as a first
/// part, as the last one and as a word of one part.
#[derive(Clone, Copy)]
pub struct OwnParts<'a>(pub [Option<&'a str>; 3]);

/// What the weights of the compound splitter are for.
pub mod part_weight {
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
    #[cfg(feature = "train")]
    pub const COUNT: usize = 31;
}

/// The parts between the boundaries inside a lemma; a mark at either end is a
/// letter like any other.
pub fn inner_parts(lemma: &str, mark: char) -> Vec<&str> {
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
