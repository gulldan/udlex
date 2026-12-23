//! Learns which neighbours tell the lemmas of an ambiguous word apart.

use indexmap::IndexMap;

use super::Tables;
use crate::lexicon::Bytes;
use crate::neighbours::{ALTERNATIVES, Neighbours, features, seed, vote_key};
use crate::rule::CaseAction;
use crate::sections::{hash, hash_table, join, offset, put_number, put_text};

/// How far a neighbour is trusted: its word and its ending, and both sides, say
/// much the same, so that their full sum would be too sure.
const TRUST: f64 = 0.45;
/// Added to every share, so that a lemma never seen beside a word has a logarithm.
const UNSEEN: f64 = 0.01;
/// Neighbours that move no lemma by more than this are not worth their bytes.
const LEAST: f64 = 0.7;
/// Units of the stored numbers in one natural logarithm.
const SCALE: f64 = 32.0;

/// How often each lemma of a word was seen: the usual one, the alternatives, and
/// all lemmas together.
type Counts = [u32; ALTERNATIVES + 2];

const ALL: usize = ALTERNATIVES + 1;

/// One token of the corpus: the word, its lemma, the words before and after.
pub type Occurrence<'a> = [&'a str; 4];

/// Learns from the tokens that `tables` were built from; `None` when no word is
/// ambiguous there.
pub fn learn<'a>(
    occurrences: impl Iterator<Item = Occurrence<'a>> + Clone,
    tables: &Tables,
) -> Option<Neighbours> {
    let mut forms: IndexMap<&str, IndexMap<&str, u32>> = IndexMap::new();
    for [form, lemma, ..] in occurrences.clone() {
        bump(forms.entry(form).or_default().entry(lemma).or_default());
    }
    forms.retain(|_, lemmas| lemmas.len() > 1);
    for lemmas in forms.values_mut() {
        // Stable, so that the first lemma seen leads, as in the exact table.
        lemmas.sort_by(|_, left, _, right| right.cmp(left));
    }
    let mut votes: IndexMap<(usize, u64), Counts> = IndexMap::new();
    for [form, lemma, previous, next] in occurrences {
        let Some((number, _, lemmas)) = forms.get_full(form) else {
            continue;
        };
        let place = lemmas.get_index_of(lemma).filter(|&place| place < ALL);
        for feature in features(previous, next) {
            let counts = votes.entry((number, feature)).or_default();
            for place in place.into_iter().chain([ALL]) {
                counts.get_mut(place).map(bump);
            }
        }
    }

    let shares: Vec<Vec<f64>> = forms
        .values()
        .map(|lemmas| {
            let all: f64 = lemmas.values().copied().map(f64::from).sum();
            let shares = lemmas.values().map(|&count| f64::from(count) / all);
            shares.take(ALL).collect()
        })
        .collect();
    let mut spoken: Vec<Vec<(u64, u32)>> = vec![Vec::new(); forms.len()];
    for ((number, feature), counts) in votes {
        if let (Some(shares), Some(spoken)) = (shares.get(number), spoken.get_mut(number))
            && let Some(packed) = packed(&counts, shares)
        {
            spoken.push((feature, packed));
        }
    }

    let mut rows = Vec::new();
    let mut form_slots = Vec::new();
    let mut vote_slots = Vec::new();
    for (((form, lemmas), shares), spoken) in forms.iter().zip(&shares).zip(spoken) {
        if spoken.is_empty() {
            continue;
        }
        let number = offset(rows.len());
        let alternatives = shares.get(1..).unwrap_or_default();
        put_number(&mut rows, alternatives.len());
        let usual = shares.first().copied().unwrap_or_default();
        for share in alternatives {
            let start = SCALE * ((share + UNSEEN) / (usual + UNSEEN)).ln();
            #[expect(clippy::cast_possible_truncation, reason = "a few hundred at most")]
            rows.extend_from_slice(&(start.round() as i32).to_le_bytes());
        }
        for lemma in lemmas.keys().skip(1).take(alternatives.len()) {
            put_text(&mut rows, lemma);
        }
        form_slots.push((hash(seed::FORM, form), number));
        for capitals in in_capitals(form, tables) {
            form_slots.push((hash(seed::FORM, &capitals), number));
        }
        let keys = spoken.into_iter();
        vote_slots.extend(keys.map(|(feature, packed)| (vote_key(number, feature), packed)));
    }
    if rows.is_empty() {
        return None;
    }
    let file = join(&[
        &hash_table(&mut form_slots),
        &rows,
        &hash_table(&mut vote_slots),
    ]);
    Neighbours::open(Bytes::Owned(file))
}

/// What one neighbour says of each alternative, relative to the usual lemma;
/// `None` when it says next to nothing.
fn packed(counts: &Counts, shares: &[f64]) -> Option<u32> {
    let all = f64::from(*counts.get(ALL)?);
    let mut spoken = counts.iter().zip(shares).map(|(&count, share)| {
        // One more occurrence with the usual shares tempers the rare neighbours.
        let here = (f64::from(count) + share) / (all + 1.0);
        ((here + UNSEEN) / (share + UNSEEN)).ln()
    });
    let usual = spoken.next()?;
    let mut packed = [0_u8; ALTERNATIVES];
    let mut most = 0.0_f64;
    for (byte, spoken) in packed.iter_mut().zip(spoken) {
        let difference = spoken - usual;
        most = most.max(difference.abs());
        let vote = (SCALE * TRUST * difference).round();
        #[expect(clippy::cast_possible_truncation, reason = "clamped to a byte")]
        let vote = vote.clamp(f64::from(i8::MIN), f64::from(i8::MAX)) as i8;
        *byte = vote.cast_unsigned();
    }
    (most > LEAST).then_some(u32::from_le_bytes(packed))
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

const fn bump(count: &mut u32) {
    *count = count.saturating_add(1);
}
