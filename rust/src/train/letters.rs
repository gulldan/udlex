//! Learns how the lemmas of a language are written letter by letter.
//!
//! Every pair of the corpus is laid beside its lemma, which says what becomes of
//! each letter. A softmax learns to foresee that from the runs of letters around it,
//! from the ends of the word and the capitals of the form, and from what became of the
//! letters before; what it has learned is then summed along the paths of a tree, cut to
//! a byte a vote and laid out as [`Letters`] reads it.

#![allow(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::suboptimal_flops,
    reason = "every place comes from the tables that are built here"
)]

use std::cmp::Reverse;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use super::guesser::shuffle;
use crate::guesser::letters::{
    AS_FORM, BEGINNING, COMMON, Classes, ENDING, FIRST, KEPT, LONGEST, Letters, OPTIONS, RARE, RUN,
    SHAPES, SMALL, STEPS, TITLE, UNIT, UPPER, VOTE, capitals_of, cut, root,
};
use crate::guesser::spelling::{apart, shape};
use crate::normalization::{Casing, nfc};
use crate::sections::{Row, mix, offset, put_short};

/// Passes over the pairs, and how far one step goes at first.
const PASSES: usize = 5;
const RATE: f32 = 0.1;
/// Letters that fewer words have are all alike.
const MIN_LETTER_WORDS: u32 = 10;
/// More pairs add time, not accuracy.
const MAX_SAMPLES: usize = 100_000;
/// Forms that look alike are not asked about where so many of their lemmas have the same
/// capitals.
const SETTLED: f32 = 0.995;
/// A place of the tree has votes of its own where one of them is so far from what the
/// places before it say. A corpus of few pairs cannot do without the small ones.
const LEAST: f32 = 3.0;
const LEAST_OF_FEW: f32 = 0.5;
const FEW: usize = 2_000;
/// Changes that the roots of the tree leave room for.
const MAX_CHANGES: usize = (0xFFF - root::CHANGED as usize) / 3 - 1;

/// The runs that a letter is judged by: how many letters before it, and how many from
/// it on.
const WINDOWS: [(usize, usize); 12] = [
    (0, 1),
    (0, 2),
    (0, 3),
    (0, 4),
    (0, 5),
    (0, 6),
    (1, 1),
    (2, 1),
    (3, 1),
    (1, 2),
    (1, 3),
    (2, 3),
];

/// A pair of the corpus.
pub struct Sample<'a> {
    pub form: &'a str,
    pub lowered: String,
    pub lemma: &'a str,
    pub opens: bool,
    pub importance: f32,
}

/// What becomes of one letter.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
struct Change {
    before: String,
    keep: bool,
    after: String,
}

/// Appends text after its length.
fn put_text(section: &mut Vec<u8>, text: &str) {
    put_short(section, text.len());
    section.extend_from_slice(text.as_bytes());
}

/// The cheapest way to make the lemma of the word: a letter that stays costs nothing,
/// one replaced a little less than one lost and one gained.
fn changes(word: &[char], lemma: &[char]) -> Vec<Change> {
    const SWAP: u32 = 8;
    const ONE: u32 = 5;
    let width = lemma.len() + 1;
    let mut costs = vec![0_u32; (word.len() + 1) * width];
    for at in (0..=word.len()).rev() {
        for to in (0..=lemma.len()).rev() {
            let here = at * width + to;
            let lose = (at < word.len()).then(|| costs[here + width] + ONE);
            let gain = (to < lemma.len()).then(|| costs[here + 1] + ONE);
            let both = (at < word.len() && to < lemma.len()).then(|| {
                let swap = if word[at] == lemma[to] { 0 } else { SWAP };
                costs[here + width + 1] + swap
            });
            costs[here] = [lose, gain, both].into_iter().flatten().min().unwrap_or(0);
        }
    }
    let mut found = vec![Change::default(); word.len()];
    let (mut at, mut to) = (0, 0);
    while at < word.len() || to < lemma.len() {
        let here = at * width + to;
        let both = at < word.len() && to < lemma.len();
        if both && word[at] == lemma[to] && costs[here] == costs[here + width + 1] {
            found[at].keep = true;
            (at, to) = (at + 1, to + 1);
        } else if both && costs[here] == costs[here + width + 1] + SWAP {
            found[at].after.push(lemma[to]);
            (at, to) = (at + 1, to + 1);
        } else if to < lemma.len() && costs[here] == costs[here + 1] + ONE {
            match at.checked_sub(1) {
                None => found[0].before.push(lemma[to]),
                Some(last) => found[last].after.push(lemma[to]),
            }
            to += 1;
        } else {
            at += 1;
        }
    }
    found
}

/// A hasher for keys that are numbers already.
#[derive(Default)]
struct Mixed(u64);

impl Hasher for Mixed {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(byte.into());
        }
    }

    fn write_u64(&mut self, number: u64) {
        self.0 = mix(self.0, number);
    }
}

/// The mark of a question that all letters share: only of the changes that every letter
/// has.
const SHARED: u32 = 1 << 31;
/// The question that is asked about every letter.
const ANY: u64 = 0;
/// Stands behind the questions about each letter.
const END: u32 = u32::MAX;

/// A question, for how many options, and how often it is asked.
struct Question {
    number: u32,
    options: usize,
    asked: u32,
}

/// What was learned about every question: a weight for each option of the letter that it
/// is about, then how much each has moved.
#[derive(Default)]
struct Table {
    questions: HashMap<u64, Question, BuildHasherDefault<Mixed>>,
    /// Where the weights of a question begin.
    rows: Vec<u32>,
    cells: Vec<f32>,
}

impl Table {
    /// The number of a question about a letter with so many options.
    fn ask(&mut self, key: u64, options: usize) -> u32 {
        let number = offset(self.questions.len());
        let new = Question {
            number,
            options,
            asked: 0,
        };
        let question = self.questions.entry(key).or_insert(new);
        question.asked += 1;
        question.number
    }

    /// The number of a question that all letters share.
    fn share(&mut self, key: u64) -> u32 {
        self.ask(key, COMMON) | SHARED
    }

    /// Makes room for the weights, but not for those of a question asked once: it says
    /// nothing about another word.
    fn settle<'a>(&mut self, asked: impl Iterator<Item = &'a mut Vec<u32>>) {
        self.rows.resize(self.questions.len(), END);
        self.questions.retain(|_, question| question.asked > 1);
        let mut cells = 0;
        for question in self.questions.values() {
            self.rows[question.number as usize] = offset(cells);
            cells += 2 * question.options;
        }
        self.cells.resize(cells, 0.0);
        for asked in asked {
            asked.retain_mut(|question| {
                if *question == END {
                    return true;
                }
                let row = self.rows[(*question & !SHARED) as usize];
                *question = row | *question & SHARED;
                row != END
            });
        }
    }

    /// Takes a question out with its weights.
    fn take(&mut self, key: u64) -> Option<Vec<f32>> {
        let question = self.questions.remove(&key)?;
        let row = self.rows[question.number as usize] as usize;
        Some(self.cells[row..][..question.options].to_vec())
    }

    /// The weights of all questions.
    fn said(&self) -> impl Iterator<Item = (u64, &[f32])> {
        self.questions.iter().map(|(&key, question)| {
            let row = self.rows[question.number as usize] as usize;
            (key, &self.cells[row..][..question.options])
        })
    }

    /// Moves the weights of the questions towards the right option.
    fn learn(&mut self, rows: &[u32], options: usize, right: usize, importance: f32) {
        let mut slopes = [0.0_f32; OPTIONS];
        let slopes = &mut slopes[..options];
        let wide = |row: u32| {
            let shared = row & SHARED != 0;
            (
                (row & !SHARED) as usize,
                if shared { COMMON } else { options },
            )
        };
        for &row in rows {
            let (row, options) = wide(row);
            let weights = &self.cells[row..][..options];
            for (slope, weight) in slopes.iter_mut().zip(weights) {
                *slope += weight;
            }
        }
        let best = slopes.iter().copied().fold(f32::MIN, f32::max);
        let mut sum = 0.0;
        for slope in slopes.iter_mut() {
            *slope = (*slope - best).exp();
            sum += *slope;
        }
        let mut done = true;
        for (option, slope) in slopes.iter_mut().enumerate() {
            let wanted = if option == right { 1.0 } else { 0.0 };
            *slope = importance * (*slope / sum - wanted);
            if slope.abs() < 1e-3 {
                *slope = 0.0;
            } else {
                done = false;
            }
        }
        if done {
            return;
        }
        for &row in rows {
            let (row, options) = wide(row);
            let cells = &mut self.cells[row..][..2 * options];
            let (weights, moved) = cells.split_at_mut(options);
            for ((weight, moved), slope) in weights.iter_mut().zip(moved).zip(&*slopes) {
                *moved += slope * slope;
                *weight -= RATE * slope / (*moved + 0.1).sqrt();
            }
        }
    }
}

/// One pair, ready to learn from.
struct Lesson {
    word: Classes,
    /// Which option of each letter is right; `OPTIONS` for one that is not among them.
    right: Vec<u8>,
    /// The questions about every letter, [`END`] behind those of each.
    rows: Vec<u32>,
    capitals: Option<Capitals>,
    importance: f32,
}

/// The right use of capitals, and what the questions about it are made from.
struct Capitals {
    shape: usize,
    right: usize,
    past: u16,
    ending: u32,
    rows: Vec<u32>,
}

/// The question of a path about the letter `behind` letters behind the first one that it
/// is about.
const fn about(path: u64, behind: usize) -> u64 {
    path | (behind as u64) << 60
}

/// The beginnings of a path that have so many steps, each once.
fn beginnings(path: u64, steps: impl IntoIterator<Item = usize>) -> impl Iterator<Item = u64> {
    let known = move |&steps: &usize| steps == 0 || cut(path, steps) != cut(path, steps - 1);
    steps
        .into_iter()
        .filter(known)
        .map(move |steps| cut(path, steps))
}

/// A pair of the corpus letter by letter.
struct Laid<'a> {
    sample: &'a Sample<'a>,
    word: Vec<char>,
    changes: Vec<Change>,
}

/// Lays the pairs beside their lemmas, those that teach most when there are too many.
fn lay<'a>(
    mut samples: Vec<&'a Sample<'a>>,
    hangul: bool,
    casing: Casing,
    state: &mut u64,
) -> Vec<Laid<'a>> {
    let letters = |text: &str| -> Vec<char> {
        if hangul {
            apart(text).chars().collect()
        } else {
            text.chars().collect()
        }
    };
    shuffle(&mut samples, state);
    samples.sort_by(|left, right| right.importance.total_cmp(&left.importance));
    samples.truncate(MAX_SAMPLES);
    let laid = samples.into_iter().filter_map(|sample| {
        let word = letters(&sample.lowered);
        let lemma = letters(&casing.lowercase(sample.lemma));
        let fits = (1..=LONGEST).contains(&word.len())
            && !lemma.is_empty()
            && word.iter().any(|letter| letter.is_alphabetic());
        fits.then(|| Laid {
            sample,
            changes: changes(&word, &lemma),
            word,
        })
    });
    laid.collect()
}

/// The letters of a language and what becomes of them.
struct Inventory {
    hangul: bool,
    /// Those with a class of their own, from [`FIRST`] on.
    alphabet: Vec<char>,
    classes: HashMap<char, u8>,
    changes: Vec<Change>,
    numbers: HashMap<Change, u16>,
    /// The changes of each class: the common ones, then its own, the most frequent first.
    options: Vec<Vec<u16>>,
}

impl Inventory {
    fn new(pairs: &[Laid<'_>], hangul: bool) -> Self {
        let mut words: HashMap<char, u32> = HashMap::new();
        for &letter in pairs.iter().flat_map(|pair| &pair.word) {
            *words.entry(letter).or_default() += 1;
        }
        words.retain(|_, words| *words >= MIN_LETTER_WORDS);
        let mut alphabet: Vec<char> = words.keys().copied().collect();
        alphabet.sort_unstable_by_key(|letter| (Reverse(words[letter]), *letter));
        alphabet.truncate(usize::from(u8::MAX) + 1 - FIRST);
        let classes = alphabet.iter().copied().zip(FIRST as u8..=u8::MAX);
        let mut inventory = Self {
            hangul,
            classes: classes.collect(),
            alphabet,
            changes: vec![
                Change {
                    keep: true,
                    ..Change::default()
                },
                Change::default(),
            ],
            numbers: HashMap::new(),
            options: Vec::new(),
        };
        inventory.add_changes(pairs);
        inventory
    }

    fn add_changes(&mut self, pairs: &[Laid<'_>]) {
        let mut taken: HashMap<(u8, &Change), u32> = HashMap::new();
        for pair in pairs {
            for (&letter, change) in pair.word.iter().zip(&pair.changes) {
                *taken.entry((self.class(letter), change)).or_default() += 1;
            }
        }
        let mut common: HashMap<&Change, u32> = HashMap::new();
        for ((_, change), words) in &taken {
            *common.entry(change).or_default() += words;
        }
        let mut common: Vec<_> = common.into_iter().collect();
        common.sort_unstable_by_key(|&(change, words)| (Reverse(words), change));
        for (change, _) in common {
            if self.changes.len() < COMMON && !self.changes.contains(change) {
                self.changes.push(change.clone());
            }
        }
        self.changes.resize(COMMON, Change::default());
        self.numbers = self.changes.iter().cloned().zip(KEPT..).collect();
        let common: Vec<u16> = (KEPT..).take(COMMON).collect();
        self.options = vec![common; FIRST + self.alphabet.len()];

        let mut taken: Vec<_> = taken.into_iter().collect();
        taken.sort_unstable_by_key(|&(change, words)| (Reverse(words), change));
        for ((class, change), _) in taken {
            let options = &mut self.options[usize::from(class)];
            if options.len() == OPTIONS || self.changes.len() == MAX_CHANGES {
                continue;
            }
            let number = *self.numbers.entry(change.clone()).or_insert_with(|| {
                self.changes.push(change.clone());
                self.changes.len() as u16 - 1
            });
            if !options.contains(&number) {
                options.push(number);
            }
        }
    }

    fn class(&self, letter: char) -> u8 {
        self.classes.get(&letter).copied().unwrap_or(RARE)
    }

    /// The section of the alphabet, with the capitals that are always the same and the marks
    /// between the parts of a lemma.
    fn header(&self, settled: [usize; SHAPES], marks: &str) -> Vec<u8> {
        let mut header = Vec::new();
        put_short(&mut header, usize::from(self.hangul));
        for settled in settled {
            put_short(&mut header, settled);
        }
        put_short(&mut header, self.alphabet.len());
        for &letter in &self.alphabet {
            put_short(&mut header, letter as usize);
        }
        put_text(&mut header, marks);
        header
    }

    /// The section of the changes.
    fn texts(&self) -> Vec<u8> {
        let mut texts = Vec::new();
        put_short(&mut texts, self.changes.len());
        for change in &self.changes {
            put_short(&mut texts, usize::from(change.keep));
            put_text(&mut texts, &change.before);
            put_text(&mut texts, &change.after);
        }
        texts
    }

    /// The section of the choices: what is said of all letters and of one alone stands with
    /// its options.
    fn choices(&self, table: &mut Table) -> Vec<u8> {
        let mut choices = Vec::new();
        let any = table.take(ANY).unwrap_or_default();
        for (class, options) in (0_u64..).zip(&self.options) {
            put_short(&mut choices, options.len());
            let alone = table.take(class << 40).unwrap_or_default();
            for (option, &change) in options.iter().enumerate() {
                let said = |weights: &[f32]| weights.get(option).copied().unwrap_or(0.0);
                let weight = said(&any) + said(&alone);
                put_short(&mut choices, usize::from(change));
                let units = (weight * UNIT as f32).round() as i32;
                put_short(&mut choices, (units << 1 ^ units >> 31) as usize);
            }
        }
        choices
    }

    /// What writes lemmas with known changes.
    fn speller(&self, casing: Casing) -> Option<Letters> {
        let none = vec![0; self.options.len()];
        Letters::open(
            Row::at(&self.header([0; SHAPES], ""), 0)?,
            Row::at(&self.texts(), 0)?,
            Row::at(&none, 0)?,
            casing,
        )
    }

    /// The letters of a word that is laid beside its lemma, and what becomes of them.
    fn lesson(&self, pair: &Laid<'_>, speller: &Letters, table: &mut Table) -> Option<Lesson> {
        let mut lesson = Lesson {
            word: Classes::new(),
            right: Vec::with_capacity(pair.word.len()),
            rows: Vec::with_capacity(pair.word.len() * 24),
            capitals: None,
            importance: pair.sample.importance,
        };
        for &letter in &pair.word {
            lesson.word.push(self.class(letter));
        }
        let form = if self.hangul {
            apart(pair.sample.form)
        } else {
            pair.sample.form.to_owned()
        };
        let (_, shape) = shape(&form, pair.sample.opens);
        let (mut past, mut written) = ([KEPT; 2], 0);
        for (at, change) in (1..).zip(&pair.changes) {
            let number = self.numbers.get(change).copied();
            let options = &self.options[usize::from(lesson.word.known()[at - 1])];
            let right = options.iter().position(|&option| Some(option) == number);
            lesson.right.push(right.unwrap_or(OPTIONS) as u8);
            if past == [KEPT; 2] {
                written = lesson.word.before(at);
            }
            lesson.ask(table, at, shape, options.len());
            lesson.ask_after(table, at, past, written, options.len());
            lesson.rows.push(END);
            // A change that is no option is like no other.
            past = [number.unwrap_or(self.changes.len() as u16), past[0]];
            let letter = change.keep.then_some(pair.word[at - 1]);
            let letters = change.before.chars().chain(letter);
            for letter in letters.chain(change.after.chars()) {
                written = written >> 8 | u32::from(self.class(letter)) << 24;
            }
        }
        if past == [KEPT; 2] {
            written = lesson.word.before(pair.word.len() + 1);
        }
        let numbers = pair.changes.iter();
        let numbers = numbers.map(|change| self.numbers.get(change).copied());
        if let Some(numbers) = numbers.collect::<Option<Vec<u16>>>() {
            let lowered: String = pair.word.iter().collect();
            let texts = speller.spellings((&form, &lowered, pair.sample.opens), &numbers)?;
            let lemma = nfc(pair.sample.lemma);
            let uses = [SMALL, AS_FORM, TITLE, UPPER];
            let right = uses.into_iter().find(|&use_| texts[use_] == *lemma);
            lesson.capitals = right.map(|right| Capitals {
                shape,
                right,
                past: past[0],
                ending: written,
                rows: Vec::new(),
            });
        }
        Some(lesson)
    }
}

impl Lesson {
    /// Asks what does not depend on the other changes about the letter at `at`.
    fn ask(&mut self, table: &mut Table, at: usize, shape: usize, options: usize) {
        let word = &self.word;
        self.rows.push(table.share(ANY));
        for before in 1..=at.min(RUN - 1) {
            let run = cut(word.run(at - before), before);
            self.rows.push(table.share(about(run, before)));
        }
        for (before, length) in windows(at, word.letters) {
            let run = about(cut(word.run(at - before), length), before);
            self.rows.push(table.ask(run, options));
        }
        if let Some(behind) = (ENDING - 1 + at).checked_sub(word.letters) {
            let same = beginnings(word.ending(), [0, 2, 3]);
            for path in same.chain(beginnings(word.shaped(shape), [0, 2])) {
                self.rows.push(table.share(about(path, behind)));
            }
        }
        if at <= BEGINNING {
            for path in beginnings(word.beginning(), 0..=3) {
                self.rows.push(table.share(about(path, at - 1)));
            }
        }
    }

    /// Asks what the changes before it say about the letter at `at`.
    fn ask_after(
        &mut self,
        table: &mut Table,
        at: usize,
        past: [u16; 2],
        written: u32,
        options: usize,
    ) {
        if past == [KEPT; 2] {
            return;
        }
        let [out, before, behind, with] = self.word.after(at, past, written);
        for path in beginnings(out, [2, 3]) {
            self.rows.push(table.share(path));
        }
        self.rows.push(table.share(cut(before, 1)));
        self.rows.push(table.ask(cut(before, 2), options));
        if past[0] == KEPT {
            return;
        }
        self.rows.push(table.share(cut(behind, 0)));
        let rest = STEPS.min(self.word.letters + 2 - at);
        for steps in (1..=rest).filter(|&steps| steps < 3 || steps == rest) {
            self.rows.push(table.ask(cut(behind, steps), options));
        }
        self.rows.push(table.ask(cut(with, 2), options));
    }

    /// Asks about the capitals, unless those of all such forms are settled.
    fn ask_capitals(&mut self, table: &mut Table, settled: [usize; SHAPES]) {
        self.capitals = self
            .capitals
            .take()
            .filter(|known| settled[known.shape] == 0);
        if let Some(known) = &mut self.capitals {
            let [ending, first, length] = self.word.capitals(known.shape);
            let [past, last] = capitals_of(known.shape, known.past, known.ending);
            let paths = beginnings(ending, 0..5)
                .chain([cut(first, 3), length, past])
                .chain(beginnings(last, 1..5));
            for path in paths {
                known.rows.push(table.ask(path, UPPER + 1));
            }
        }
    }
}

/// The sections of [`Letters`]: the alphabet, the changes, the choices, the places of the
/// tree and the rows of votes.
pub fn learn(samples: Vec<&Sample<'_>>, marks: &str, casing: Casing) -> Option<[Vec<u8>; 5]> {
    let syllables = |sample: &&&Sample<'_>| apart(&sample.lowered).len() != sample.lowered.len();
    let hangul = samples.iter().filter(syllables).count() > samples.len() / 2;
    let mut state = 5;
    let pairs = lay(samples, hangul, casing, &mut state);
    let enough = if pairs.len() < FEW {
        LEAST_OF_FEW
    } else {
        LEAST
    };
    let inventory = Inventory::new(&pairs, hangul);
    let speller = inventory.speller(casing)?;

    let (mut table, mut cases) = (Table::default(), Table::default());
    let mut lessons = Vec::with_capacity(pairs.len());
    let mut seen = [[0.0_f32; UPPER + 1]; SHAPES];
    for pair in &pairs {
        let lesson = inventory.lesson(pair, &speller, &mut table)?;
        if let Some(Capitals { shape, right, .. }) = lesson.capitals {
            seen[shape][right] += lesson.importance;
        }
        lessons.push(lesson);
    }
    drop(pairs);
    let settled = seen.map(|uses| {
        let all: f32 = uses.iter().sum();
        let same = |&use_: &f32| use_ > 0.0 && use_ >= SETTLED * all;
        uses.iter()
            .position(same)
            .map_or(0, |capitals| capitals + 1)
    });
    for lesson in &mut lessons {
        lesson.ask_capitals(&mut cases, settled);
    }
    table.settle(lessons.iter_mut().map(|lesson| &mut lesson.rows));
    let capitals = lessons
        .iter_mut()
        .filter_map(|lesson| lesson.capitals.as_mut());
    cases.settle(capitals.map(|known| &mut known.rows));

    for _ in 0..PASSES {
        shuffle(&mut lessons, &mut state);
        for lesson in &lessons {
            let letters = lesson.word.known().iter().zip(&lesson.right);
            let rows = lesson.rows.split(|&row| row == END);
            for ((&class, &right), rows) in letters.zip(rows) {
                if usize::from(right) < OPTIONS {
                    let options = inventory.options[usize::from(class)].len();
                    table.learn(rows, options, right.into(), lesson.importance);
                }
            }
            if let Some(Capitals { right, rows, .. }) = &lesson.capitals {
                cases.learn(rows, UPPER + 1, *right, lesson.importance);
            }
        }
    }
    drop(lessons);

    let choices = inventory.choices(&mut table);
    let roots = root::CHANGED + 3 * inventory.changes.len() as u64;
    let said = table.said().chain(cases.said());
    let said = said.filter(|(key, _)| key >> 48 & 0xFFF < roots).collect();
    let [places, rows] = tree(said, roots as usize, enough)?;
    Some([
        inventory.header(settled, marks),
        inventory.texts(),
        choices,
        places,
        rows,
    ])
}

/// The runs that take in the letter at `at`, each once: a run ends with one edge. Where
/// each begins before the letter, and its length.
fn windows(at: usize, letters: usize) -> impl Iterator<Item = (usize, usize)> {
    WINDOWS
        .into_iter()
        .enumerate()
        .filter_map(move |(number, (before, after))| {
            let cut = |(before, after): (usize, usize)| {
                let after = after.min(letters + 2 - at);
                (before.min(at), before.min(at) + after)
            };
            let run = cut((before, after));
            let known = WINDOWS
                .into_iter()
                .take(number)
                .any(|other| cut(other) == run);
            (!known).then_some(run)
        })
}

/// How many letters the votes of a root are about, and whether they also speak of the
/// changes that a letter has for itself.
const fn spoken_of(root: u64) -> (usize, bool) {
    match root {
        root::RUN => (RUN, true),
        root::ENDING => (ENDING, false),
        root::BEGINNING => (BEGINNING, false),
        root::CAPITALS..root::CHANGED
            if (root - root::CAPITALS) % (root::SHAPED + 1) == root::SHAPED =>
        {
            (ENDING, false)
        }
        root::WRITTEN..root::CHANGED => (1, false),
        root::CHANGED.. => (1, true),
    }
}

/// A place of the tree, before it is laid out.
struct Place {
    /// The last step of its path, or the root.
    step: u16,
    before: Option<usize>,
    votes: u32,
    /// Whether it or a place behind it has votes of its own.
    wanted: bool,
}

/// Lays out what was learned as [`Votes`](crate::guesser::letters::Votes) reads it: the
/// places, and the rows of votes. `None` when there are too many.
fn tree(mut said: Vec<(u64, &[f32])>, roots: usize, enough: f32) -> Option<[Vec<u8>; 2]> {
    // First by path, then by the letter that is spoken of.
    said.sort_unstable_by_key(|&(key, _)| key.rotate_left(4));
    // The first rows say nothing.
    let mut rows = vec![[0_u8; COMMON]; ENDING.next_multiple_of(COMMON)];
    let mut known: HashMap<Vec<[u8; COMMON]>, usize> = HashMap::new();
    let mut places: Vec<Place> = Vec::new();
    // The places on the way to the last one, with the sums of what was learned.
    let mut way: Vec<(usize, Vec<f32>)> = Vec::new();
    let mut last = 0;
    for said in said.chunk_by(|one, other| one.0 << 4 == other.0 << 4) {
        let path = said[0].0 << 4 >> 4;
        let root = path >> 48;
        let steps = (0..=STEPS)
            .find(|&steps| cut(path, steps) == path)
            .unwrap_or(STEPS);
        let same = (0..=STEPS)
            .rev()
            .find(|&steps| cut(path, steps) == cut(last, steps));
        way.truncate(same.map_or(0, |same| same + 1));
        last = path;
        let (letters, own) = spoken_of(root);
        for depth in way.len()..=steps {
            let before = way.last();
            let nothing = || vec![0.0; letters * (1 + usize::from(own)) * COMMON];
            let mut sums = before.map_or_else(nothing, |(_, sums)| sums.clone());
            if depth == steps {
                for &(key, weights) in said {
                    let letter = (key >> 60) as usize;
                    let (common, rest) = weights.split_at(weights.len().min(COMMON));
                    for (weights, row) in [(common, letter), (rest, letters + letter)] {
                        let sums = sums.iter_mut().skip(row * COMMON);
                        for (sum, weight) in sums.zip(weights) {
                            *sum += weight * (UNIT / VOTE) as f32;
                        }
                    }
                }
            }
            let before = before.map(|&(place, _)| place);
            let mut votes = before.map_or(0, |before| places[before].votes);
            let first = votes as usize / 2;
            let in_effect = &rows[first..][..letters * (1 + votes as usize % 2)];
            let in_effect = in_effect
                .as_flattened()
                .iter()
                .copied()
                .chain(std::iter::repeat(0));
            let far = |(sum, vote): (&f32, u8)| (sum - f32::from(vote as i8)).abs() >= enough;
            let changes = sums.iter().zip(in_effect).any(far);
            if changes {
                let byte = |sum: f32| sum.round().clamp(-127.0, 127.0) as i8 as u8;
                let (sums, _) = sums.as_chunks::<COMMON>();
                let mut new: Vec<_> = sums.iter().map(|sums| sums.map(byte)).collect();
                if new[letters..].as_flattened().iter().all(|&vote| vote == 0) {
                    new.truncate(letters);
                }
                let more = u32::from(new.len() > letters);
                let first = *known.entry(new).or_insert_with_key(|new| {
                    rows.extend_from_slice(new);
                    rows.len() - new.len()
                });
                votes = 2 * offset(first) + more;
            }
            let step = if depth == 0 {
                root
            } else {
                path >> (48 - 8 * depth) & 0xFF
            };
            places.push(Place {
                step: step as u16,
                before,
                votes,
                wanted: changes,
            });
            way.push((places.len() - 1, sums));
        }
        // The way to a place with votes stays.
        let mut place = way
            .last()
            .filter(|&&(place, _)| places[place].wanted)
            .and_then(|&(place, _)| places[place].before);
        while let Some(at) = place {
            if places[at].wanted {
                break;
            }
            places[at].wanted = true;
            place = places[at].before;
        }
    }
    Some([lay_out(&places, roots)?, rows.into_flattened()])
}

/// Gives every wanted place a number, those behind one place all in reach of its base.
/// `None` for votes past the three bytes that a [`PLACE`](crate::guesser::letters::PLACE)
/// has for them.
fn lay_out(places: &[Place], roots: usize) -> Option<Vec<u8>> {
    const BLOCK: usize = 256;
    if places.iter().any(|place| place.votes >> 24 != 0) {
        return None;
    }
    let mut numbers = vec![0; places.len()];
    let mut behind: Vec<usize> = Vec::new();
    for (at, place) in places.iter().enumerate().filter(|(_, place)| place.wanted) {
        if place.before.is_some() {
            behind.push(at);
        } else {
            numbers[at] = usize::from(place.step);
        }
    }
    behind.sort_by_key(|&at| places[at].before);
    let mut groups: Vec<&[usize]> = behind
        .chunk_by(|&one, &other| places[one].before == places[other].before)
        .collect();
    groups.sort_by_key(|group| Reverse(group.len()));
    let mut taken = vec![true; roots.next_multiple_of(BLOCK)];
    let mut bases = vec![0; places.len()];
    let mut used = vec![false; taken.len()];
    let (mut start, mut size) = (taken.len(), 0);
    for group in groups {
        let label = |at: usize| usize::from(places[at].step);
        if group.len() != size {
            (size, start) = (group.len(), roots.next_multiple_of(BLOCK));
        }
        let base = loop {
            if start == taken.len() {
                taken.resize(start + BLOCK, false);
                used.resize(start + BLOCK, false);
            }
            let base = start ^ label(group[0]);
            if !used[base] && group.iter().all(|&at| !taken[base ^ label(at)]) {
                break base;
            }
            start += 1;
        };
        used[base] = true;
        for &at in group {
            numbers[at] = base ^ label(at);
            taken[numbers[at]] = true;
        }
        if let Some(before) = places[group[0]].before {
            bases[before] = base;
        }
    }
    let mut file = vec![0_u64; taken.len()];
    for (at, place) in places.iter().enumerate().filter(|(_, place)| place.wanted) {
        let label = if place.before.is_some() {
            place.step
        } else {
            0
        };
        file[numbers[at]] =
            bases[at] as u64 | u64::from(place.votes) << 32 | u64::from(label) << 56;
    }
    Some(file.into_iter().flat_map(u64::to_le_bytes).collect())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::guesser::{Dictionary, MIN_PAIRS, learn as learn_guesser};
    use super::super::{Pair, tests::pair};
    use super::*;
    use crate::guesser::choice::{Writer, sign};
    use crate::guesser::letters::{PLACE, Votes};
    use crate::guesser::{Guesser, Word};
    use crate::lexicon::Bytes;

    #[test]
    fn changes_make_the_lemma_of_a_word() {
        let pairs = [
            ("geht", "gehen"),
            ("gegangen", "gehen"),
            ("war", "sein"),
            ("a", "bca"),
            ("abc", "c"),
            ("x", "x"),
        ];
        for (word, lemma) in pairs {
            let [word, letters] = [word, lemma].map(|text| text.chars().collect::<Vec<_>>());
            let mut written = String::new();
            for (&letter, change) in word.iter().zip(changes(&word, &letters)) {
                written += &change.before;
                written.extend(change.keep.then_some(letter));
                written += &change.after;
            }
            assert_eq!(written, lemma);
        }
    }

    #[test]
    fn a_place_says_the_sum_of_what_the_places_before_it_say() {
        let mut state = 0;
        let mut weights = |count: usize| {
            let mut weight = || {
                state += 1;
                (mix(3, state) % 1000) as f32 / 250.0 - 2.0
            };
            (0..count).map(|_| weight()).collect::<Vec<f32>>()
        };
        let paths = [0x03_00, 0x03_04, 0x04_03, 0x04_FF, 0xFF_00].map(|run| run << 32);
        let ends = [root::ENDING << 48, root::ENDING << 48 | 5 << 40];
        let mut learned = Vec::new();
        for (path, options) in paths
            .map(|path| (path, OPTIONS))
            .into_iter()
            .chain(ends.map(|path| (path, COMMON)))
        {
            for behind in [0, 2] {
                learned.push((about(path, behind), weights(options)));
            }
        }
        let said = learned.iter().map(|(key, weights)| (*key, &**weights));
        let [places, rows] = tree(said.collect(), root::CHANGED as usize, LEAST).unwrap();
        let votes = Votes {
            places: places.as_chunks::<PLACE>().0,
            rows: rows.as_chunks::<COMMON>().0,
        };
        for path in paths.into_iter().chain(ends) {
            // Of the steps behind the last known one nothing is said.
            let mut walks = [votes.start(path | 0x77 << 8)];
            votes.walk(&mut walks);
            let (first, own) = walks[0].found();
            let (letters, _) = spoken_of(path >> 48);
            assert_eq!(own, path >> 48 == root::RUN);
            for letter in 0..letters {
                for option in 0..if own { OPTIONS } else { COMMON } {
                    let row = first + letter + option / COMMON * letters;
                    let vote = f32::from(rows[row * COMMON + option % COMMON] as i8);
                    let sum: f32 = learned
                        .iter()
                        .filter(|(key, _)| {
                            (0..=STEPS).any(|steps| about(cut(path, steps), letter) == *key)
                        })
                        .map(|(_, weights)| weights[option] * (UNIT / VOTE) as f32)
                        .sum();
                    assert!((vote - sum.clamp(-127.0, 127.0)).abs() < LEAST + 0.5);
                }
            }
        }
    }

    #[test]
    fn more_votes_than_a_place_can_name_are_not_laid_out() {
        let found = |votes| {
            let place = Place {
                step: 0,
                before: None,
                votes,
                wanted: true,
            };
            let places = lay_out(&[place], 1)?;
            let votes = Votes {
                places: places.as_chunks::<PLACE>().0,
                rows: &[],
            };
            Some(votes.start(0).found())
        };
        assert_eq!(found((1 << 24) - 1), Some(((1 << 23) - 1, true)));
        assert_eq!(found(1 << 24), None);
    }

    /// Words that are all formed alike, and a few that are not.
    fn corpus() -> Vec<Pair> {
        let stems = [
            "walk", "talk", "jump", "play", "rain", "cook", "look", "paint", "plant", "open",
            "clean", "work", "help", "start",
        ];
        let forms =
            |stem| ["", "s", "ed", "ing"].map(|ending| pair(&format!("{stem}{ending}"), stem));
        let mut pairs: Vec<Pair> = stems.into_iter().flat_map(forms).collect();
        pairs.extend([
            pair("went", "go"),
            pair("Berlin", "Berlin"),
            pair("Paris", "Paris"),
        ]);
        pairs
    }

    /// Verbs in syllables, where the ending may be a letter of the last one.
    fn syllables() -> Vec<Pair> {
        let closed = "먹잡웃믿입벗씻읽찾얻".chars();
        let open = "가자사타오보주두쏘꾸"
            .chars()
            .zip("간잔산탄온본준둔쏜꾼".chars());
        let closed = closed.map(|stem| (stem, format!("{stem}는다")));
        let forms = closed.chain(open.map(|(stem, joined)| (stem, format!("{joined}다"))));
        let with_others = |(stem, form)| {
            let others = ["다", "고", "지"].map(|ending| format!("{stem}{ending}"));
            let forms = others.into_iter().chain([form]);
            forms.map(move |form| pair(&form, &format!("{stem}다")))
        };
        forms.flat_map(with_others).collect()
    }

    fn learned(pairs: &[Pair]) -> Guesser {
        learn_guesser(pairs, &Dictionary::default(), Casing::Root).unwrap()
    }

    fn guess(guesser: &Guesser, form: &str) -> Option<String> {
        let lowered = Casing::Root.lowercase(form);
        guesser.best(&Word::new(form, &lowered, false, None))
    }

    #[test]
    fn an_unknown_word_is_written_as_the_known_ones() {
        let guesser = learned(&corpus());
        assert!(guesser.file() == learned(&corpus()).file());
        for (form, lemma) in [("mending", "mend"), ("Boston", "Boston"), ("tents", "tent")] {
            assert_eq!(guess(&guesser, form).unwrap(), lemma);
        }
    }

    #[test]
    fn a_word_has_its_longest_length_and_one_letter_more_is_too_much() {
        let long = |times, form: &str| format!("{}{form}", "la".repeat(times));
        let mut pairs = corpus();
        for (index, known) in corpus().iter().enumerate() {
            let [form, lemma] = [&known.form, &known.lemma].map(|text| long(index % 20, text));
            pairs.push(pair(&form, &lemma));
        }
        let guesser = learned(&pairs);
        let word = long(LONGEST / 2 - 3, "mended");
        assert_eq!(
            guess(&guesser, &word),
            word.strip_suffix("ed").map(str::to_owned)
        );
        let endless = format!("a{word}");
        assert_eq!(guess(&guesser, &endless), Some(endless));
    }

    #[test]
    fn an_unknown_word_in_syllables_loses_a_letter_of_one() {
        let guesser = learned(&syllables());
        for (form, lemma) in [("묻는다", "묻다"), ("싼다", "싸다")] {
            assert_eq!(guess(&guesser, form).unwrap(), lemma);
        }
    }

    #[test]
    fn a_handful_of_pairs_teaches_nothing() {
        let pairs = corpus();
        let guesser = |pairs| learn_guesser(pairs, &Dictionary::default(), Casing::Root);
        assert!(guesser(&pairs[..MIN_PAIRS - 1]).is_none());
        assert!(guesser(&pairs[..MIN_PAIRS]).is_some());
    }

    #[test]
    fn the_parts_of_a_lemma_are_known() {
        let mut pairs = corpus();
        for first in ["sun", "rain", "wind", "snow", "fire", "wood", "sand"] {
            for last in ["house", "field", "storm"] {
                let form = format!("{first}{last}");
                pairs.push(pair(&form, &format!("{first}_{last}")));
            }
        }
        let file = Bytes::Owned(learned(&pairs).file().to_vec());
        let writer = Writer::open(file, Casing::Root).unwrap();
        let word = Word::new("sunhouse", "sunhouse", false, None);
        let (signs, right) = writer.signs(&word, "sun_house").unwrap();
        let signs = signs[right].iter().map(|&(sign, _)| sign);
        let parts: Vec<usize> = signs.filter(|&sign| sign >= sign::ONLY_PART).collect();
        // Two other words have the first part, more than four the last one.
        assert_eq!(parts, [sign::OUTER_PARTS + 4 * 2 + 3, sign::LAST_PART]);
    }

    #[test]
    fn a_damaged_file_does_no_harm() {
        let ask = |file: Vec<u8>| {
            if let Some(guesser) = Guesser::open(Bytes::Owned(file), Casing::Root) {
                for form in ["mending", "Tents", "싼다", "각s"] {
                    guess(&guesser, form);
                }
            }
        };
        for guesser in [corpus(), syllables()].map(|pairs| learned(&pairs)) {
            let file = guesser.file();
            for (at, damage) in (0..file.len()).zip([1, 0x80, 0xFF, 0x10, 0x7F].into_iter().cycle())
            {
                let mut file = file.to_vec();
                file[at] ^= damage;
                ask(file);
            }
            for length in (0..file.len()).step_by(97) {
                ask(file[..length].to_vec());
            }
        }
    }
}
