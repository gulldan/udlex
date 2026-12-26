//! Learns a [`Guesser`]: how lemmas are written, and what speaks for one against another.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use super::Pair;
use super::letters::{self, Sample};
use crate::guesser::choice::{self, Writer, sign, split};
use crate::guesser::letters::Marks;
use crate::guesser::{Guesser, TEXT, Word};
use crate::lexicon::Bytes;
use crate::normalization::{Casing, into_nfc, nfc};
use crate::sections::{hash, hash_table, join, mix, pack};

/// What fewer pairs teach does more harm than good: in 42 languages, words that 40 pairs
/// did not have got the right lemma less often than by the rules, after 80 more often.
pub(super) const MIN_PAIRS: usize = 50;
/// Passes over the questions, and how far one step goes at first.
const PASSES: usize = 4;
const RATE: f32 = 0.06;
/// Pulls weights that nothing supports back to zero.
const DECAY: f32 = 1e-5;
/// A sign stands between the parts of a lemma where one word in so many shows it, and so
/// many words at least.
const MARKED: usize = 200;
const MIN_MARKED: usize = 10;

/// How many words show what the signs of a lemma count.
const MAX_HELD: usize = 5_000;
/// Tells which words those are: one part of so many, and the next ones where it has too few.
const HELD_OUT: u64 = 400;
const HELD_PARTS: u64 = 6;
/// What the signs before those of the last letters count, before a corpus says better.
/// Learned once on the corpora of all languages.
const USUAL_SIGNS: [f32; sign::ENDINGS] = [
    0.84, -3.24, -0.05, -1.70, -1.66, 0.03, 0.16, 0.33, -0.07, 0.67, 0.10, 0.86, 0.87, 0.89, 0.45,
    1.31, 0.99, 1.45, 0.98, -0.83, -0.06, -1.36, 0.03, 0.44, 0.45, 1.59, 1.49, -0.50, 0.89, -0.15,
    0.87, -0.29, -0.26, 0.01, 0.14, 0.46, 0.32, 0.00, 0.45, 0.09, 0.00, -0.50, 0.28, -0.37, -1.11,
    -0.44, 0.45, -0.01, -1.35, -1.69, -0.06, 0.19, 0.36, -0.06, 0.43, -0.40, -0.22, -0.34, 0.11,
    -0.61, -1.17, -0.46, 0.10, 0.22, -0.50, -0.03, -1.07, -0.21, -0.07,
];

/// What the dictionaries say, as far as the corpus and its lemmas need it.
#[derive(Default)]
pub struct Dictionary {
    answers: HashMap<String, String>,
    lemmas: HashSet<u64>,
}

impl Dictionary {
    /// Takes the answers for the corpus words before the tables drop them.
    pub fn new<'a>(
        external: &IndexMap<String, String>,
        words: impl Iterator<Item = &'a str>,
        casing: Casing,
    ) -> Self {
        let mut answers = HashMap::new();
        for word in words {
            let word = nfc(word);
            for word in [&*word, &*casing.lowercase(&word)] {
                if let Some(lemma) = external.get(word)
                    && !answers.contains_key(word)
                {
                    answers.insert(word.to_owned(), lemma.clone());
                }
            }
        }
        let lemmas = external.values().map(|lemma| hash(TEXT, lemma));
        Self {
            answers,
            lemmas: lemmas.collect(),
        }
    }

    fn answer(&self, form: &str, lowered: &str) -> Option<(&str, bool)> {
        let as_spelled = self.answers.get(form).map(|lemma| (&**lemma, true));
        as_spelled.or_else(|| self.answers.get(lowered).map(|lemma| (&**lemma, false)))
    }
}

/// How often the corpus has a pair, and whether always at the beginning of a sentence.
struct Seen {
    count: u32,
    opens: bool,
}

/// The pairs of the corpus, each once.
fn count(training: &[Pair]) -> IndexMap<(String, String), Seen> {
    let mut pairs = IndexMap::new();
    for pair in training {
        let key = (nfc(&pair.form).into_owned(), nfc(&pair.lemma).into_owned());
        let seen = pairs.entry(key).or_insert(Seen {
            count: 0,
            opens: true,
        });
        bump(&mut seen.count);
        seen.opens &= pair.sentence_initial;
    }
    pairs
}

/// What the corpus writes between the parts of a lemma: signs inside the lemmas of words
/// that are without them.
fn marks(samples: &[Sample<'_>]) -> String {
    let enough = (samples.len() / MARKED).max(MIN_MARKED);
    let marks = ('!'..='~').filter(char::is_ascii_punctuation);
    let stands = marks.filter(|&mark| {
        let shows = |sample: &&Sample<'_>| {
            sample.lemma.trim_matches(mark).contains(mark) && !sample.form.contains(mark)
        };
        samples.iter().filter(shows).take(enough).count() == enough
    });
    stands.collect()
}

/// Learns the guesser of a corpus; `None` when the corpus teaches nothing.
pub fn learn(training: &[Pair], dictionary: &Dictionary, casing: Casing) -> Option<Guesser> {
    let pairs = count(training);
    if pairs.len() < MIN_PAIRS {
        return None;
    }
    let samples = pairs.iter().map(|((form, lemma), seen)| Sample {
        form,
        lowered: into_nfc(casing.lowercase(form).into_owned()),
        lemma,
        opens: seen.opens,
        importance: importance(seen.count),
    });
    let samples: Vec<_> = samples.collect();
    let marks = marks(&samples);
    let lemmas = pack(&lemma_slots(&samples, dictionary, &marks));
    let learned = |samples: Vec<&Sample<'_>>, signs: &[f32]| {
        let letters = letters::learn(samples, &marks, casing)?;
        Some(Bytes::Owned(file(&lemmas, letters, signs)))
    };
    // What speaks for a lemma is learned from words that another model does not know.
    let (mut questions, mut missing) = (Vec::new(), MAX_HELD);
    for part in 0..HELD_PARTS {
        if missing == 0 {
            break;
        }
        let held = |sample: &&Sample<'_>| hash(HELD_OUT, &sample.lowered) % HELD_PARTS == part;
        let (mut held, others): (Vec<_>, _) = samples.iter().partition(held);
        shuffle(&mut held, &mut 11);
        held.sort_by(|left, right| right.importance.total_cmp(&left.importance));
        held.truncate(missing);
        missing = missing.saturating_sub(held.len());
        let writer = learned(others, &USUAL_SIGNS).and_then(|file| Writer::open(file, casing));
        if let Some(writer) = writer {
            questions.extend(asked(&writer, held, dictionary));
        }
    }
    let signs = sign_weights(questions);
    Guesser::open(learned(samples.iter().collect(), &signs)?, casing)
}

/// The signs that speak for a lemma, and how much each is.
type Features = Vec<(usize, f32)>;
/// The lemmas to choose from for a word, the right one, and how much the word matters.
type Question = (Vec<Features>, usize, f32);

/// What the signs of a lemma count, learned from questions. They are few, so it is the mean
/// of the weights over the time of learning.
fn sign_weights(mut questions: Vec<Question>) -> Vec<f32> {
    let mut ranker = Ranker {
        learned: vec![0.1; sign::COUNT],
        weights: USUAL_SIGNS.to_vec(),
    };
    ranker.weights.resize(sign::COUNT, 0.0);
    let mut sums = vec![0.0_f32; sign::COUNT];
    let mut taken = 0.0_f32;
    let mut state = 7;
    for _ in 0..PASSES {
        shuffle(&mut questions, &mut state);
        for some in questions.chunks(questions.len().div_ceil(64).max(1)) {
            for (candidates, right, importance) in some {
                ranker.step(candidates, *right, *importance);
            }
            for (sum, weight) in sums.iter_mut().zip(&ranker.weights) {
                *sum += weight;
            }
            taken += 1.0;
        }
    }
    if taken > 0.0 {
        sums.into_iter().map(|sum| sum / taken).collect()
    } else {
        ranker.weights
    }
}

/// What speaks for the lemmas that `writer` would choose from for words it does not know,
/// and which one is right.
fn asked(writer: &Writer, held: Vec<&Sample<'_>>, dictionary: &Dictionary) -> Vec<Question> {
    let questions = held.into_iter().filter_map(|sample| {
        let answer = dictionary.answer(sample.form, &sample.lowered);
        let word = Word::new(sample.form, &sample.lowered, sample.opens, answer);
        let (signs, right) = writer.signs(&word, sample.lemma)?;
        let candidates = signs.into_iter().map(|signs| {
            let features = signs.into_iter().map(|(sign, value)| {
                let part = choice::scale(sign) / (choice::PARTS * choice::ONE) as f32;
                (sign, value as f32 * part)
            });
            features.collect()
        });
        Some((candidates.collect(), right, sample.importance))
    });
    questions.collect()
}

/// The file of a guesser, as [`Writer`] reads it.
fn file(lemmas: &[u8], letters: [Vec<u8>; 5], signs: &[f32]) -> Vec<u8> {
    let [alphabet, changes, mut choices, places, rows] = letters;
    let signs = signs.iter().enumerate().flat_map(|(sign, weight)| {
        let parts = (weight * choice::scale(sign)).round();
        #[expect(clippy::cast_possible_truncation, reason = "a weight too large is cut")]
        (parts as i16).to_le_bytes()
    });
    let signs: Vec<u8> = signs.collect();
    let file = |choices: &[u8], places: &[u8], rows: &[u8]| {
        join(&[lemmas, &alphabet, &changes, choices, &signs, places, rows])
    };
    // The places begin with a line of the processor's cache, and so do the rows.
    let before = file(&choices, &[], &[]).len();
    let missing = before.next_multiple_of(64).saturating_sub(before);
    choices.resize(choices.len().saturating_add(missing), 0);
    file(&choices, &places, &rows)
}

/// Unknown words are like the rare ones of the corpus.
const fn importance(count: u32) -> f32 {
    match count {
        1 => 1.0,
        2 | 3 => 0.6,
        _ => 0.25,
    }
}

const fn bump(count: &mut u32) {
    *count = count.saturating_add(1);
}

/// In how many corpus words a lemma occurs, whether a dictionary has it, and in how many
/// words it is one of the parts that `marks` divide.
fn lemma_slots(samples: &[Sample<'_>], dictionary: &Dictionary, marks: &str) -> Vec<u8> {
    let marks = Marks::new(marks.chars());
    let (mut words, mut parts) = (HashMap::new(), HashMap::new());
    for sample in samples {
        bump(words.entry(sample.lemma).or_default());
        if marks != Marks::default() {
            for part in split(sample.lemma, marks) {
                bump(parts.entry(part).or_default());
            }
        }
    }
    let mut lemmas: HashMap<u64, u32> = dictionary.lemmas.iter().map(|&key| (key, 8)).collect();
    for (counts, shift) in [(words, 0), (parts, 4)] {
        for (text, count) in counts {
            *lemmas.entry(hash(TEXT, text)).or_default() |= count.min(7) << shift;
        }
    }
    hash_table(&mut lemmas.into_iter().collect::<Vec<_>>())
}

/// A log-linear ranker whose steps shrink where it has learned most.
struct Ranker {
    weights: Vec<f32>,
    learned: Vec<f32>,
}

impl Ranker {
    fn score(&self, features: &Features) -> f32 {
        let weights = features
            .iter()
            .filter_map(|&(sign, value)| Some(self.weights.get(sign)? * value));
        weights.sum()
    }

    /// Moves the weights towards the candidate at `correct`.
    fn step(&mut self, candidates: &[Features], correct: usize, importance: f32) {
        let scores: Vec<f32> = candidates.iter().map(|x| self.score(x)).collect();
        let highest = scores.iter().copied().fold(f32::MIN, f32::max);
        let total: f32 = scores.iter().map(|score| (score - highest).exp()).sum();
        for (index, (features, score)) in candidates.iter().zip(scores).enumerate() {
            let wanted = if index == correct { 1.0 } else { 0.0 };
            let error = ((score - highest).exp() / total - wanted) * importance;
            if error.abs() < 1e-4 {
                continue;
            }
            for &(sign, value) in features {
                if let (Some(weight), Some(learned)) =
                    (self.weights.get_mut(sign), self.learned.get_mut(sign))
                {
                    let slope = error.mul_add(value, DECAY * *weight);
                    *learned = slope.mul_add(slope, *learned);
                    *weight -= RATE * slope / learned.sqrt();
                }
            }
        }
    }
}

/// A fixed order that looks random, so that a build repeats byte for byte.
pub(super) fn shuffle<T>(items: &mut [T], state: &mut u64) {
    for last in (1..items.len()).rev() {
        *state = mix(*state, last as u64);
        let other = state.checked_rem((last as u64).saturating_add(1));
        let other = other.and_then(|other| usize::try_from(other).ok());
        items.swap(last, other.unwrap_or(last));
    }
}

/// Replaces the answers of the dictionaries by what the guesser makes of them,
/// so that a reader finds the better lemma without guessing.
pub fn reconsider(guesser: &Guesser, external: &mut IndexMap<String, String>, casing: Casing) {
    for (form, lemma) in external {
        if !form.chars().any(char::is_alphabetic) {
            continue;
        }
        let lowered = casing.lowercase(form);
        let word = Word::new(form, &lowered, false, Some((lemma, true)));
        if let Some(better) = guesser.best(&word)
            && better != *lemma
        {
            *lemma = better;
        }
    }
}
