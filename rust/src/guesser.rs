//! Guesses the lemma of a word that no table holds.
//!
//! The lemma is written letter by letter ([`letters`]), and what the word lists know
//! chooses among the likeliest ways to write it ([`choice`]). A dictionary before
//! format 6 guesses by the endings that words change instead ([`edits`]).

use std::borrow::Cow;
use std::sync::{Mutex, OnceLock};

use crate::lexicon::Bytes;
use crate::normalization::{Casing, has_lowercase_mapping, nfc};
use crate::sections::{Sections, hash, mix};

#[cfg(not(feature = "train"))]
mod choice;
#[cfg(feature = "train")]
pub mod choice;
mod edits;
pub mod letters;
pub mod spelling;

/// How many guesses are kept, and the bytes of the longest word that is: names
/// and terms return within a text, and a guess costs as much as fifty lookups.
const REMEMBERED: usize = 1 << 14;
const LONGEST_REMEMBERED: usize = 64;

/// Tells the hashes of lemmas and their parts from others.
pub const TEXT: u64 = 300;

/// The last `length` characters, or all of them.
pub fn ending(text: &str, length: usize) -> &str {
    length
        .checked_sub(1)
        .map_or("", |last| match text.char_indices().rev().nth(last) {
            Some((start, _)) => text.get(start..).unwrap_or(text),
            None => text,
        })
}

/// All lowercase, one capital in front, all capitals, or any other mixture.
fn capitals(text: &str) -> usize {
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

/// What the table of lemmas says: how often the corpus has one, up to seven, and whether
/// a dictionary lists it.
fn known(value: Option<u32>) -> (u32, bool) {
    let value = value.unwrap_or(0);
    (value & 7, value & 8 != 0)
}

/// The word to guess for.
pub struct Word<'a> {
    form: Cow<'a, str>,
    lowered: Cow<'a, str>,
    /// Twice its [`capitals`], and one more for a digit.
    shape: usize,
    opens: bool,
    /// What the dictionaries answer, and whether for the word as spelled.
    dictionary: Option<(&'a str, bool)>,
}

impl<'a> Word<'a> {
    pub fn new(
        form: &'a str,
        lowered: &'a str,
        opens: bool,
        dictionary: Option<(&'a str, bool)>,
    ) -> Self {
        let form = nfc(form);
        let digit = form.contains(|letter: char| letter.is_ascii_digit());
        Self {
            shape: capitals(&form)
                .saturating_mul(2)
                .saturating_add(usize::from(digit)),
            form,
            lowered: nfc(lowered),
            opens,
            dictionary,
        }
    }
}

/// A word with what [`Guesser::guess`] answered.
struct Remembered {
    hash: u64,
    form: Box<str>,
    lemma: Option<Box<str>>,
}

type Slot = Mutex<Option<Box<Remembered>>>;

enum Model {
    Letters(choice::Writer),
    Edits(edits::Edits),
}

/// A language's guesser, read from its file.
pub struct Guesser {
    model: Model,
    /// The last guesses; a word may be at the slot of its hash or next to it.
    recent: OnceLock<Box<[Slot]>>,
}

impl std::fmt::Debug for Guesser {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Guesser").finish_non_exhaustive()
    }
}

impl Guesser {
    /// Opens a file that a builder wrote; `None` when it is not one.
    pub fn open(bytes: Bytes, casing: Casing) -> Option<Self> {
        let model = if Sections::count(&bytes)? == edits::SECTIONS {
            Model::Edits(edits::Edits::open(bytes, casing)?)
        } else {
            Model::Letters(choice::Writer::open(bytes, casing)?)
        };
        Some(Self {
            model,
            recent: OnceLock::new(),
        })
    }

    /// The file it was read from.
    #[cfg(feature = "train")]
    pub fn file(&self) -> &[u8] {
        match &self.model {
            Model::Letters(writer) => writer.sections.file(),
            Model::Edits(edits) => edits.sections.file(),
        }
    }

    /// The best lemma for a word.
    pub fn best(&self, word: &Word<'_>) -> Option<String> {
        match &self.model {
            Model::Letters(writer) => writer.best(word),
            Model::Edits(edits) => edits.best(word),
        }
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
            let word = Word::new(form, lowered, opens, dictionary.map(|lemma| (lemma, false)));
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
}
