//! Learns what the words beside an ambiguous one say for each of its lemmas.
//!
//! A lemma has a weight for every word and ending seen beside its word, and for the
//! usual tags of the two words on each side. To these are added weights that it shares
//! with the lemmas whose words end and change alike, and with those whose words are the
//! same part of speech: they know what a rare word has not shown. All are learned from
//! the mistakes made in the text itself.

use std::collections::HashSet;

use indexmap::IndexMap;

use super::Tables;
use super::guesser::shuffle;
use super::text::Text;
use super::usual_tags::{self, Counts, add, most};
use crate::format::{SENTENCE_END, SENTENCE_START};
use crate::guesser::ending;
use crate::lexicon::Bytes;
use crate::neighbours::layout::{Layout, Spoken, Votes};
use crate::neighbours::{
    ALTERNATIVES, Around, Beside, Key, Neighbours, Question, UNUSED, keys, tag_place, tags,
};
use crate::rule::CaseAction;
use crate::sections::{hash, mix};
use crate::usual_tags::{Tag, UsualTags};

/// Added to every share, so that each has a logarithm within bounds.
const UNSEEN: f32 = 0.01;
/// Passes over the text, how far one step goes at first, and what keeps the steps
/// of a weight short that has seen few mistakes.
const PASSES: usize = 3;
const RATE: f32 = 0.07;
const CAUTION: f32 = 1.0;
/// Neighbours that move no lemma by more than this are not worth their bytes.
const LEAST: f32 = 0.2;
/// Units of the stored numbers in one natural logarithm.
const SCALE: f32 = 32.0;

/// A lemma of a word.
struct Choice<'a> {
    lemma: &'a str,
    start: f32,
    /// The rows of weights that speak for it: its own, that of its change in words
    /// that end alike, and that of the part of speech which its word then is.
    rows: [u64; 3],
}

/// One token with several lemmas.
struct Example {
    word: usize,
    /// Which lemma of the word it has.
    right: usize,
    around: Around,
}

/// Learns from the text that `tables` were built from. `None` when nothing beside a
/// word would change its lemma there.
pub fn learn(text: &Text, tables: &Tables) -> Option<(Neighbours, Option<UsualTags>)> {
    let mut forms: IndexMap<u32, IndexMap<u32, Counts>> = IndexMap::new();
    for row in text.rows() {
        let lemmas = forms.entry(row.form).or_default();
        add(lemmas.entry(row.lemma).or_default(), text.tag(row), 1);
    }
    forms.retain(|_, lemmas| lemmas.len() > 1);
    for lemmas in forms.values_mut() {
        // Stable, so that the first lemma seen leads, as in the exact table.
        lemmas.sort_by(|_, left, _, right| seen(right).cmp(&seen(left)));
    }
    let words = forms
        .iter()
        .map(|(&form, lemmas)| choices(text, form, lemmas));
    let words: Vec<Vec<Choice<'_>>> = words.collect();

    let (usual, held_out) = usual_tags::learn(text).unzip();
    let tag = |at: usize| held_out.as_ref().and_then(|tags| tags.get(at)).copied();
    let beside = |word: &str, tag| Beside::of(word, Neighbours::form_key(word), tag);
    let edges = [SENTENCE_START, SENTENCE_END].map(|edge| beside(edge, Tag::EDGE));
    let examples = text.rows().iter().filter_map(|row| {
        let (word, _, lemmas) = forms.get_full(&row.form)?;
        let known = |at: usize| Some(beside(text.word(at)?, tag(at).unwrap_or_default()));
        Some(Example {
            word,
            right: lemmas.get_index_of(&row.lemma)?,
            around: text.around(row, edges, known)?,
        })
    });
    let examples: Vec<Example> = examples.collect();
    let weights = Weights::learned(&words, &examples);

    let mut met: Vec<HashSet<Key>> = vec![HashSet::new(); words.len()];
    for example in &examples {
        if let Some(met) = met.get_mut(example.word) {
            met.extend(told(example.around));
        }
    }
    let written = |kept: &dyn Fn(usize, &str) -> bool| {
        let mut layout = Layout::default();
        let rows = forms.keys().zip(&words).zip(&met).enumerate();
        for (word, ((&form, choices), met)) in rows {
            let form = text.string(form)?;
            if let Some(spoken) = weights.spoken(choices, met, |lemma| kept(word, lemma)) {
                layout.put(in_capitals(form, tables).chain([form.to_owned()]), spoken);
            }
        }
        Neighbours::open(Bytes::Owned(layout.file()?))
    };
    // A lemma that never wins even here would only cost time.
    let all = written(&|_, _| true)?;
    let winners = examples.iter().filter_map(|example| {
        let form = u32::try_from(example.word).ok()?;
        let lemma = all.lemma(form, &Question::Lines(example.around))?;
        Some((example.word, lemma))
    });
    let winners: HashSet<(usize, &str)> = winners.collect();
    Some((
        written(&|word, lemma| winners.contains(&(word, lemma)))?,
        usual,
    ))
}

/// How often a word was seen with a lemma.
fn seen(counts: &Counts) -> u32 {
    counts.iter().sum()
}

/// The lemmas of a word, the usual one first.
#[allow(clippy::cast_precision_loss, reason = "far below 2^24")]
fn choices<'a>(text: &'a Text, form: u32, lemmas: &IndexMap<u32, Counts>) -> Vec<Choice<'a>> {
    let written = text.string(form).unwrap_or_default();
    let last = ending(written, 2).to_lowercase();
    let all = lemmas.values().map(seen).sum::<u32>() as f32;
    let share = |counts| seen(counts) as f32 / all + UNSEEN;
    let usual = lemmas.values().map(share).fold(0.0, f32::max);
    let choices = lemmas.iter().take(ALTERNATIVES.saturating_add(1));
    let choices = choices.map(|(&id, counts)| {
        let lemma = text.string(id).unwrap_or_default();
        Choice {
            lemma,
            start: (share(counts) / usual).ln(),
            rows: [
                mix(u64::from(form), u64::from(id)),
                hash(change(written, lemma), &last),
                most(counts).number().into(),
            ],
        }
    });
    choices.collect()
}

/// How a word becomes its lemma, as a hash: how much is cut at the end, what is added,
/// and which of both has a capital.
fn change(form: &str, lemma: &str) -> u64 {
    let capital = |text: &str| u64::from(text.starts_with(char::is_uppercase));
    let capitals = capital(form) << 1 | capital(lemma);
    let (form, lemma) = (form.to_lowercase(), lemma.to_lowercase());
    let pairs = form.chars().zip(lemma.chars());
    let same = pairs.take_while(|(one, other)| one == other);
    let kept = same.map(|(letter, _)| letter.len_utf8()).sum();
    let rest = |text: &str| text.get(kept..).unwrap_or_default().to_owned();
    let cut = rest(&form).chars().count() as u64;
    hash(mix(capitals, cut), &rest(&lemma))
}

/// The questions that the words around another answer, without what they do not say.
fn told(around: Around) -> [Key; 4] {
    keys(around).map(|key| key >> UNUSED << UNUSED)
}

/// What a lemma is spoken for by, whatever stands beside.
const ALWAYS: u64 = 1 << 32;

/// The number of what the tag at a [place](tag_place) says.
const fn by_tag(place: usize) -> u64 {
    2 << 32 | place as u64
}

/// The features of one token.
fn features(around: Around) -> impl Iterator<Item = u64> {
    let tags = tags(around).into_iter().enumerate();
    let tags = tags.map(|(place, tag)| by_tag(tag_place(place, tag)));
    told(around).into_iter().map(u64::from).chain(tags)
}

/// The weights, each at a hash of its row and its feature.
struct Weights {
    values: Vec<f32>,
    /// The sums of the squares of all steps so far.
    learned: Vec<f32>,
}

impl Weights {
    fn learned(words: &[Vec<Choice<'_>>], examples: &[Example]) -> Self {
        let size = examples.len().saturating_mul(64).clamp(1 << 16, 1 << 24);
        let zeros = vec![0.0; size.next_power_of_two()];
        let mut weights = Self {
            values: zeros.clone(),
            learned: zeros,
        };
        let mut order: Vec<&Example> = examples.iter().collect();
        let mut state = 5;
        for _ in 0..PASSES {
            shuffle(&mut order, &mut state);
            for example in &order {
                if let Some(choices) = words.get(example.word) {
                    weights.step(choices, example);
                }
            }
        }
        weights
    }

    #[allow(clippy::cast_possible_truncation, reason = "only the low bits matter")]
    const fn place(&self, row: u64, feature: u64) -> usize {
        mix(row, feature) as usize & self.values.len().wrapping_sub(1)
    }

    /// What some rows say to one feature.
    fn say(&self, rows: &[u64], feature: u64) -> f32 {
        let said = |&row| self.values.get(self.place(row, feature));
        rows.iter().filter_map(said).sum()
    }

    /// How a lemma starts. Its own row would only repeat its share.
    fn start(&self, choice: &Choice<'_>) -> f32 {
        let [_, shared @ ..] = &choice.rows;
        choice.start + self.say(shared, ALWAYS)
    }

    /// One step of a softmax over the lemmas of a word.
    fn step(&mut self, choices: &[Choice<'_>], example: &Example) {
        let score = |choice: &Choice<'_>| {
            let said = features(example.around).map(|feature| self.say(&choice.rows, feature));
            self.start(choice) + said.sum::<f32>()
        };
        let scores: Vec<f32> = choices.iter().map(score).collect();
        let highest = scores.iter().copied().fold(f32::MIN, f32::max);
        let grown = scores.iter().map(|score| (score - highest).exp());
        let total: f32 = grown.clone().sum();
        for ((at, choice), grown) in choices.iter().enumerate().zip(grown) {
            let slope = grown / total - f32::from(u8::from(at == example.right));
            if slope.abs() < 1e-3 {
                continue;
            }
            let [_, shared @ ..] = choice.rows;
            let spoken =
                features(example.around).flat_map(|feature| choice.rows.map(|row| (row, feature)));
            for (row, feature) in spoken.chain(shared.map(|row| (row, ALWAYS))) {
                let place = self.place(row, feature);
                if let (Some(value), Some(learned)) =
                    (self.values.get_mut(place), self.learned.get_mut(place))
                {
                    *learned = slope.mul_add(slope, *learned);
                    *value -= RATE * slope / (*learned + CAUTION).sqrt();
                }
            }
        }
    }

    /// What is said of those lemmas of a word that are `kept`, in whole numbers and
    /// relative to its usual one. `None` if there are none.
    fn spoken<'a>(
        &self,
        choices: &[Choice<'a>],
        met: &HashSet<Key>,
        kept: impl Fn(&str) -> bool,
    ) -> Option<Spoken<'a>> {
        let (usual, others) = choices.split_first()?;
        let others = others.iter().filter(|choice| kept(choice.lemma));
        let lemmas = others.clone().map(|choice| {
            let start = SCALE * (self.start(choice) - self.start(usual));
            #[expect(clippy::cast_possible_truncation, reason = "some hundreds")]
            let start = start.round() as i16;
            (choice.lemma, start)
        });
        let lemmas: Vec<_> = lemmas.collect();
        lemmas.first()?;
        let votes = |feature| {
            let mut said = [0.0; ALTERNATIVES];
            for (said, choice) in said.iter_mut().zip(others.clone()) {
                *said = self.say(&choice.rows, feature) - self.say(&usual.rows, feature);
            }
            said
        };
        let whole = |said: [f32; ALTERNATIVES]| -> Votes {
            #[expect(clippy::cast_possible_truncation, reason = "within a byte")]
            said.map(|said| (SCALE * said).round().clamp(-128.0, 127.0) as i8)
        };
        let by_key = met.iter().filter_map(|&key| {
            let said = votes(u64::from(key));
            let matters = said.iter().any(|said| said.abs() > LEAST);
            matters.then(|| (key, whole(said)))
        });
        Some(Spoken {
            lemmas,
            by_key: by_key.collect(),
            by_tag: std::array::from_fn(|place| whole(votes(by_tag(place)))),
        })
    }
}

/// The spellings with capitals that the exact table answers through `form`.
fn in_capitals(form: &str, tables: &Tables) -> impl Iterator<Item = String> {
    let casing = tables.casing;
    let through = casing.lowercase(form) == form && !tables.lower.contains_key(form);
    [CaseAction::Title, CaseAction::Upper]
        .into_iter()
        .filter(move |_| through)
        .map(move |case| case.apply_with(form, casing))
        .filter(move |capitals| capitals != form && !tables.exact.contains_key(capitals))
}
