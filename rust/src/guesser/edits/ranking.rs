//! Finds the best candidate of a word without weighing the others to the end.

#![allow(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    reason = "places are bounded by the lists they are for, and counts are small"
)]
#![allow(
    clippy::suboptimal_flops,
    reason = "a fused step is a library call on x86-64"
)]

use std::borrow::Cow;

use super::{
    BEGINNINGS, ENDINGS, Edits, LEVELS, Level, MAX_VOTES, SLACK, UNSEEN, accentless,
    for_each_level, logarithm, section, seed, unmarked, weight,
};
use crate::guesser::{TEXT, Word, capitals, ending};
use crate::normalization::{has_lowercase_mapping, into_nfc, is_unmarked, joins_backwards};
use crate::rule::CaseAction;
use crate::sections::{Row, find, hash, mix, prefetch, prefetch_slot};

/// How many edits the endings of one word may propose.
const MAX_PROPOSALS: usize = 10;
/// Room for what the endings and the beginnings can propose, in whole vectors.
const ROOM: usize = (MAX_PROPOSALS + BEGINNINGS * MAX_VOTES).next_multiple_of(8);
/// The edits proposed for a word: an open hash table of their places.
struct Proposals {
    edits: [u32; ROOM],
    count: usize,
    places: [u8; Self::PLACES],
}

impl Proposals {
    const PLACES: usize = 128;
    const FREE: u8 = u8::MAX;

    const fn new() -> Self {
        Self {
            edits: [0; ROOM],
            count: 0,
            places: [Self::FREE; Self::PLACES],
        }
    }

    /// The place of an edit, or where it would be noted.
    #[inline]
    fn find(&self, edit: u32) -> Result<usize, usize> {
        let mut at = edit as usize % Self::PLACES;
        loop {
            let place = self.places[at];
            if place == Self::FREE {
                return Err(at);
            }
            if self.edits[usize::from(place)] == edit {
                return Ok(usize::from(place));
            }
            at = (at + 1) % Self::PLACES;
        }
    }

    #[inline]
    const fn push(&mut self, edit: u32, at: usize) {
        self.places[at] = self.count as u8;
        self.edits[self.count] = edit;
        self.count += 1;
    }
}

struct Candidate {
    start: usize,
    end: usize,
    hash: u64,
    score: f32,
    /// Known to have no letter that changes when lowercased.
    lowercase: bool,
}

/// The candidates of one word, whose text lies in one string.
struct Candidates {
    text: String,
    list: Vec<Candidate>,
}

impl Candidates {
    fn lemma(&self, index: usize) -> &str {
        let candidate = &self.list[index];
        self.text
            .get(candidate.start..candidate.end)
            .unwrap_or_default()
    }

    /// The place of the lemma written from `start` on, which joins the list
    /// unless it is there.
    #[inline]
    fn written(&mut self, start: usize, lowercase: bool) -> usize {
        let lemma = &self.text[start..];
        let hash = hash(TEXT, lemma);
        for (index, known) in self.list.iter().enumerate() {
            if known.hash == hash && self.text[known.start..known.end] == *lemma {
                self.text.truncate(start);
                return index;
            }
        }
        self.list.push(Candidate {
            start,
            end: self.text.len(),
            hash,
            score: 0.0,
            lowercase,
        });
        self.list.len() - 1
    }

    fn insert(&mut self, lemma: &str, lowercase: bool) -> usize {
        let start = self.text.len();
        self.text.push_str(lemma);
        self.written(start, lowercase)
    }
}

/// The best candidate so far.
struct Best {
    index: usize,
    score: f32,
}

/// Where the last `count` letters start.
#[inline]
fn before_last(text: &str, count: usize) -> usize {
    let mut at = text.len();
    let bytes = text.as_bytes();
    for _ in 0..count {
        at = at.saturating_sub(1);
        while at > 0 && bytes[at] & 0xC0 == 0x80 {
            at -= 1;
        }
    }
    at
}

impl Edits {
    /// What a lemma gains by how often the corpus has it, in four classes, and by whether
    /// a dictionary lists it, where one answers for the word or not.
    fn counted(&self, frequency: usize, listed: usize, answered: usize) -> [f32; 3] {
        [
            self.named[weight::FREQUENCY + frequency],
            self.named[weight::LISTED + listed],
            self.named[weight::KNOWN + (frequency * 2 + listed) * 2 + answered],
        ]
    }

    /// More than [`Self::counted`] can add to a score.
    pub(super) fn most_from_counts(&self, answered: usize) -> f32 {
        let all = (0..8).map(|known| self.counted(known / 2, known % 2, answered));
        let all = all.map(|weights| weights.iter().sum::<f32>());
        all.fold(f32::MIN, f32::max) + SLACK
    }

    /// The candidate with the highest score, the earlier one of equals.
    pub fn best(&self, word: &Word<'_>) -> Option<String> {
        let level_slots = self.sections.get(section::LEVEL_SLOTS);
        let level_rows = self.sections.get(section::LEVELS);
        let lemma_slots = self.sections.get(section::LEMMA_SLOTS);
        let restored_slots = self.sections.get(section::RESTORED_SLOTS);
        let twin_slots = self.sections.get(section::TWIN_SLOTS);
        let twin_rows = self.sections.get(section::TWINS);

        // Every table is asked before the first answer is waited for.
        let mut keys = [None; LEVELS];
        for_each_level(&word.lowered, |level, key| {
            if level > 0 {
                keys[level] = Some(key);
                prefetch_slot(level_slots, key);
            }
        });
        let lowered_key = hash(TEXT, &word.lowered);
        let twin_key = if is_unmarked(&word.lowered) {
            lowered_key
        } else {
            hash(TEXT, &unmarked(&word.lowered))
        };
        prefetch_slot(twin_slots, twin_key);
        prefetch_slot(lemma_slots, lowered_key);
        prefetch_slot(restored_slots, lowered_key);
        let rows = keys.map(|key| {
            let row = find(level_slots, key?)? as usize;
            prefetch(level_rows, row);
            prefetch(level_rows, row + 63);
            Some(row)
        });
        let twins = find(twin_slots, twin_key).map(|row| row as usize);
        if let Some(row) = twins {
            prefetch(twin_rows, row);
        }
        let mut levels = rows.map(|row| Level::read(Row::at(level_rows, row?)?));
        levels[0] = self.everywhere;

        let mut list = Candidates {
            text: String::with_capacity(word.form.len() * 16),
            list: Vec::with_capacity(24),
        };
        self.propose(&mut list, word, &levels);
        let form = self.add_spellings(&mut list, word, &keys);
        if let Some(row) = twins.and_then(|row| Row::at(twin_rows, row)) {
            self.add_twins(&mut list, row);
        }
        for candidate in &list.list {
            prefetch_slot(lemma_slots, candidate.hash);
            prefetch_slot(restored_slots, candidate.hash);
        }

        let leader = list
            .list
            .iter()
            .enumerate()
            .reduce(|best, next| {
                if next.1.score > best.1.score {
                    next
                } else {
                    best
                }
            })?
            .0;
        let mut best = Best {
            index: leader,
            score: f32::NEG_INFINITY,
        };
        let proposed = list.list.len();
        self.weigh(&list, leader, form, word, &mut best);
        for index in (0..proposed).filter(|&index| index != leader) {
            self.weigh(&list, index, form, word, &mut best);
        }
        if !restored_slots.is_empty() {
            let gain = self.most_from_lemma(word) + self.most_from_restoring;
            let highest = best.score;
            let beaten = |score: f32| score + gain < highest;
            for index in 0..proposed {
                if !beaten(list.list[index].score) {
                    self.restore(&mut list, index, beaten);
                }
            }
            for index in proposed..list.list.len() {
                self.weigh(&list, index, form, word, &mut best);
            }
        }
        Some(self.divided(list.lemma(best.index)))
    }

    /// The word as it stands and lowercased, and what the dictionaries answer; the
    /// place of the first.
    #[inline]
    fn add_spellings(
        &self,
        list: &mut Candidates,
        word: &Word<'_>,
        keys: &[Option<u64>; LEVELS],
    ) -> usize {
        if let Some((lemma, as_spelled)) = word.dictionary {
            let shaped = capitals(lemma) * 8 + word.shape;
            let spelled = usize::from(as_spelled) + 33;
            let index = list.insert(lemma, false);
            let score = &mut list.list[index].score;
            *score += self.named[weight::DICTIONARY];
            *score += self.named[weight::DICTIONARY + 1 + shaped];
            *score += self.named[weight::DICTIONARY + spelled];
            for &key in keys.iter().flatten().filter(|&&key| key != 0) {
                *score += self.hashed(mix(seed::ANSWERED, key));
            }
        }
        let form = list.insert(&word.form, word.form == word.lowered);
        let score = &mut list.list[form].score;
        *score += self.named[weight::COPY];
        *score += self.named[weight::COPY + 1 + word.shape];
        if word.form != word.lowered {
            let index = list.insert(&word.lowered, false);
            let score = &mut list.list[index].score;
            *score += self.named[weight::LOWERED];
            *score += self.named[weight::LOWERED + 1 + word.shape];
        }
        form
    }

    /// The edits that the word's endings took, and its beginnings.
    #[inline]
    fn proposals(&self, endings: &[Option<Level>], beginnings: &[Option<Level>]) -> Proposals {
        let mut proposals = Proposals::new();
        // The longest ending proposes first.
        'enough: for level in endings.iter().rev().flatten() {
            for (edit, _) in level.votes() {
                if proposals.count == MAX_PROPOSALS {
                    break 'enough;
                }
                if let Err(at) = proposals.find(edit) {
                    proposals.push(edit, at);
                }
            }
        }
        // Beginnings only speak for the edits that change the beginning.
        let changes_front = |edit: u32| {
            let edit = self.all.get(edit as usize).and_then(Option::as_ref);
            edit.is_some_and(|edit| edit.front_cut > 0 || !edit.front.is_empty())
        };
        for level in beginnings.iter().rev().flatten() {
            for (edit, _) in level.votes() {
                if changes_front(edit)
                    && let Err(at) = proposals.find(edit)
                {
                    proposals.push(edit, at);
                }
            }
        }
        proposals
    }

    /// What the levels say for every proposal alike, and for each.
    #[inline]
    fn support(
        &self,
        proposals: &Proposals,
        levels: &[Option<Level>; LEVELS],
    ) -> (f32, [f32; ROOM]) {
        let (endings, _) = levels.split_at(ENDINGS);
        let mut shared = 0.0;
        let mut scores = [0.0_f32; ROOM];
        let unseen = logarithm(UNSEEN);
        let vectors = proposals.count.div_ceil(4);
        for (at, level) in levels.iter().enumerate() {
            let Some(level) = level else {
                shared += self.named[weight::MISSING + at];
                continue;
            };
            let mut values = [unseen; ROOM];
            for ((edit, _), share) in level.votes().zip(level.shares()) {
                if let Ok(place) = proposals.find(edit) {
                    values[place] = share;
                }
            }
            let mut add = |weight: f32| {
                let scores = scores.as_chunks_mut::<4>().0.iter_mut();
                for (scores, values) in scores.zip(values.as_chunks::<4>().0).take(vectors) {
                    for (score, value) in scores.iter_mut().zip(values) {
                        *score += weight * value;
                    }
                }
            };
            add(self.named[weight::SHARE + at]);
            if level.total < 3 {
                add(self.named[weight::RARE + at]);
            }
        }
        let longest = endings.iter().rposition(Option::is_some).unwrap_or(0);
        shared += self.named[weight::LONGEST + longest];
        self.mark_leads(proposals, &mut scores, endings);
        (shared, scores)
    }

    /// Candidates of the edits that the word's endings and beginnings took.
    fn propose(&self, list: &mut Candidates, word: &Word<'_>, levels: &[Option<Level>; LEVELS]) {
        let (endings, beginnings) = levels.split_at(ENDINGS);
        let proposals = self.proposals(endings, beginnings);
        let (shared, scores) = self.support(&proposals, levels);
        let bare;
        let original = if self.folds {
            bare = into_nfc(unmarked(&word.form));
            &*bare
        } else {
            &*word.form
        };
        let basis = if self.folds {
            into_nfc(unmarked(&word.lowered)).into()
        } else {
            Cow::Borrowed(&*word.lowered)
        };
        let letters = word.lowered.chars().count();
        let sources = [original, &*basis].map(|text| {
            let count = if text.len() == word.lowered.len() && text.is_ascii() {
                text.len()
            } else {
                text.chars().count()
            };
            (
                text,
                count,
                joins_backwards(text),
                !has_lowercase_mapping(text),
            )
        });
        for (&number, &score) in proposals.edits.iter().zip(&scores).take(proposals.count) {
            let Some(Some(edit)) = self.all.get(number as usize) else {
                continue;
            };
            let (source, count, joins, lowercase) =
                sources[usize::from(edit.case != CaseAction::Keep)];
            let cut = edit.front_cut.saturating_add(edit.back_cut);
            // Nothing of the word would stay.
            if cut >= count {
                continue;
            }
            let from = match edit.front_cut {
                0 => 0,
                cut => source.char_indices().nth(cut).map_or(0, |(at, _)| at),
            };
            let kept = &source[from..before_last(source, edit.back_cut)];
            let start = list.text.len();
            let cased = matches!(edit.case, CaseAction::Title | CaseAction::Upper);
            let joins = edit.joins
                || if from == 0 {
                    joins
                } else {
                    joins_backwards(kept)
                };
            if cased || joins {
                let mut text = [&*edit.front, kept, &*edit.back].concat();
                if cased {
                    text = edit.case.apply_with(&text, self.casing);
                }
                list.text.push_str(&into_nfc(text));
            } else {
                if !edit.front.is_empty() {
                    list.text.push_str(&edit.front);
                }
                list.text.push_str(kept);
                if !edit.back.is_empty() {
                    list.text.push_str(&edit.back);
                }
            }
            let mut score = score + shared;
            score += edit.weight;
            let stem = letters.saturating_sub(cut);
            score += self.named[weight::STEM + stem.min(5)];
            let quarters = (stem * 4).checked_div(letters).unwrap_or(0);
            score += self.named[weight::KEPT + quarters];
            let index = list.written(start, lowercase && edit.lowercase && !cased && !joins);
            list.list[index].score += score;
        }
    }

    /// Marks the edits that lead at the longest endings with enough words.
    fn mark_leads(
        &self,
        proposals: &Proposals,
        scores: &mut [f32; ROOM],
        endings: &[Option<Level>],
    ) {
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
            if let Some((edit, _)) = first
                && let Ok(place) = proposals.find(edit)
            {
                scores[place] += self.named[weight::LEADS + rank];
                scores[place] += self.named[weight::LEADS_AT + rank * ENDINGS + length];
            }
        }
    }

    /// Lemmas of the corpus words that differ from this one in marks alone.
    fn add_twins(&self, list: &mut Candidates, mut row: Row<'_>) {
        let (Some(total), Some(count)) = (row.number(), row.number()) else {
            return;
        };
        for _ in 0..count {
            let (Some(count), Some(lemma)) = (row.number(), row.text()) else {
                return;
            };
            if count == 0 {
                continue;
            }
            let share = logarithm(count as f32 / total as f32);
            let index = list.insert(lemma, false);
            let score = &mut list.list[index].score;
            *score += self.named[weight::TWIN];
            *score += self.named[weight::TWIN + 1] * share;
            *score += self.named[weight::TWIN + 1 + count.min(3) as usize];
        }
    }

    /// Weighs the lemma of a candidate, as far as it can be the best.
    fn weigh(
        &self,
        list: &Candidates,
        index: usize,
        form: usize,
        word: &Word<'_>,
        best: &mut Best,
    ) {
        let candidate = &list.list[index];
        let answered = usize::from(word.dictionary.is_some());
        let lemma = list.lemma(index);
        let written = if candidate.lowercase {
            0
        } else {
            capitals(lemma)
        };
        let spelled = [
            weight::CAPITALS + written * 8 + word.shape,
            weight::SAME + usize::from(index == form) * 2 + answered,
            weight::OPENING + (usize::from(word.opens) * 4 + written) * 4 + (word.shape >> 1),
        ]
        .map(|number| self.named[number]);
        let most = candidate.score
            + spelled[0]
            + spelled[1]
            + spelled[2]
            + self.most_from_counts[answered];
        if most + self.most_from_endings < best.score {
            return;
        }
        let final_letters = [1, 2, 3].map(|length| {
            let key = hash(seed::LEMMA_ENDING + length as u64, ending(lemma, length));
            self.hashed(key)
        });
        if most + final_letters[0] + final_letters[1] + final_letters[2] + SLACK < best.score {
            return;
        }
        let (count, listed) = self.lemma(candidate.hash);
        let frequency = match count {
            0 => 0,
            1 => 1,
            2..=4 => 2,
            _ => 3_usize,
        };
        let counted = self.counted(frequency, usize::from(listed), answered);
        let mut score = candidate.score;
        for weight in counted.into_iter().chain(spelled).chain(final_letters) {
            score += weight;
        }
        if score > best.score || (score >= best.score && index < best.index) {
            *best = Best { index, score };
        }
    }

    /// The key of the lemmas that differ from a candidate in marks alone.
    fn bare(&self, list: &Candidates, index: usize) -> u64 {
        let candidate = &list.list[index];
        let lemma = list.lemma(index);
        let lowercase = candidate.lowercase || !has_lowercase_mapping(lemma);
        if lowercase && is_unmarked(lemma) {
            candidate.hash
        } else {
            hash(TEXT, &accentless(lemma, self.casing))
        }
    }

    /// Known lemmas that differ from the candidate at `index` in marks alone;
    /// what speaks for the candidate speaks for them, unless an earlier one that
    /// is `beaten` has the same lemmas.
    fn restore(&self, list: &mut Candidates, index: usize, beaten: impl Fn(f32) -> bool) {
        let key = self.bare(list, index);
        let slots = self.sections.get(section::RESTORED_SLOTS);
        let row = Row::find(slots, self.sections.get(section::RESTORED), key);
        let Some(mut row) = row else {
            return;
        };
        let mut earlier = 0..index;
        if earlier.any(|at| beaten(list.list[at].score) && self.bare(list, at) == key) {
            return;
        }
        let score = list.list[index].score;
        for rank in 0..row.number().unwrap_or(0).min(4) {
            let Some(lemma) = row.text() else {
                return;
            };
            let key = hash(TEXT, lemma);
            if list.list.iter().any(|known| known.hash == key) {
                continue;
            }
            let restored = list.insert(lemma, false);
            let restored = &mut list.list[restored].score;
            *restored += score;
            *restored += self.named[weight::RESTORED];
            *restored += self.named[weight::RESTORED + 1 + rank as usize];
        }
    }
}
