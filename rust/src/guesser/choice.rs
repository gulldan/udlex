//! Chooses among the lemmas that [`Letters`] writes by what the word lists know.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "places are sums of a few small numbers"
)]

#[cfg(feature = "train")]
use super::letters::UNIT;
use super::letters::{COMMON, EDGE, Lemma, Letters, Marks, PLACE, Votes, WRITTEN, Written};
use super::spelling::parts;
use super::{TEXT, Word, capitals, known};
use crate::lexicon::Bytes;
use crate::normalization::Casing;
use crate::sections::{Packed, Row, Run, Sections, hash};

/// Numbers of the sections in the file.
pub mod section {
    /// Of each lemma and each part of one: in how many corpus words it is, up to seven,
    /// whether a dictionary lists it, and in how many corpus words it is a part.
    pub const LEMMAS: usize = 0;
    pub const ALPHABET: usize = 1;
    pub const CHANGES: usize = 2;
    pub const CHOICES: usize = 3;
    pub const SIGNS: usize = 4;
    pub const PLACES: usize = 5;
    pub const ROWS: usize = 6;
    pub const COUNT: usize = 7;
}

/// What speaks for a lemma. A sign of several kinds is followed by the next.
pub mod sign {
    /// The logarithm of the chance that its letters give it.
    pub const CHANCE: usize = 0;
    /// It is not among the written ones, or it is the likeliest of them.
    pub const UNWRITTEN: usize = CHANCE + 1;
    pub const FIRST: usize = UNWRITTEN + 1;
    /// How often the corpus has it, in four classes, whether a dictionary lists it, and
    /// whether one answers for the word.
    pub const KNOWN: usize = FIRST + 1;
    /// The dictionaries answer with something else, with it but for the marks in it, or with
    /// it, whether for the word as spelled, and whether the corpus has it.
    pub const ANSWER: usize = KNOWN + 16;
    /// Whether it is the word in lowercase or as spelled, and whether a dictionary
    /// answers for the word.
    pub const SAME: usize = ANSWER + 12;
    /// Capitals of the lemma and of the word, by whether it opens a sentence.
    pub const CAPITALS: usize = SAME + 6;
    /// Its last letters, one to three of them; those of the word where the dictionaries answer
    /// with it, and where it is the word. All share these weights.
    pub const ENDINGS: usize = CAPITALS + 32;
    /// In a corpus that marks the parts of a lemma, how often its lemmas have them, in four
    /// classes: the only one, the first and the last, the rarest of the others, then whether
    /// a dictionary lists the last.
    pub const ONLY_PART: usize = ENDINGS + (1 << super::ENDING_BITS);
    pub const OUTER_PARTS: usize = ONLY_PART + 4;
    pub const INNER_PARTS: usize = OUTER_PARTS + 16;
    pub const LAST_PART: usize = INNER_PARTS + 4;
    #[cfg(feature = "train")]
    pub const COUNT: usize = LAST_PART + 2;
}

const ENDING_BITS: u32 = 12;
/// A sign counts so much, a chance as much as it is.
pub const ONE: i32 = 8;
/// A weight is in this many parts.
#[cfg(feature = "train")]
pub const PARTS: i32 = 1024;

/// What speaks for one lemma, and how much each is.
#[cfg(feature = "train")]
type Signs = Vec<(usize, i32)>;

/// Whose last letters have a weight.
const LEMMA: u32 = 0;
const ANSWERED: u32 = 1;
const UNCHANGED: u32 = 2;

/// Where the last one, two and three letters have their weights.
fn endings(whose: u32, ending: u32) -> [usize; 3] {
    [24, 16, 8].map(|others| {
        let mixed = (whose << 24 | ending >> others).wrapping_mul(0x9E37_79B1);
        sign::ENDINGS + (mixed >> (u32::BITS - ENDING_BITS)) as usize
    })
}

/// The class of a number of words.
const fn frequency(words: u32) -> usize {
    match words {
        0 => 0,
        1 => 1,
        2..=4 => 2,
        _ => 3,
    }
}

/// The parts of a lemma.
pub fn split(lemma: &str, marks: Marks) -> impl DoubleEndedIterator<Item = &str> {
    lemma.split(move |letter| marks.has(letter))
}

/// A lemma to choose from.
struct Choice<'a> {
    lemma: &'a str,
    /// The logarithm of its chance where it was written, and whether it is the likeliest.
    chance: Option<i32>,
    first: bool,
    /// The classes of its last letters, the last one highest.
    ending: u32,
    hash: u64,
    /// Where the table of lemmas has it, then what it says.
    run: Option<Run>,
    known: (u32, bool),
    /// The signs that its parts give.
    parts: [Option<usize>; 3],
}

/// Writes lemmas letter by letter and chooses among them, read from its file.
pub struct Writer {
    pub(super) sections: Sections,
    lemmas: Packed,
    letters: Letters,
    weights: Vec<i16>,
}

impl Writer {
    pub fn open(bytes: Bytes, casing: Casing) -> Option<Self> {
        let sections = Sections::open(bytes, section::COUNT)?;
        let row = |number| Row::at(sections.get(number), 0);
        let letters = Letters::open(
            row(section::ALPHABET)?,
            row(section::CHANGES)?,
            row(section::CHOICES)?,
            casing,
        )?;
        let (weights, _) = sections.get(section::SIGNS).as_chunks::<2>();
        let weights = weights.iter().map(|&weight| i16::from_le_bytes(weight));
        Some(Self {
            lemmas: sections.packed(section::LEMMAS)?,
            weights: weights.collect(),
            letters,
            sections,
        })
    }

    /// The classes of the last letters of a lemma, the last one highest.
    fn ending(&self, lemma: &str) -> u32 {
        let mut classes = [EDGE; 4];
        let mut free = classes.iter_mut();
        let mut add = |letter| {
            if let Some(class) = free.next() {
                *class = self.letters.class(letter);
            }
        };
        for letter in lemma.chars().rev().take(3) {
            match parts(letter).filter(|_| self.letters.hangul) {
                Some(parts) => parts.into_iter().rev().flatten().for_each(&mut add),
                None => add(letter),
            }
        }
        u32::from_be_bytes(classes)
    }

    /// What speaks for a lemma by its parts. `held` is the lemma of a word of the corpus that
    /// is taken for unknown.
    fn parts(&self, marks: Marks, lemma: &str, held: Option<&str>) -> [Option<usize>; 3] {
        let known = |part: &str| {
            let value = self.lemmas.find(self.sections.file(), hash(TEXT, part));
            let own = held.map_or(0, |held| {
                split(held, marks).map(|own| u32::from(own == part)).sum()
            });
            let words = (value.unwrap_or(0) >> 4 & 7).saturating_sub(own);
            (frequency(words), known(value).1)
        };
        let mut parts = split(lemma, marks).map(known);
        let first = parts.next().map_or(0, |(first, _)| first);
        let Some((last, listed)) = parts.next_back() else {
            return [Some(sign::ONLY_PART + first), None, None];
        };
        [
            Some(sign::OUTER_PARTS + first * 4 + last),
            parts.map(|(part, _)| sign::INNER_PARTS + part).min(),
            Some(sign::LAST_PART + usize::from(listed)),
        ]
    }

    /// The lemmas to choose from: the likeliest written ones, the answer of the
    /// dictionaries and the word itself.
    fn choices<'a>(
        &self,
        written: &'a Written,
        word: &'a Word<'_>,
        held: Option<&str>,
    ) -> Vec<Choice<'a>> {
        let file = self.sections.file();
        let mut choices: Vec<Choice<'a>> = Vec::with_capacity(WRITTEN + 2);
        let mut add = |lemma: &'a str, written: Option<&Lemma>| {
            if choices.iter().any(|known| known.lemma == lemma) {
                return;
            }
            let hash = hash(TEXT, lemma);
            self.lemmas.expect(file, hash);
            choices.push(Choice {
                lemma,
                chance: written.map(|written| written.chance),
                first: written.is_some() && choices.is_empty(),
                ending: written.map_or_else(|| self.ending(lemma), |written| written.ending),
                hash,
                run: None,
                known: (0, false),
                parts: [None; 3],
            });
        };
        for lemma in &written.lemmas {
            if let Some(text) = written.text.get(lemma.start..lemma.end) {
                add(text, Some(lemma));
            }
        }
        if let Some((answer, _)) = word.dictionary {
            add(answer, None);
        }
        add(&word.form, None);
        // Every lemma is asked for before the first answer is waited for.
        for choice in &mut choices {
            choice.run = self.lemmas.run(file, choice.hash);
        }
        for choice in &mut choices {
            choice.known = known(self.lemmas.find_in(file, choice.run, choice.hash));
        }
        let marks = self.letters.marks;
        if marks != Marks::default() {
            for choice in &mut choices {
                choice.parts = self.parts(marks, choice.lemma, held);
            }
        }
        choices
    }

    fn write(&self, word: &Word<'_>, enough: impl Fn(&str, i32) -> bool) -> Written {
        let votes = Votes {
            places: self.sections.get(section::PLACES).as_chunks::<PLACE>().0,
            rows: self.sections.get(section::ROWS).as_chunks::<COMMON>().0,
        };
        self.letters
            .write(votes, (&word.form, &word.lowered, word.opens), enough)
    }

    /// Calls `add` with every sign that speaks for a lemma, and with how much it is. `ending`
    /// holds the last letters of the word, and `held` is the lemma of a word of the corpus
    /// that is taken for unknown.
    fn weigh_signs(
        word: &Word<'_>,
        ending: u32,
        choice: &Choice<'_>,
        held: Option<&str>,
        mut add: impl FnMut(usize, i32),
    ) {
        let lemma = choice.lemma;
        match choice.chance {
            Some(chance) => add(sign::CHANCE, chance),
            None => add(sign::UNWRITTEN, ONE),
        }
        if choice.first {
            add(sign::FIRST, ONE);
        }
        let (count, listed) = choice.known;
        let count = count.saturating_sub(u32::from(held == Some(lemma)));
        let answered = usize::from(word.dictionary.is_some());
        let known = (frequency(count) * 2 + usize::from(listed)) * 2 + answered;
        add(sign::KNOWN + known, ONE);
        if let Some((answer, spelled)) = word.dictionary {
            let letters = |text| str::chars(text).filter(|letter| letter.is_alphanumeric());
            let agrees = if answer == lemma {
                2
            } else {
                usize::from(letters(answer).eq(letters(lemma)))
            };
            let answer = (agrees * 2 + usize::from(spelled)) * 2 + usize::from(count > 0);
            add(sign::ANSWER + answer, ONE);
            if agrees > 0 {
                for ending in endings(ANSWERED, ending) {
                    add(ending, ONE);
                }
            }
        }
        let same = if *lemma == *word.form {
            2
        } else {
            usize::from(*lemma == *word.lowered)
        };
        add(sign::SAME + same * 2 + answered, ONE);
        if same > 0 {
            for ending in endings(UNCHANGED, ending) {
                add(ending, ONE);
            }
        }
        let shape = usize::from(word.opens) * 4 + (word.shape >> 1);
        add(sign::CAPITALS + shape * 4 + capitals(lemma), ONE);
        let endings = endings(LEMMA, choice.ending);
        for sign in endings
            .into_iter()
            .chain(choice.parts.into_iter().flatten())
        {
            add(sign, ONE);
        }
    }

    /// The best lemma for a word, the earlier one of equals.
    pub fn best(&self, word: &Word<'_>) -> Option<String> {
        // Behind a lemma that is all but certain the others are not even written.
        let written = self.write(word, |lemma, chance| {
            chance >= 0 && word.dictionary.is_none_or(|(answer, _)| answer == lemma)
        });
        if written.enough {
            return Some(written.text);
        }
        let ending = self.ending(&word.lowered);
        let mut best: Option<(i32, &str)> = None;
        for choice in &self.choices(&written, word, None) {
            let mut score = 0_i32;
            Self::weigh_signs(word, ending, choice, None, |sign, value| {
                let weight = self.weights.get(sign).copied().unwrap_or_default();
                score = score.wrapping_add(i32::from(weight).wrapping_mul(value));
            });
            if best.is_none_or(|best| score > best.0) {
                best = Some((score, choice.lemma));
            }
        }
        best.map(|best| best.1.to_owned())
    }

    /// The signs of all lemmas to choose from for a word of the corpus that is taken for
    /// unknown, and which one is right.
    #[cfg(feature = "train")]
    pub fn signs(&self, word: &Word<'_>, lemma: &str) -> Option<(Vec<Signs>, usize)> {
        let written = self.write(word, |_, _| false);
        let choices = self.choices(&written, word, Some(lemma));
        let right = choices.iter().position(|choice| choice.lemma == lemma)?;
        let ending = self.ending(&word.lowered);
        let signs = choices.iter().map(|choice| {
            let mut signs = Vec::new();
            Self::weigh_signs(word, ending, choice, Some(lemma), |sign, value| {
                signs.push((sign, value));
            });
            signs
        });
        Some((signs.collect(), right))
    }
}

/// What is stored for a weight of one.
#[cfg(feature = "train")]
pub const fn scale(sign: usize) -> f32 {
    let parts = match sign {
        sign::CHANCE => PARTS * ONE / UNIT,
        _ => PARTS,
    };
    parts as f32
}
