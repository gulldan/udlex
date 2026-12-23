//! Learns a [`Guesser`]: which edits a language's words take, and what speaks
//! for one lemma against another.
//!
//! Every distinct pair of the corpus is once the unknown word. Its own votes
//! are left out then, so the weights learn from what the other words say.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use super::Pair;
use super::building::case_of;
use crate::guesser::{
    ENDINGS, Edit, Evidence, Guesser, Held, MAX_CUT, MAX_VOTES, OwnParts, accentless,
    for_each_level, inner_parts, part_weight, section, seed, weight,
};
use crate::lexicon::Bytes;
use crate::normalization::{Casing, into_nfc, nfc};
use crate::sections::{hash, hash_table, join, mix, offset, put_number, put_text};

/// Passes over the pairs, and how far one step goes at first.
const PASSES: usize = 4;
const RATE: f32 = 0.05;
/// Pulls weights that nothing supports back to zero.
const DECAY: f32 = 1e-5;
/// More pairs add time, not accuracy; the rare words stay, as unknown words
/// are like them.
const MAX_EXAMPLES: usize = 400_000;
/// An edit that one word takes is no pattern.
const MIN_EDIT_WORDS: u32 = 2;
/// How many lemmas one spelling without marks lists.
const MAX_ALIKE: usize = 4;

/// What the dictionaries say, as far as the corpus and its lemmas need it.
#[derive(Default)]
pub struct Dictionary {
    answers: HashMap<String, String>,
    lemmas: HashSet<u64>,
    /// Lemmas that change when their marks and capitals go.
    marked: Vec<String>,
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
        let mut lemmas = HashSet::new();
        let mut marked = Vec::new();
        for lemma in external.values() {
            if lemmas.insert(hash(seed::TEXT, lemma))
                && !lemma.is_ascii()
                && accentless(lemma, casing) != *lemma
            {
                marked.push(lemma.clone());
            }
        }
        Self {
            answers,
            lemmas,
            marked,
        }
    }

    fn answer(&self, form: &str, lowered: &str) -> Option<(&str, bool)> {
        let as_spelled = self.answers.get(form).map(|lemma| (&**lemma, true));
        as_spelled.or_else(|| self.answers.get(lowered).map(|lemma| (&**lemma, false)))
    }
}

/// A distinct pair of the corpus.
struct Example {
    form: String,
    lowered: String,
    lemma: String,
    /// The lemma as the edit gives it, before compounds are divided.
    target: String,
    edit: Option<u32>,
    opens: bool,
    count: u32,
}

/// Learns the guesser of a corpus; `None` when the corpus teaches nothing.
/// `boundary` is the mark the corpus writes between the parts of a compound.
pub fn learn(
    training: &[Pair],
    dictionary: &Dictionary,
    boundary: Option<char>,
    casing: Casing,
) -> Option<Guesser> {
    let mut pairs: IndexMap<(String, String), (u32, bool)> = IndexMap::new();
    for pair in training {
        let key = (nfc(&pair.form).into_owned(), nfc(&pair.lemma).into_owned());
        let entry = pairs.entry(key).or_insert((0, pair.sentence_initial));
        entry.0 = entry.0.saturating_add(1);
    }
    let folds = folds(pairs.keys(), casing);
    let mut edits: IndexMap<Edit<String>, u32> = IndexMap::new();
    let mut found = Vec::with_capacity(pairs.len());
    for (form, lemma) in pairs.keys() {
        let edit = between(&basis(form, folds, casing), lemma, boundary, casing);
        if let Some(edit) = &edit {
            bump(edits.entry(edit.clone()).or_default());
        }
        found.push(edit);
    }
    edits.retain(|_, words| *words >= MIN_EDIT_WORDS);
    edits.sort_by(|_, left, _, right| right.cmp(left));

    let mut lemma_words: IndexMap<&str, u32> = IndexMap::new();
    for (_, lemma) in pairs.keys() {
        bump(lemma_words.entry(lemma).or_default());
    }
    let mut examples: Vec<Example> = Vec::with_capacity(pairs.len());
    for (((form, lemma), &(count, opens)), edit) in pairs.iter().zip(found) {
        let applied = edit
            .as_ref()
            .filter(|_| boundary.is_some())
            .and_then(|edit| {
                let mut lemma = String::new();
                edit.write(&mut lemma, &basis(form, folds, casing), form, casing)?;
                Some(lemma)
            });
        examples.push(Example {
            form: form.clone(),
            lowered: casing.lowercase(form).into_owned(),
            lemma: lemma.clone(),
            target: applied.unwrap_or_else(|| lemma.clone()),
            edit: edit.and_then(|edit| edits.get_index_of(&edit)).map(offset),
            opens,
            count,
        });
    }

    let mut sections = vec![Vec::new(); section::COUNT];
    let mut place = |number: usize, bytes: Vec<u8>| {
        if let Some(section) = sections.get_mut(number) {
            *section = bytes;
        }
    };
    let mut header = Vec::new();
    put_number(&mut header, usize::from(folds));
    put_number(&mut header, boundary.map_or(0, |mark| mark as usize));
    put_number(&mut header, edits.len());
    place(section::HEADER, header);
    let (rows, text) = edit_rows(edits.keys());
    place(section::EDITS, rows);
    place(section::TEXT, text);
    let (slots, rows) = level_rows(&examples);
    place(section::LEVEL_SLOTS, slots);
    place(section::LEVELS, rows);
    place(section::LEMMA_SLOTS, lemma_slots(&lemma_words, dictionary));
    let (slots, rows) = restored_rows(&lemma_words, dictionary, casing);
    place(section::RESTORED_SLOTS, slots);
    place(section::RESTORED, rows);
    let (slots, rows) = twin_rows(&examples, casing);
    place(section::TWIN_SLOTS, slots);
    place(section::TWINS, rows);
    let divided = boundary.map_or_else(Vec::new, |mark| divided_lemmas(&examples, mark));
    let (slots, rows) = part_rows(&divided);
    place(section::PART_SLOTS, slots);
    place(section::PARTS, rows);
    place(
        section::PART_WEIGHTS,
        vec![0; part_weight::COUNT.saturating_mul(4)],
    );
    let weights = weight::EDITS
        .saturating_add(edits.len())
        .saturating_add(weight::HASHED);
    place(section::WEIGHTS, vec![0; weights.saturating_mul(4)]);

    let file = |sections: &[Vec<u8>]| join(&sections.iter().map(|s| &**s).collect::<Vec<_>>());
    let guesser = Guesser::open(Bytes::Owned(file(&sections)), casing)?;
    let parts = part_weights(&guesser, &divided);
    let learned = ranking_weights(&guesser, examples, dictionary, weights);
    for (number, weights) in [(section::WEIGHTS, learned), (section::PART_WEIGHTS, parts)] {
        if let Some(section) = sections.get_mut(number) {
            *section = weights.into_iter().flat_map(f32::to_le_bytes).collect();
        }
    }
    Guesser::open(Bytes::Owned(file(&sections)), casing)
}

const fn bump(count: &mut u32) {
    *count = count.saturating_add(1);
}

/// Whether the corpus writes marks in its words but not in their lemmas, as for
/// the points of Hebrew or the accents of an old edition.
fn folds<'a>(pairs: impl Iterator<Item = &'a (String, String)>, casing: Casing) -> bool {
    let (mut all, mut marked, mut bare) = (0_usize, 0_usize, 0_usize);
    for (form, lemma) in pairs {
        all = all.saturating_add(1);
        if accentless(form, casing) != casing.lowercase(form) {
            marked = marked.saturating_add(1);
            let lost = accentless(lemma, casing) == casing.lowercase(lemma);
            bare = bare.saturating_add(usize::from(lost));
        }
    }
    marked > 200 && bare > (marked / 10).saturating_mul(9) && marked > all / 10
}

fn basis(form: &str, folds: bool, casing: Casing) -> String {
    if folds {
        into_nfc(accentless(form, casing))
    } else {
        casing.lowercase(form).into_owned()
    }
}

/// The edit around the longest run of letters that the two share. A boundary
/// that the form lacks does not end the run.
fn between(
    basis: &str,
    lemma: &str,
    boundary: Option<char>,
    casing: Casing,
) -> Option<Edit<String>> {
    let form: Vec<char> = basis.chars().collect();
    let lowered: Vec<char> = casing.lowercase(lemma).chars().collect();
    let letters: Vec<(usize, char)> = lowered
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, letter)| Some(*letter) != boundary || form.contains(letter))
        .collect();
    // Length of the run, and how many letters come before its end in each.
    let (mut length, mut form_end, mut lemma_end) = (0_usize, 0_usize, 0_usize);
    let mut runs = vec![0_usize; letters.len()];
    for (at, letter) in form.iter().enumerate() {
        let mut before = 0_usize;
        for (run, (index, (_, other))) in runs.iter_mut().zip(letters.iter().enumerate()) {
            let next = if letter == other {
                before.saturating_add(1)
            } else {
                0
            };
            before = std::mem::replace(run, next);
            if next > length {
                (length, form_end, lemma_end) =
                    (next, at.saturating_add(1), index.saturating_add(1));
            }
        }
    }
    let front_cut = form_end.checked_sub(length)?;
    let back_cut = form.len().checked_sub(form_end)?;
    // `None` also when the two share no letter.
    let (first, _) = letters.get(lemma_end.checked_sub(length)?)?;
    let (last, _) = letters.get(lemma_end.checked_sub(1)?)?;
    (front_cut <= MAX_CUT && back_cut <= MAX_CUT).then(|| Edit {
        front_cut,
        back_cut,
        case: case_of(lemma, casing),
        front: lowered.iter().take(*first).collect(),
        back: lowered.iter().skip(last.saturating_add(1)).collect(),
    })
}

fn edit_rows<'a>(edits: impl Iterator<Item = &'a Edit<String>>) -> (Vec<u8>, Vec<u8>) {
    let (mut rows, mut text) = (Vec::new(), Vec::new());
    for edit in edits {
        for number in [
            edit.front_cut,
            edit.back_cut,
            usize::from(edit.case.byte()),
            text.len(),
            edit.front.len(),
            edit.back.len(),
        ] {
            put_number(&mut rows, number);
        }
        text.extend_from_slice(edit.front.as_bytes());
        text.extend_from_slice(edit.back.as_bytes());
    }
    (rows, text)
}

/// Writes one row per key and the table that finds it.
fn keyed_rows<T>(
    rows: impl IntoIterator<Item = (u64, T)>,
    mut write: impl FnMut(&mut Vec<u8>, T),
) -> (Vec<u8>, Vec<u8>) {
    let (mut slots, mut bytes) = (Vec::new(), Vec::new());
    for (key, row) in rows {
        slots.push((key, offset(bytes.len())));
        write(&mut bytes, row);
    }
    (hash_table(&mut slots), bytes)
}

/// How many words vote at every ending and beginning, and for which edits.
fn level_rows(examples: &[Example]) -> (Vec<u8>, Vec<u8>) {
    let mut levels: IndexMap<u64, (u32, Vec<(u32, u32)>)> = IndexMap::new();
    for example in examples {
        for_each_level(&example.lowered, |_, key| {
            let (total, votes) = levels.entry(key).or_default();
            bump(total);
            if let Some(edit) = example.edit {
                match votes.iter_mut().find(|vote| vote.0 == edit) {
                    Some((_, count)) => bump(count),
                    None => votes.push((edit, 1)),
                }
            }
        });
    }
    keyed_rows(levels, |bytes, (total, mut votes)| {
        votes.sort_unstable_by_key(|&(edit, count)| (std::cmp::Reverse(count), edit));
        votes.truncate(MAX_VOTES);
        put_number(bytes, total as usize);
        put_number(bytes, votes.len());
        for (edit, count) in votes {
            put_number(bytes, edit as usize);
            put_number(bytes, count as usize);
        }
    })
}

/// In how many corpus words a lemma occurs, and whether a dictionary has it.
fn lemma_slots(words: &IndexMap<&str, u32>, dictionary: &Dictionary) -> Vec<u8> {
    let mut lemmas: HashMap<u64, u32> = dictionary.lemmas.iter().map(|&key| (key, 8)).collect();
    for (lemma, &count) in words {
        let value = lemmas.entry(hash(seed::TEXT, lemma)).or_default();
        *value |= count.min(7);
    }
    hash_table(&mut lemmas.into_iter().collect::<Vec<_>>())
}

/// Known lemmas under their spelling without marks and capitals.
fn restored_rows(
    words: &IndexMap<&str, u32>,
    dictionary: &Dictionary,
    casing: Casing,
) -> (Vec<u8>, Vec<u8>) {
    let mut alike: IndexMap<String, Vec<(&str, u32)>> = IndexMap::new();
    for (&lemma, &count) in words {
        let bare = accentless(lemma, casing);
        if bare != lemma {
            alike.entry(bare).or_default().push((lemma, count));
        }
    }
    for lemma in &dictionary.marked {
        if !words.contains_key(&**lemma) {
            let bare = accentless(lemma, casing);
            alike.entry(bare).or_default().push((lemma, 0));
        }
    }
    let rows = alike
        .into_iter()
        .map(|(bare, lemmas)| (hash(seed::TEXT, &bare), lemmas));
    keyed_rows(rows, |bytes, mut lemmas| {
        lemmas.sort_unstable_by_key(|&(lemma, count)| (std::cmp::Reverse(count), lemma));
        lemmas.truncate(MAX_ALIKE);
        put_number(bytes, lemmas.len());
        for (lemma, _) in lemmas {
            put_text(bytes, lemma);
        }
    })
}

/// Lemmas of the corpus words under the words' spelling without marks.
fn twin_rows(examples: &[Example], casing: Casing) -> (Vec<u8>, Vec<u8>) {
    let mut twins: IndexMap<String, Vec<(&str, u32)>> = IndexMap::new();
    for example in examples {
        let lemmas = twins.entry(accentless(&example.form, casing)).or_default();
        match lemmas.iter_mut().find(|entry| entry.0 == example.lemma) {
            Some((_, count)) => bump(count),
            None => lemmas.push((&example.lemma, 1)),
        }
    }
    let rows = twins
        .into_iter()
        .map(|(bare, lemmas)| (hash(seed::TEXT, &bare), lemmas));
    keyed_rows(rows, |bytes, mut lemmas| {
        let total: u32 = lemmas.iter().map(|entry| entry.1).sum();
        lemmas.sort_unstable_by_key(|&(lemma, count)| (std::cmp::Reverse(count), lemma));
        lemmas.truncate(MAX_ALIKE);
        put_number(bytes, total as usize);
        put_number(bytes, lemmas.len());
        for (lemma, count) in lemmas {
            put_number(bytes, count as usize);
            put_text(bytes, lemma);
        }
    })
}

/// The parts of every lemma, as the splitter will have to find them: an edit
/// may already bring a boundary along, and what lies between is split alone.
fn divided_lemmas(examples: &[Example], mark: char) -> Vec<Vec<&str>> {
    let mut divided = Vec::new();
    for example in examples {
        if example.target.replace(mark, "") != example.lemma.replace(mark, "") {
            continue;
        }
        let mut parts = inner_parts(&example.lemma, mark).into_iter();
        for given in inner_parts(&example.target, mark) {
            let (mut length, mut inside) = (0_usize, Vec::new());
            while length < given.len()
                && let Some(part) = parts.next()
            {
                length = length.saturating_add(part.len());
                inside.push(part);
            }
            if length != given.len() {
                break;
            }
            divided.push(inside);
        }
    }
    divided
}

/// How often a text is a first part, a last part and a word of one part.
fn part_rows(divided: &[Vec<&str>]) -> (Vec<u8>, Vec<u8>) {
    let mut counts: IndexMap<&str, [u32; 3]> = IndexMap::new();
    for parts in divided {
        let Some((last, front)) = parts.split_last() else {
            continue;
        };
        for part in front {
            let [first, ..] = counts.entry(part).or_default();
            bump(first);
        }
        let [_, back, whole] = counts.entry(last).or_default();
        bump(if front.is_empty() { whole } else { back });
    }
    let rows = counts
        .into_iter()
        .map(|(part, counts)| (hash(seed::TEXT, part), counts));
    keyed_rows(rows, |bytes, counts| {
        for count in counts {
            put_number(bytes, count as usize);
        }
    })
}

/// The features of a candidate, for a trainer to weigh.
#[derive(Clone, Default)]
struct Features(Vec<(u32, f32)>);

impl Evidence for Features {
    fn add(&mut self, _guesser: &Guesser, weight: usize, value: f32) {
        self.0.push((offset(weight), value));
    }

    fn join(&mut self, other: &Self) {
        self.0.extend_from_slice(&other.0);
    }
}

/// A log-linear ranker whose steps shrink where it has learned most.
struct Ranker {
    weights: Vec<f32>,
    learned: Vec<f32>,
    rate: f32,
}

impl Ranker {
    fn new(weights: usize, rate: f32) -> Self {
        Self {
            weights: vec![0.0; weights],
            learned: vec![1e-3; weights],
            rate,
        }
    }

    fn score(&self, features: &Features) -> f32 {
        features
            .0
            .iter()
            .filter_map(|&(number, value)| Some(self.weights.get(number as usize)? * value))
            .sum()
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
            for &(number, value) in &features.0 {
                let number = number as usize;
                if let (Some(weight), Some(learned)) =
                    (self.weights.get_mut(number), self.learned.get_mut(number))
                {
                    let slope = error.mul_add(value, DECAY * *weight);
                    *learned = slope.mul_add(slope, *learned);
                    *weight -= self.rate * slope / learned.sqrt();
                }
            }
        }
    }
}

/// A fixed order that looks random, so that a build repeats byte for byte.
fn shuffle<T>(items: &mut [T], state: &mut u64) {
    for last in (1..items.len()).rev() {
        *state = mix(*state, last as u64);
        let other = state.checked_rem((last as u64).saturating_add(1));
        let other = other.and_then(|other| usize::try_from(other).ok());
        items.swap(last, other.unwrap_or(last));
    }
}

fn ranking_weights(
    guesser: &Guesser,
    mut examples: Vec<Example>,
    dictionary: &Dictionary,
    weights: usize,
) -> Vec<f32> {
    let mut ranker = Ranker::new(weights, RATE);
    // A frequent ending is worth trusting before anything is learned.
    if let Some(shares) = ranker
        .weights
        .get_mut(weight::SHARE..weight::SHARE.saturating_add(ENDINGS))
    {
        shares.fill(0.2);
    }
    let mut state = 3;
    shuffle(&mut examples, &mut state);
    examples.sort_by_key(|example| example.count.min(4));
    examples.truncate(MAX_EXAMPLES);
    for _ in 0..PASSES {
        shuffle(&mut examples, &mut state);
        for example in &examples {
            let answer = dictionary.answer(&example.form, &example.lowered);
            let word = guesser.word(&example.form, &example.lowered, example.opens, answer);
            let held = Held {
                edit: example.edit,
                lemma: &example.lemma,
            };
            let candidates = guesser.candidates::<Features>(&word, Some(held));
            let (features, Some(correct)) = candidates.into_evidence(&example.target) else {
                continue;
            };
            // Unknown words are like the rare ones of the corpus.
            let importance = match example.count {
                1 => 1.0,
                2 | 3 => 0.6,
                _ => 0.25,
            };
            ranker.step(&features, correct, importance);
        }
    }
    ranker.weights
}

/// Weighs the splits of the compounds of the corpus against the right ones.
fn part_weights(guesser: &Guesser, divided: &[Vec<&str>]) -> Vec<f32> {
    let mut ranker = Ranker::new(part_weight::COUNT, 0.1);
    for _ in 0..3 {
        for parts in divided {
            for index in 0..parts.len() {
                let rest = parts.get(index..).unwrap_or_default();
                let (Some(first), Some(last), text) = (rest.first(), rest.last(), rest.concat())
                else {
                    continue;
                };
                let own = OwnParts(if parts.len() == 1 {
                    [None, None, Some(&*text)]
                } else {
                    [(rest.len() > 1).then_some(*first), Some(*last), None]
                });
                let wanted = (rest.len() > 1).then_some(first.len());
                let mut candidates = Vec::new();
                let mut correct = None;
                let splits = text.char_indices().skip(1).map(|(at, _)| Some(at));
                for split in std::iter::once(None).chain(splits) {
                    let mut features = Features::default();
                    let possible = guesser.weigh_split(
                        &text,
                        split,
                        index == 0,
                        Some(&own),
                        |number, value| {
                            features.0.push((offset(number), value));
                        },
                    );
                    if possible {
                        if split == wanted {
                            correct = Some(candidates.len());
                        }
                        candidates.push(features);
                    }
                }
                if let Some(correct) = correct {
                    ranker.step(&candidates, correct, 1.0);
                }
            }
        }
    }
    ranker.weights
}

/// Replaces the answers of the dictionaries by what the guesser makes of them,
/// so that a reader finds the better lemma without guessing.
pub fn reconsider(guesser: &Guesser, external: &mut IndexMap<String, String>, casing: Casing) {
    for (form, lemma) in external {
        if !form.chars().any(char::is_alphabetic) {
            continue;
        }
        let lowered = casing.lowercase(form);
        let word = guesser.word(form, &lowered, false, Some((lemma, true)));
        if let Some(better) = guesser.best(&word)
            && better != *lemma
        {
            *lemma = better;
        }
    }
}
