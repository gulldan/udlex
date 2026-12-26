//! Spells the lemmas that [`Letters`] finds ways to.

#![allow(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    reason = "places are bounded by the word that they are in"
)]

use std::borrow::Cow;

use super::letters::{
    AS_FORM, Classes, FAR, KEPT, LONGEST, Lemma, Letters, SHAPES, SMALL, Steps, TITLE, UPPER,
    Votes, WRITTEN, Way, Ways, Weighed, Written, capitals, either,
};
use crate::normalization::{never_joins, nfc};

/// The syllables of Hangul that letters make, the opposite of [`apart`].
fn together(letters: &str) -> String {
    let mut text = String::with_capacity(letters.len());
    // The number of the last syllable, while another letter can join it.
    let mut last: Option<u32> = None;
    for letter in letters.chars() {
        let code = letter as u32;
        let joined = match (code, last) {
            (0x1161..=0x1175, Some(first)) if first < 0xAC00 => {
                Some(0xAC00 + ((first - 0x1100) * 21 + code - 0x1161) * 28)
            }
            (0x11A8..=0x11C2, Some(open)) if open >= 0xAC00 && (open - 0xAC00) % 28 == 0 => {
                Some(open + code - 0x11A7)
            }
            _ => None,
        };
        if let Some(syllable) = joined.and_then(char::from_u32) {
            text.pop();
            text.push(syllable);
        } else {
            text.push(letter);
        }
        last = joined.or_else(|| (0x1100..=0x1112).contains(&code).then_some(code));
    }
    text
}

/// The letters of a syllable of Hangul; `None` for any other letter.
pub fn parts(letter: char) -> Option<[Option<char>; 3]> {
    let syllable = (letter as u32).checked_sub(0xAC00)?;
    let last = syllable % 28;
    (syllable < 11_172).then(|| {
        [
            char::from_u32(0x1100 + syllable / 588),
            char::from_u32(0x1161 + syllable % 588 / 28),
            char::from_u32(0x11A7 + last).filter(|_| last > 0),
        ]
    })
}

/// The syllables of Hangul in their letters.
pub fn apart(text: &str) -> String {
    let mut letters = String::with_capacity(text.len() * 3);
    for letter in text.chars() {
        if let Some(parts) = parts(letter) {
            letters.extend(parts.into_iter().flatten());
        } else {
            letters.push(letter);
        }
    }
    letters
}

/// What the lemmas of one word are written from.
pub struct Speller<'a> {
    letters: &'a Letters,
    pub word: Classes,
    lowered: &'a str,
    /// Where each letter of `lowered` begins.
    starts: [u8; LONGEST + 1],
    /// The form where it has capitals, and a letter for each of `lowered`.
    form: Option<&'a str>,
    /// How many capitals the form has, and what they look like.
    capitals: usize,
    pub shape: usize,
    /// Whether no letter of the word can join what stands before it.
    apart: bool,
}

/// How many capitals a form has, and what they look like: the first one, more, all, and
/// whether the form opens a sentence.
pub fn shape(form: &str, opens: bool) -> (usize, usize) {
    let first = form.chars().next().is_some_and(char::is_uppercase);
    let capitals = form.chars().filter(|letter| letter.is_uppercase()).count();
    let letters = form.chars().filter(|letter| letter.is_alphabetic()).count();
    let shape = usize::from(first)
        + 2 * usize::from(capitals > 1)
        + 4 * usize::from(capitals == letters)
        + 8 * usize::from(opens);
    (capitals, shape)
}

impl<'a> Speller<'a> {
    /// `None` for a word too long.
    pub fn new(letters: &'a Letters, form: &'a str, lowered: &'a str, opens: bool) -> Option<Self> {
        let mut word = Classes::new();
        let mut starts = [0; LONGEST + 1];
        for (at, letter) in lowered.char_indices() {
            starts[word.letters] = at as u8;
            if !word.push(letters.class(letter)) {
                return None;
            }
        }
        starts[word.letters] = lowered.len() as u8;
        let (capitals, shape) = if form == lowered {
            (0, 8 * usize::from(opens))
        } else {
            shape(form, opens)
        };
        let alike = capitals > 0 && form.chars().count() == word.letters;
        Some(Self {
            letters,
            word,
            lowered,
            starts,
            form: alike.then_some(form),
            capitals,
            shape,
            apart: never_joins(lowered),
        })
    }

    /// The likeliest lemmas, or only the first where that is `enough`.
    pub fn write(
        &self,
        votes: Votes<'_>,
        ways: &Ways,
        steps: &Steps,
        enough: impl Fn(&str, i32) -> bool,
    ) -> Written {
        let mut spelled = Ways::default();
        let mut room = [(0, KEPT); LONGEST];
        if let Some(settled) = self.letters.settled[self.shape % SHAPES] {
            for (parent, way) in (0..).zip(ways.known()) {
                spelled.add(Way {
                    past: [settled.into(), 0],
                    parent,
                    ..*way
                });
            }
        } else {
            let weighed = capitals(votes, &self.word, self.shape, ways);
            for ((parent, way), weighed) in (0..).zip(ways.known()).zip(&weighed) {
                let titled = self.capitals == 1
                    && self.shape & 1 == 1
                    && self.begins(steps.changed(parent as usize, &mut room));
                for (capitals, chance) in (0..).zip(self.capitals(weighed, titled)) {
                    if let Some(chance) = chance {
                        spelled.add(Way {
                            chance: way.chance + chance,
                            past: [capitals, 0],
                            parent,
                            ..*way
                        });
                    }
                }
            }
        }
        let mut written = Written {
            text: String::with_capacity((self.lowered.len() + 8) * WRITTEN),
            lemmas: Vec::with_capacity(WRITTEN),
            enough: false,
        };
        let edge = spelled.known().first().map_or(0, |best| best.chance - FAR);
        for way in spelled.known().iter().filter(|way| way.chance > edge) {
            let changed = steps.changed(way.parent as usize, &mut room);
            let start = written.text.len();
            self.spell(changed, way.past[0].into(), &mut written.text);
            let lemma = &written.text[start..];
            if lemma.is_empty() {
                continue;
            }
            let known = (written.lemmas.iter_mut())
                .find(|known| written.text[known.start..known.end] == *lemma);
            if let Some(known) = known {
                known.chance = either(known.chance, way.chance);
                written.text.truncate(start);
                continue;
            }
            written.enough = start == 0 && enough(lemma, way.chance);
            written.lemmas.push(Lemma {
                start,
                end: written.text.len(),
                chance: way.chance,
                ending: way.written,
            });
            if written.enough || written.lemmas.len() == WRITTEN {
                break;
            }
        }
        written
    }

    /// The chances of the uses of capitals in a lemma, where two that write the same are
    /// one: `titled` where the only capital of the form is the first letter of the lemma.
    #[inline]
    fn capitals(&self, weighed: &Weighed, titled: bool) -> [Option<i32>; UPPER + 1] {
        let mut chances = [None; UPPER + 1];
        for &(capitals, chance) in weighed.known() {
            chances[usize::from(capitals) & UPPER] = Some(i32::from(chance));
        }
        let mut join = |one: usize, other: usize| {
            if let Some(chance) = chances[other].take() {
                chances[one] = Some(chances[one].map_or(chance, |known| either(known, chance)));
            }
        };
        if self.form.is_none() {
            join(SMALL, AS_FORM);
        } else if titled {
            join(AS_FORM, TITLE);
        }
        chances
    }

    /// Whether the first letter stays, with nothing before it.
    fn begins(&self, changed: &[(u16, u16)]) -> bool {
        changed.first().is_none_or(|&(letter, change)| {
            let change = &self.letters.changes[usize::from(change)];
            letter > 0 || change.keep && change.before.is_empty()
        })
    }

    /// Appends the lemma.
    pub fn spell(&self, changed: &[(u16, u16)], capitals: usize, text: &mut String) {
        let source = match (capitals, self.form) {
            (AS_FORM, Some(form)) => form,
            _ => self.lowered,
        };
        let start = text.len();
        let starts = |number: usize| -> usize {
            if std::ptr::eq(source, self.lowered) {
                self.starts[number.min(LONGEST)].into()
            } else {
                source
                    .char_indices()
                    .nth(number)
                    .map_or(source.len(), |(at, _)| at)
            }
        };
        let mut from = 0;
        let mut apart = self.apart;
        for &(number, change) in changed {
            let (at, end) = (starts(number.into()), starts(usize::from(number) + 1));
            let change = &self.letters.changes[usize::from(change)];
            apart &= change.apart;
            text.push_str(&source[from..at]);
            text.push_str(&change.before);
            if change.keep {
                text.push_str(&source[at..end]);
            }
            text.push_str(&change.after);
            from = end;
        }
        text.push_str(&source[from..]);
        let lemma = &text[start..];
        let cased = match capitals {
            TITLE => Some(self.letters.casing.title(lemma)),
            UPPER => Some(self.letters.casing.uppercase(lemma)),
            _ => None,
        };
        if self.letters.hangul {
            let joined = together(cased.as_deref().unwrap_or(lemma));
            text.truncate(start);
            text.push_str(&nfc(&joined));
            return;
        }
        let normal = match &cased {
            Some(cased) => nfc(cased),
            // Marks may stand after another letter now.
            None if !apart => nfc(lemma),
            None => return,
        };
        if let Cow::Owned(normal) = normal {
            text.truncate(start);
            text.push_str(&normal);
        } else if let Some(cased) = cased {
            text.truncate(start);
            text.push_str(&cased);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syllables_come_back_from_their_letters() {
        let syllables: String = ('\u{AC00}'..='\u{D7A3}').collect();
        assert_eq!(together(&apart(&syllables)), syllables);
        // A letter that nothing can join stays as it is.
        for letters in ["\u{1161}\u{11A8}", "a\u{11A8}", "\u{1100}\u{1100}"] {
            assert_eq!(together(letters), letters);
        }
    }
}
