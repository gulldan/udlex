//! Writes the lemma of an unknown word letter by letter.
//!
//! Every letter is kept, dropped or replaced, alone or with others around it. The
//! runs of up to six letters in a word vote on what becomes of the letters inside
//! them, its ending on that of the last letters, alone and with the capitals of the
//! form, and its beginning on that of the first ones. After a letter that changed, that
//! change and the letters written so far vote on the next two. The best few ways are
//! written out, in the capitals that such words have in the corpus.
//!
//! Every question to the file is a path of a few steps in one tree. A place of the tree
//! holds the sum of what all places on the way to it say, so a word reads one row of
//! votes for each of its letters. Sums are of whole numbers: every machine gives the
//! same answer.

#![allow(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "places are bounded by the arrays they are for; what the file says is \
              looked up with `get`"
)]

use super::spelling::{Speller, apart};
use crate::normalization::{Casing, never_joins};
use crate::sections::{Row, prefetch};

/// Letters of the longest word that is written.
/// shortcut: a longer one is its own lemma; raise it when a language has many of them.
pub const LONGEST: usize = 48;
/// What can become of one letter: the changes that are common in the language, in the
/// same places for all letters, then those of the letter alone.
pub const COMMON: usize = 8;
pub const OPTIONS: usize = 2 * COMMON;
/// Steps of the longest path, and so letters of the longest run, with the edge of the
/// word that it may take in.
#[cfg(feature = "train")]
pub const STEPS: usize = 6;
/// Scores are logarithms of chances, so many to one, and a vote counts so many.
pub const UNIT: i32 = 32;
pub const VOTE: i32 = 2;
/// Ways that go on from one letter to the next.
pub const WAYS: usize = 16;
/// What is so much less likely than the best is not looked at.
pub const FAR: i32 = 4 * UNIT;
/// How far the letter itself has to lead for a change before it to make no difference.
const STAYS: i32 = 8 * UNIT;
/// Lemmas that are written out at most.
pub const WRITTEN: usize = 16;

/// The classes of letters: what stands before and after a word, any letter that
/// the corpus hardly has, and the first one with a class of its own.
pub const EDGE: u8 = 1;
pub const RARE: u8 = 2;
pub const FIRST: usize = 3;

/// The change of a letter that stays as it is, which every letter has first.
pub const KEPT: u16 = 0;

/// The capitals of a lemma.
pub const SMALL: usize = 0;
pub const AS_FORM: usize = 1;
pub const TITLE: usize = 2;
pub const UPPER: usize = 3;
/// What a form can look like, see [`shape`](super::spelling::shape).
pub const SHAPES: usize = 16;

/// Where paths begin: the letters from one on, those of the word from the last one on
/// and from the first one on, those written so far, those that speak for capitals, and
/// those after a change.
pub mod root {
    use super::SHAPES;

    pub const RUN: u64 = 0;
    pub const ENDING: u64 = 1;
    pub const BEGINNING: u64 = 2;
    /// One for none, one, two and more letters to come.
    pub const WRITTEN: u64 = 3;
    /// Six of each shape: five for the last letters of the word, its first ones, its length,
    /// what became of its last letter, and the last letters of the lemma, and one for what
    /// becomes of the last letters.
    pub const CAPITALS: u64 = WRITTEN + 4;
    pub const SHAPED: u64 = 5;
    /// Three of each change: for the letters behind it, for the changed letter and those,
    /// and for the change before it and those.
    pub const CHANGED: u64 = CAPITALS + (SHAPED + 1) * SHAPES as u64;
}

/// A path: its root, then up to six labels, the first one highest.
const fn path(root: u64, labels: u64) -> u64 {
    root << 48 | labels
}

/// The first steps of a path.
#[cfg(feature = "train")]
pub const fn cut(path: u64, steps: usize) -> u64 {
    path & !(u64::MAX >> 16 >> (8 * steps))
}

/// A change as a label, where the rare ones are all alike.
fn label(change: u16) -> u64 {
    u64::from(change.saturating_add(1).min(255))
}

/// The classes of the letters of a word.
pub struct Classes {
    /// Nothing, an edge, the letters, and edges to the end.
    word: [u8; START + LONGEST + 8],
    pub letters: usize,
}

/// Where the first letter stands.
const START: usize = 8;

impl Classes {
    pub const fn new() -> Self {
        let mut word = [EDGE; START + LONGEST + 8];
        let mut at = 0;
        while at < START - 1 {
            word[at] = 0;
            at += 1;
        }
        Self { word, letters: 0 }
    }

    /// `false` when there is no room for another letter.
    pub const fn push(&mut self, class: u8) -> bool {
        if self.letters == LONGEST {
            return false;
        }
        self.word[START + self.letters] = class;
        self.letters += 1;
        true
    }

    /// The letters, the first one first.
    pub fn known(&self) -> &[u8] {
        &self.word[START..START + self.letters]
    }

    fn window(&self, first: usize) -> [u8; 8] {
        let window = self.word.get(first..).and_then(<[u8]>::first_chunk);
        window.copied().unwrap_or_default()
    }

    /// The letters from `start` on, where the edge before the word is 0.
    #[inline]
    pub fn run(&self, start: usize) -> u64 {
        path(
            root::RUN,
            u64::from_be_bytes(self.window(START - 1 + start)) >> 16,
        )
    }

    /// The letters from the last one on.
    #[inline]
    pub fn ending(&self) -> u64 {
        path(
            root::ENDING,
            u64::from_le_bytes(self.window(self.letters)) >> 16,
        )
    }

    /// The letters from the first one on.
    #[inline]
    pub fn beginning(&self) -> u64 {
        path(root::BEGINNING, self.run(1))
    }

    /// The letters from the last one on in a form that looks so.
    #[inline]
    pub fn shaped(&self, shape: usize) -> u64 {
        let root = root::CAPITALS + (root::SHAPED + 1) * shape as u64 + root::SHAPED;
        path(root, self.ending() & u64::MAX >> 16)
    }

    /// The four letters before the one at `at`, from 1 on, the last one highest.
    #[inline]
    pub fn before(&self, at: usize) -> u32 {
        let before = self.word.get(START + at - 5..);
        let before = before.and_then(<[u8]>::first_chunk).copied();
        u32::from_le_bytes(before.unwrap_or_default())
    }

    /// What speaks for the changes of the letter at `at`, from 1 on, after what became of
    /// the two before it, of the last one first, where `written` was written last. The
    /// first two where only the other one changed.
    #[inline]
    pub fn after(&self, at: usize, past: [u16; 2], written: u32) -> [u64; 4] {
        let to_come = (self.letters - at).min(3) as u64;
        let root = root::CHANGED + 3 * u64::from(past[0]);
        [
            path(root::WRITTEN + to_come, u64::from(written) << 16),
            path(root + 2, label(past[1]) << 40 | self.run(at) >> 8),
            path(root, self.run(at)),
            path(root + 1, self.run(at - 1)),
        ]
    }

    /// What speaks for the capitals of all lemmas of the word.
    #[inline]
    pub fn capitals(&self, shape: usize) -> [u64; 3] {
        let root = root::CAPITALS + (root::SHAPED + 1) * shape as u64;
        [
            path(root, self.ending() & u64::MAX >> 16),
            path(root + 1, self.run(1)),
            path(root + 2, (self.letters.min(6) as u64) << 40),
        ]
    }
}

/// What speaks for the capitals of a lemma that ends in `ending`, the last letter highest,
/// after what became of the last letter.
#[inline]
pub fn capitals_of(shape: usize, past: u16, ending: u32) -> [u64; 2] {
    let root = root::CAPITALS + (root::SHAPED + 1) * shape as u64;
    [
        path(root + 3, label(past) << 40),
        path(root + 4, u64::from(ending) << 16),
    ]
}

/// What speaks for the options of a letter: first for the common ones.
type Scores = [[i16; COMMON]; 2];

/// Letters that a run votes on, from its first one on, that the ending of a word votes on,
/// up to the last one, and that its beginning votes on, from the first one on.
pub const RUN: usize = 4;
pub const ENDING: usize = 12;
pub const BEGINNING: usize = 8;

/// A place of the tree: in the lowest four bytes where the next places are, to be crossed
/// with their labels, then in three its votes, twice the number of the first row and one
/// more where rows on the letters' own changes follow, and its label in the highest.
pub const PLACE: usize = 8;

/// The tree and the rows of votes, as they stand in the file.
#[derive(Clone, Copy)]
pub struct Votes<'a> {
    pub places: &'a [[u8; PLACE]],
    pub rows: &'a [[u8; COMMON]],
}

/// A walk along a path: the last known place, and the labels of the steps to come, the next
/// one highest.
#[derive(Clone, Copy, Default)]
pub struct Walk {
    last: u64,
    labels: u64,
}

impl Walk {
    /// The number of the first row of votes, and whether others on the letters' own
    /// changes follow.
    #[inline]
    pub const fn found(self) -> (usize, bool) {
        let votes = self.last >> 32 & 0xFF_FFFF;
        (votes as usize / 2, votes % 2 == 1)
    }
}

impl Votes<'_> {
    #[inline]
    fn place(&self, number: usize) -> u64 {
        let place = self.places.get(number);
        place.map_or(0, |place| u64::from_le_bytes(*place))
    }

    #[inline]
    pub fn start(&self, path: u64) -> Walk {
        Walk {
            last: self.place((path >> 48) as usize),
            labels: path << 16,
        }
    }

    /// Ends the walks at the last known places on their paths. They go side by side, without
    /// a branch that waits for what is read: so their reads of a step overlap.
    #[inline(never)]
    #[allow(clippy::needless_bitwise_bool, reason = "`&&` would be a branch")]
    pub fn walk(&self, walks: &mut [Walk]) {
        let mut left = 1;
        while left != 0 {
            left = 0;
            for walk in &mut *walks {
                let label = walk.labels >> 56;
                let next = self.place((walk.last as u32 ^ label as u32) as usize);
                // Behind the last label is none: a walk that has ended stays where it is.
                let goes = u64::from((label != 0) & (next >> 56 == label)).wrapping_neg();
                walk.last ^= (walk.last ^ next) & goes;
                walk.labels = walk.labels << 8 & goes;
                left |= walk.labels;
            }
        }
    }

    /// Adds rows of votes to the scores of as many letters.
    #[inline]
    fn add<const LETTERS: usize, const VOTES: usize>(
        &self,
        first: usize,
        scores: &mut [[i16; COMMON]],
    ) {
        let rows = self
            .rows
            .get(first..)
            .and_then(|rows| rows.as_flattened().first_chunk());
        let scores = scores.as_flattened_mut().first_chunk_mut::<VOTES>();
        if let (Some(rows), Some(scores)) = (rows, scores) {
            let rows: &[u8; VOTES] = rows;
            let mut sums = *scores;
            for (sum, &vote) in sums.iter_mut().zip(rows) {
                *sum = sum.wrapping_add(i16::from(vote as i8) * VOTE as i16);
            }
            *scores = sums;
        }
    }

    /// Adds what the last places of walks say of a single letter.
    #[inline]
    fn say(&self, walks: &[Walk], scores: &mut Scores) {
        for walk in walks {
            let (first, own) = walk.found();
            if own {
                self.add::<2, { 2 * COMMON }>(first, scores);
            } else {
                self.add::<1, COMMON>(first, scores);
            }
        }
    }
}

/// The highest score. Kept apart from its callers: only so does the compiler compare
/// eight scores at a time.
#[inline(never)]
fn highest(scores: &Scores) -> i16 {
    let [mut most, own] = *scores;
    for (most, own) in most.iter_mut().zip(own) {
        *most = own.max(*most);
    }
    most.into_iter().fold(i16::MIN, i16::max)
}

/// The options with more than a score, as bits.
#[inline(never)]
fn above(scores: &Scores, edge: i16) -> u16 {
    const BITS: [i16; COMMON] = [1, 2, 4, 8, 16, 32, 64, 128];
    let [common, own] = scores;
    let mut above = [0; COMMON];
    for (((above, &common), &own), bit) in above.iter_mut().zip(common).zip(own).zip(BITS) {
        *above = if common > edge { bit } else { 0 } | if own > edge { bit << 8 } else { 0 };
    }
    above.into_iter().fold(0, |all, above| all | above) as u16
}

/// What can become of one letter, and what speaks for it before any vote.
struct Choice {
    scores: Scores,
    changes: [u16; OPTIONS],
}

/// What becomes of a letter.
pub struct Change {
    pub before: Box<str>,
    pub keep: bool,
    pub after: Box<str>,
    /// The classes of what is written, the last four of each.
    ends: [u32; 2],
    counts: [u8; 2],
    /// Whether what is written never joins what stands before it.
    pub apart: bool,
}

impl Change {
    /// The last four letters written, the last one highest, when this becomes of a letter
    /// after `written`.
    #[inline]
    pub fn write(&self, written: u32, class: u8) -> u32 {
        let add = |written: u32, (classes, count): (u32, u8)| {
            let all = u64::from(classes) << 32 | u64::from(written);
            (all >> (8 * count)) as u32
        };
        let letter = (class.into(), u8::from(self.keep));
        let before = add(written, (self.ends[0], self.counts[0]));
        add(add(before, letter), (self.ends[1], self.counts[1]))
    }
}

/// What the file says beside the votes.
pub struct Letters {
    /// The place in `classes` of every 64 characters, up to the last one with a class.
    pages: Vec<u8>,
    classes: Vec<[u8; 64]>,
    choices: Vec<Choice>,
    pub changes: Vec<Change>,
    pub casing: Casing,
    /// The capitals of the lemmas of forms that look alike, where they are always the same.
    pub settled: [Option<u8>; SHAPES],
    /// Whether syllables of Hangul are taken apart into letters.
    pub hangul: bool,
    pub marks: Marks,
}

/// What the corpus writes between the parts of a lemma: a bit for each letter of ASCII.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Marks(u128);

impl Marks {
    pub fn new(marks: impl IntoIterator<Item = char>) -> Self {
        let bits = marks.into_iter().filter(char::is_ascii);
        Self(bits.fold(0, |bits, mark| bits | 1 << mark as u32))
    }

    #[inline]
    pub const fn has(self, letter: char) -> bool {
        letter.is_ascii() && self.0 >> letter as u32 & 1 == 1
    }
}

/// A lemma, as a part of [`Written::text`].
#[derive(Clone, Copy, Default)]
pub struct Lemma {
    pub start: usize,
    pub end: usize,
    /// The logarithm of its chance.
    pub chance: i32,
    /// The classes of its last letters, the last one highest.
    pub ending: u32,
}

/// The lemmas written for a word, the likeliest first.
#[derive(Default)]
pub struct Written {
    pub text: String,
    pub lemmas: Vec<Lemma>,
    /// Whether there is one alone, as it was enough.
    pub enough: bool,
}

/// How the letters of a word were written up to one of them.
#[derive(Clone, Copy, Default)]
pub struct Way {
    pub chance: i32,
    /// What became of the last two letters, of the last one first.
    pub past: [u16; 2],
    /// The last four letters written, the last one highest, where one of those changed.
    pub written: u32,
    /// The way that it goes on from.
    pub parent: u32,
}

/// The best ways, the likeliest first.
#[derive(Clone, Copy, Default)]
pub struct Ways {
    list: [Way; WAYS],
    count: usize,
}

impl Ways {
    /// The earlier of equals stays in front.
    #[inline]
    pub const fn add(&mut self, way: Way) {
        let mut place = self.count;
        if place == WAYS {
            place -= 1;
            if self.list[place].chance >= way.chance {
                return;
            }
        } else {
            self.count += 1;
        }
        while place > 0 && self.list[place - 1].chance < way.chance {
            self.list[place] = self.list[place - 1];
            place -= 1;
        }
        self.list[place] = way;
    }

    pub fn known(&self) -> &[Way] {
        &self.list[..self.count]
    }
}

/// What the ways did at the letters where they part: the change, and the way before.
pub struct Steps {
    letters: [u8; LONGEST],
    list: [[(u16, u16); WAYS]; LONGEST],
    count: usize,
}

/// The letters that change on a way, and their changes, with room for all letters.
pub type Changed = [(u16, u16); LONGEST];

/// What speaks for the options of the letters of a word, with room before and behind it for
/// votes on letters that it does not have.
struct Sums {
    common: [[i16; COMMON]; ENDING + LONGEST + BEGINNING],
    own: [[i16; COMMON]; ENDING + LONGEST + BEGINNING],
}

/// What became of the last letters on some ways, and the options of the next one then.
#[derive(Clone, Copy, Default)]
struct Past {
    changes: [u16; 2],
    written: u32,
    /// How many of the walks are for it and those before it.
    asked: usize,
    options: Weighed,
}

/// The pasts of the ways to one letter, each once: ways with the same one have the same
/// chances.
#[derive(Default)]
struct Pasts {
    list: [Past; WAYS],
    count: usize,
    walks: [[Walk; 4]; WAYS],
    asked: usize,
}

impl Pasts {
    /// The number of the past of a way to the letter at `at`, from 1 on. No question is about
    /// the fourth letter from the last.
    #[inline]
    fn number(&mut self, votes: Votes<'_>, word: &Classes, at: usize, way: &Way) -> usize {
        let written = way.written >> 8;
        let same = |past: &Past| (past.changes, past.written) == (way.past, written);
        if let Some(number) = self.list[..self.count].iter().position(same) {
            return number;
        }
        let paths = word.after(at, way.past, way.written);
        let paths = match way.past {
            [KEPT, KEPT] => &[],
            [KEPT, _] => &paths[..2],
            _ => &paths[..],
        };
        for (walk, path) in self.walks.as_flattened_mut()[self.asked..]
            .iter_mut()
            .zip(paths)
        {
            *walk = votes.start(*path);
        }
        self.asked += paths.len();
        let past = &mut self.list[self.count];
        (past.changes, past.written, past.asked) = (way.past, written, self.asked);
        self.count += 1;
        self.count - 1
    }

    /// Weighs the options of the letter after each past: `scores` is what else speaks for them.
    #[inline]
    fn weigh(&mut self, votes: Votes<'_>, scores: &Scores) {
        let walks = &mut self.walks.as_flattened_mut()[..self.asked];
        votes.walk(walks);
        let mut from = 0;
        for past in &mut self.list[..self.count] {
            let mut scores = *scores;
            votes.say(&walks[from..past.asked], &mut scores);
            past.options.weigh(&scores);
            from = past.asked;
        }
    }
}

/// The options that are not far behind the best, with the logarithms of their chances.
#[derive(Clone, Copy, Default)]
pub struct Weighed {
    list: [(u16, i16); OPTIONS],
    count: usize,
}

const REACH: usize = FAR as usize + 1;
/// `exp(-number / UNIT)` of 2^20.
const POWERS: [u32; REACH] = {
    // exp(-1 / 32) of 2^40.
    const STEP: u128 = 1_065_683_211_334;
    let mut powers = [0; REACH];
    let mut power: u128 = 1 << 40;
    let mut number = 0;
    while number < powers.len() {
        powers[number] = (power >> 20) as u32;
        power = (power * STEP) >> 40;
        number += 1;
    }
    powers
};

/// The logarithm of a sum of powers of which the largest is one.
#[inline]
const fn logarithm(sum: u32) -> i32 {
    /// For every 64th from one to two.
    const PARTS: [u8; 64] = {
        let mut parts = [0; 64];
        let mut at = 0;
        while at < 64 {
            // The number whose power is nearest to one over the middle of the part.
            let middle = (1 << 27) / (129 + 2 * at as u32);
            let mut number = 0;
            while POWERS[number] + POWERS[number + 1] > 2 * middle {
                number += 1;
            }
            parts[at] = number as u8;
            at += 1;
        }
        parts
    };
    let doubled = 11 - sum.leading_zeros() as i32;
    let part = sum >> (14 + doubled) & 63;
    // ln 2 is 22.18 units.
    PARTS[part as usize] as i32 + ((doubled * 2839) >> 7)
}

/// The logarithm of the sum of two chances.
pub fn either(one: i32, other: i32) -> i32 {
    let (high, low) = if one > other {
        (one, other)
    } else {
        (other, one)
    };
    let behind = (high - low).min(FAR) as usize;
    high + logarithm(POWERS[0] + POWERS[behind])
}

impl Weighed {
    #[inline]
    fn weigh(&mut self, scores: &Scores) {
        self.count = 0;
        let best = highest(scores);
        let mut near = above(scores, (i32::from(best) - FAR) as i16);
        let mut sum = 0;
        while near != 0 {
            let option = near.trailing_zeros() as usize;
            near &= near - 1;
            let behind = best.wrapping_sub(scores.as_flattened()[option]);
            sum += POWERS.get(behind as usize).copied().unwrap_or_default();
            self.list[self.count] = (option as u16, -behind);
            self.count += 1;
        }
        if self.count > 1 {
            let all = logarithm(sum) as i16;
            for (_, chance) in &mut self.list[..self.count] {
                *chance -= all;
            }
        }
    }

    pub fn known(&self) -> &[(u16, i16)] {
        &self.list[..self.count]
    }
}

/// Text stored after its length.
fn text<'a>(row: &mut Row<'a>) -> Option<&'a str> {
    let length = row.short()? as usize;
    std::str::from_utf8(row.bytes(length)?).ok()
}

impl Letters {
    /// Reads the sections beside the votes; `None` when they are damaged.
    pub fn open(
        mut alphabet: Row<'_>,
        mut changes: Row<'_>,
        mut choices: Row<'_>,
        casing: Casing,
    ) -> Option<Self> {
        let mut letters = Self {
            pages: Vec::new(),
            classes: vec![[RARE; 64]],
            choices: Vec::new(),
            changes: Vec::new(),
            casing,
            settled: [None; SHAPES],
            hangul: alphabet.short()? != 0,
            marks: Marks::default(),
        };
        for settled in &mut letters.settled {
            let capitals = alphabet.short()?.checked_sub(1);
            *settled = capitals.map(|capitals| capitals as u8 & UPPER as u8);
        }
        let count = alphabet.short()? as usize;
        for class in FIRST..FIRST.checked_add(count)? {
            letters.add(
                char::from_u32(alphabet.short()?)?,
                u8::try_from(class).ok()?,
            )?;
        }
        letters.marks = Marks::new(text(&mut alphabet)?.chars());
        for _ in 0..changes.short()?.min(u32::from(u16::MAX)) {
            let keep = changes.short()? != 0;
            let (before, after) = (text(&mut changes)?, text(&mut changes)?);
            let ends = [before, after].map(|text| {
                let classes = text
                    .chars()
                    .rev()
                    .take(4)
                    .map(|letter| letters.class(letter));
                classes.fold(0, |ends, class| ends << 8 | u32::from(class))
            });
            let counts = [before, after].map(|text| text.chars().take(4).count() as u8);
            letters.changes.push(Change {
                keep,
                ends,
                counts,
                apart: [before, after].into_iter().all(never_joins),
                before: before.into(),
                after: after.into(),
            });
        }
        for _ in 0..FIRST.checked_add(count)? {
            let mut choice = Choice {
                scores: [[i16::MIN / 2; COMMON]; 2],
                changes: [KEPT; OPTIONS],
            };
            for option in 0..choices.short()? as usize {
                let change = u16::try_from(choices.short()?).ok()?;
                // The sign is the lowest bit.
                let score = choices.short()?;
                let score = i32::try_from(score >> 1).ok()? ^ -((score & 1) as i32);
                letters.changes.get(usize::from(change))?;
                *choice.changes.get_mut(option)? = change;
                let scores = choice.scores.as_flattened_mut();
                *scores.get_mut(option)? = i16::try_from(score.clamp(-8192, 8191)).ok()?;
            }
            // So nothing else has as much where the letter itself is far ahead.
            choice.scores[0][0] -= FAR as i16;
            letters.choices.push(choice);
        }
        (!letters.changes.is_empty()).then_some(letters)
    }

    fn add(&mut self, letter: char, class: u8) -> Option<()> {
        let page = letter as usize / 64;
        if page >= self.pages.len() {
            self.pages.resize(page + 1, 0);
        }
        if self.pages[page] == 0 {
            self.pages[page] = u8::try_from(self.classes.len()).ok()?;
            self.classes.push([RARE; 64]);
        }
        self.classes[usize::from(self.pages[page])][letter as usize % 64] = class;
        Some(())
    }

    #[inline]
    pub fn class(&self, letter: char) -> u8 {
        let page = self.pages.get(letter as usize / 64).copied().unwrap_or(0);
        self.classes[usize::from(page)][letter as usize % 64]
    }

    /// The best ways to write the lemma of a form, which is the second text without its
    /// capitals and may open a sentence: only the first where `enough` says so of the lemma
    /// and its chance. None for a word too long.
    pub fn write(
        &self,
        votes: Votes<'_>,
        (form, lowered, opens): (&str, &str, bool),
        enough: impl Fn(&str, i32) -> bool,
    ) -> Written {
        let parts = self.hangul.then(|| [form, lowered].map(apart));
        let (form, lowered) = parts
            .as_ref()
            .map_or((form, lowered), |[form, lowered]| (form, lowered));
        let Some(speller) = Speller::new(self, form, lowered, opens) else {
            return Written::default();
        };
        let mut steps = Steps {
            letters: [0; LONGEST],
            list: [[(KEPT, 0); WAYS]; LONGEST],
            count: 0,
        };
        let ways = self.ways(votes, &speller.word, speller.shape, &mut steps);
        speller.write(votes, &ways, &steps, enough)
    }

    /// The lemma written with known changes, in all uses of capitals.
    #[cfg(feature = "train")]
    pub fn spellings(
        &self,
        (form, lowered, opens): (&str, &str, bool),
        all: &[u16],
    ) -> Option<[String; 4]> {
        let speller = Speller::new(self, form, lowered, opens)?;
        let changed = (0..).zip(all.iter().copied());
        let changed: Vec<_> = changed.filter(|&(_, change)| change != KEPT).collect();
        Some([SMALL, AS_FORM, TITLE, UPPER].map(|capitals| {
            let mut text = String::new();
            speller.spell(&changed, capitals, &mut text);
            text
        }))
    }

    /// What speaks for the options of every letter, whatever becomes of the others.
    #[inline]
    fn sums(&self, votes: Votes<'_>, word: &Classes, shape: usize) -> Sums {
        let mut sums = Sums {
            common: [[0; COMMON]; ENDING + LONGEST + BEGINNING],
            own: [[0; COMMON]; ENDING + LONGEST + BEGINNING],
        };
        for (at, &class) in (ENDING..).zip(word.known()) {
            [sums.common[at], sums.own[at]] = self.choices[usize::from(class)].scores;
        }
        let mut walks = [Walk::default(); LONGEST + 4];
        let walks = &mut walks[..word.letters + 4];
        for (start, walk) in walks.iter_mut().enumerate() {
            *walk = votes.start(match start.checked_sub(word.letters) {
                Some(1) => word.ending(),
                Some(2) => word.shaped(shape),
                Some(3) => word.beginning(),
                _ => word.run(start),
            });
        }
        votes.walk(walks);
        for walk in &*walks {
            prefetch(votes.rows.as_flattened(), walk.found().0 * COMMON);
        }
        for (start, walk) in walks.iter().enumerate() {
            let (first, own) = walk.found();
            match start.checked_sub(word.letters) {
                Some(1 | 2) => {
                    let last = &mut sums.common[word.letters..];
                    votes.add::<ENDING, { ENDING * COMMON }>(first, last);
                }
                Some(3) => {
                    let first_ones = &mut sums.common[ENDING..];
                    votes.add::<BEGINNING, { BEGINNING * COMMON }>(first, first_ones);
                }
                _ => {
                    let at = ENDING - 1 + start;
                    votes.add::<RUN, { RUN * COMMON }>(first, &mut sums.common[at..]);
                    // The first rows say nothing.
                    let first = if own { first + RUN } else { 0 };
                    votes.add::<RUN, { RUN * COMMON }>(first, &mut sums.own[at..]);
                }
            }
        }
        sums
    }

    /// The best ways through the letters.
    #[inline]
    fn ways(&self, votes: Votes<'_>, word: &Classes, shape: usize, steps: &mut Steps) -> Ways {
        let sums = self.sums(votes, word, shape);
        let mut pasts = Pasts::default();
        let mut ways = Ways::default();
        ways.add(Way::default());
        // Whether one of the last two letters changed on any way.
        let mut touched = false;
        for (at, &class) in word.known().iter().enumerate() {
            let mut scores = [sums.common[ENDING + at], sums.own[ENDING + at]];
            if highest(&scores) == scores[0][0] {
                if !touched {
                    continue;
                }
                let edge = i32::from(scores[0][0]) + FAR - STAYS;
                if above(&scores, edge as i16) == 1 {
                    touched = false;
                    for way in &mut ways.list {
                        way.past = [KEPT, way.past[0]];
                        way.written = self.changes[0].write(way.written, class);
                        touched |= way.past[1] != KEPT;
                    }
                    continue;
                }
            }
            scores[0][0] = scores[0][0].wrapping_add(FAR as i16);
            (pasts.count, pasts.asked) = (0, 0);
            let mut numbers = [0; WAYS];
            let count = ways.count;
            for (number, way) in numbers.iter_mut().zip(&mut ways.list[..count]) {
                if way.past == [KEPT; 2] {
                    way.written = word.before(at + 1);
                }
                *number = pasts.number(votes, word, at + 1, way);
            }
            pasts.weigh(votes, &scores);
            let options = &self.choices[usize::from(class)].changes;
            let mut next = Ways::default();
            for ((parent, way), number) in (0..).zip(ways.known()).zip(numbers) {
                let past = &pasts.list[number];
                for &(option, chance) in past.options.known() {
                    let chance = way.chance + i32::from(chance);
                    if next.count > 0 && chance <= next.list[0].chance - FAR {
                        continue;
                    }
                    let taken = options[usize::from(option) % OPTIONS];
                    next.add(Way {
                        chance,
                        past: [taken, way.past[0]],
                        written: self.changes[usize::from(taken)].write(way.written, class),
                        parent,
                    });
                }
            }
            touched = next.known().iter().any(|way| way.past != [KEPT; 2]);
            steps.letters[steps.count] = at as u8;
            steps.list[steps.count] = next.list.map(|way| (way.past[0], way.parent as u16));
            steps.count += 1;
            ways = next;
        }
        for way in &mut ways.list {
            if way.past == [KEPT; 2] {
                way.written = word.before(word.letters + 1);
            }
        }
        ways
    }
}

/// The chances of the uses of capitals in the lemma of a word that each of the ways writes.
#[inline]
pub fn capitals(votes: Votes<'_>, word: &Classes, shape: usize, ways: &Ways) -> [Weighed; WAYS] {
    let mut walks = [Walk::default(); 3 + 2 * WAYS];
    let walks = &mut walks[..3 + 2 * ways.count];
    let for_all = word.capitals(shape).into_iter();
    let for_one = |way: &Way| capitals_of(shape, way.past[0], way.written);
    let paths = for_all.chain(ways.known().iter().flat_map(for_one));
    for (walk, path) in walks.iter_mut().zip(paths) {
        *walk = votes.start(path);
    }
    votes.walk(walks);
    let (for_all, for_one) = walks.split_at(3);
    let mut scores = [[i16::MIN / 2; COMMON]; 2];
    scores[0][..=UPPER].fill(0);
    votes.say(for_all, &mut scores);
    let mut weighed = [Weighed::default(); WAYS];
    for (weighed, walks) in weighed.iter_mut().zip(for_one.chunks(2)) {
        let mut scores = scores;
        votes.say(walks, &mut scores);
        weighed.weigh(&scores);
    }
    weighed
}

impl Steps {
    /// The changes on the way that ends at `at`, from the first letter on.
    pub fn changed<'a>(&self, mut at: usize, room: &'a mut Changed) -> &'a [(u16, u16)] {
        let mut first = LONGEST;
        for step in (0..self.count).rev() {
            let (change, parent) = self.list[step][at % WAYS];
            if change != KEPT {
                first -= 1;
                room[first] = (self.letters[step].into(), change);
            }
            at = parent.into();
        }
        &room[first..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logarithms_are_right_to_a_unit() {
        let unit = f64::from(UNIT);
        for behind in 0..=FAR {
            let sum = 1.0 + (-f64::from(behind) / unit).exp();
            let exact = sum.ln() * unit;
            assert!((f64::from(either(-behind, 0)) - exact).abs() <= 1.0);
        }
        for equals in 1..=OPTIONS as u32 {
            let exact = f64::from(equals).ln() * unit;
            assert!((f64::from(logarithm(equals * POWERS[0])) - exact).abs() <= 1.0);
        }
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    /// Two walks along any paths in a tree of up to three places and two rows.
    #[kani::proof]
    #[kani::unwind(17)]
    fn walks_in_a_tree_of_any_bytes_end_and_read_inside_it() {
        let (places, rows): ([[u8; PLACE]; 3], [[u8; COMMON]; 2]) = (kani::any(), kani::any());
        let votes = Votes {
            places: &places[..kani::any_where(|&count: &usize| count <= 3)],
            rows: &rows,
        };
        let mut walks = [votes.start(kani::any()), votes.start(kani::any())];
        votes.walk(&mut walks);
        let mut scores = kani::any();
        votes.say(&walks, &mut scores);
        kani::cover!(walks[0].found() == (0, true) && scores[1][0] != 0);
    }
}
