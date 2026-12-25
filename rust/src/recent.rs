//! The words that a lexicon has answered last.
//!
//! Most words of a text return, and one look here stands for the walks through
//! the tables and for a guess.

use std::borrow::Cow;
use std::cell::Cell;
use std::ops::Range;
use std::sync::{Mutex, MutexGuard};

use crate::neighbours::Beside;
use crate::probe::Source;
use crate::sections::{mix, short};

/// How many pairs of words are kept, at first and when a long text has replaced
/// many. A short text does better with few, which stay in the nearest cache.
const KEPT: Range<usize> = 1 << 8..1 << 14;
/// The bytes of the longest word that is kept, or the letters of one whose script
/// takes more than a byte for each.
const LONGEST: usize = 16;
/// How many tokens a small corpus table answers better itself: so few words return
/// that to keep them costs more than to find them again.
const EARLY: usize = 1 << 10;
/// How many bytes there are, for each pair of words, for lemmas that are in no table:
/// as many again for those that the next ones will displace.
const MADE: usize = 8;
/// How many bytes such lemmas may take in all once their words have returned.
const SETTLED: usize = 1 << 19;
/// How many threads can use the kept words of a lexicon at the same time.
const THREADS: usize = 32;
/// A batch of so many tokens looks for a memory that no other thread uses now.
const LONG: usize = 1 << 7;
/// How many tokens a thread answers without the kept words after it has met another
/// one at them. To hand them to and fro takes longer than to ask the tables.
const APART: usize = 1 << 12;

/// The places of a word that the corpus table holds as it stands: all of them, and
/// under all options that have this table asked first.
pub const EVERY: u8 = u8::MAX;
const _: () = assert!(
    Source::from_code(EVERY >> 4).is_none(),
    "an answer of this source would hold for all places"
);

/// What a lexicon says of a word beside its lemma.
#[derive(Debug, Clone, Copy)]
pub struct Known {
    /// The places, one of the lower four bits each, where the word has this lemma, and
    /// in the upper four its source. Or else [`EVERY`].
    pub places: u8,
    /// The number of a word that the neighbours decide on, or [`PLAIN`], or
    /// [`UNASKED`].
    pub form: u32,
    /// The word as its neighbours know it, zero while none has [asked](Held::tell).
    pub beside: Beside,
}

impl Known {
    /// An answer for one of the places, or for none.
    pub const fn at(source: Source, place: u8) -> u8 {
        source.code() << 4 | place
    }

    pub fn source(places: u8) -> Source {
        Source::from_code(places >> 4).unwrap_or(Source::Exact)
    }
}

/// Number of a word that the neighbours do not decide on.
pub const PLAIN: u32 = u32::MAX;
/// Number of a word of which nobody knows yet whether they do.
pub const UNASKED: u32 = PLAIN - 1;

/// A word as numbers: its bytes or, when they are too many, the lowest byte of
/// each letter; padded with zeros.
// Packed for a slot of 32 bytes.
#[derive(Clone, Copy, Eq)]
#[repr(C, packed(2))]
pub struct Key {
    text: [u64; 2],
    /// How many bytes or letters; and the byte that the letters have above the
    /// lowest one, zero for a text of bytes.
    kind: [u8; 2],
}

impl PartialEq for Key {
    /// Half by half: a processor that has just written the halves waits long before
    /// it can read both as one.
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        let ([first, last], [other_first, other_last]) = (self.text, other.text);
        (first ^ other_first) | (last ^ other_last) == 0 && self.kind == other.kind
    }
}

impl Key {
    /// `None` for a word too long to be kept.
    #[inline]
    #[allow(clippy::arithmetic_side_effects)]
    pub fn of(word: &str) -> Option<Self> {
        let bytes = word.as_bytes();
        let text = match (bytes.first_chunk(), bytes.last_chunk()) {
            (Some(&first), Some(&last)) => {
                let Some(free) = LONGEST.checked_sub(bytes.len()) else {
                    return Self::by_letter(word);
                };
                // The last eight bytes without those that the first eight hold.
                let rest = u64::from_le_bytes(last).checked_shr(8 * u32::try_from(free).ok()?);
                [u64::from_le_bytes(first), rest.unwrap_or(0)]
            }
            _ => [short(bytes), 0],
        };
        Some(Self {
            text,
            kind: [u8::try_from(bytes.len()).ok()?, 0],
        })
    }

    #[inline(never)]
    fn by_letter(word: &str) -> Option<Self> {
        let [_, script, ..] = u32::from(word.chars().next()?).to_le_bytes();
        let mut text = [0; LONGEST];
        let mut free = text.iter_mut();
        for letter in word.chars() {
            let [byte, high, 0, 0] = u32::from(letter).to_le_bytes() else {
                return None;
            };
            if high != script || script == 0 {
                return None;
            }
            *free.next()? = byte;
        }
        let length = LONGEST.checked_sub(free.len())?;
        Some(Self {
            text: [text.first_chunk(), text.last_chunk()]
                .map(|half| half.map_or(0, |half| u64::from_le_bytes(*half))),
            kind: [u8::try_from(length).ok()?, script],
        })
    }

    #[inline]
    #[allow(clippy::cast_possible_truncation)]
    const fn place(self, pairs: usize) -> usize {
        let [first, last] = self.text;
        (mix(first, last) >> 40) as usize & pairs.wrapping_sub(1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Slot {
    key: Key,
    places: u8,
    lemma_length: u8,
    form: u32,
    /// The address of the lemma's text or its place among the [`Passing`] ones, those
    /// from [`PASSING`] on. Zero for the word itself.
    lemma: u64,
}

const PASSING: u64 = 1 << 63;

impl Slot {
    /// The lemma at an address.
    ///
    /// # Safety
    ///
    /// The text whose address [`Held::keep`] or [`Held::settle`] has taken must live for `'t`.
    #[inline]
    unsafe fn lasting<'t>(&self) -> &'t str {
        #[allow(
            clippy::cast_possible_truncation,
            reason = "it was an address of this machine"
        )]
        let address = std::ptr::with_exposed_provenance(self.lemma as usize);
        // SAFETY: the caller answers for the text, and these are its address and length.
        unsafe {
            let bytes = std::slice::from_raw_parts(address, self.lemma_length.into());
            std::str::from_utf8_unchecked(bytes)
        }
    }
}

const FREE: Slot = Slot {
    // No word is this long.
    key: Key {
        text: [0; 2],
        kind: [u8::MAX; 2],
    },
    places: 0,
    lemma_length: 0,
    form: PLAIN,
    lemma: 0,
};

/// The two words last kept at a place, the later one first. They share a line of
/// the cache.
#[derive(Clone, Copy)]
#[repr(align(64))]
struct Pair([Slot; 2]);

impl Pair {
    fn keep(&mut self, mut slot: Slot, others: &mut [Beside; 2], beside: Beside) {
        let Self([first, second]) = self;
        let returns = first.key == slot.key;
        // All is read before anything is written, see `Key::eq`.
        let before = if returns { *first } else { *second };
        let places = slot.places;
        if (Slot { places, ..before }) == slot && before.places >> 4 == places >> 4 {
            slot.places |= before.places;
        }
        if !returns {
            *second = *first;
            others.reverse();
        }
        *first = slot;
        let [other, _] = others;
        *other = beside;
    }
}

/// The lemmas made last, one after the other. An answer whose text is gone is no answer.
#[derive(Default)]
struct Passing {
    /// The later half and the earlier one, each with the place of its first byte among
    /// all that there have been.
    halves: [(u64, String); 2],
}

impl Passing {
    /// Adds a text and gives its place. A new half gets `room`.
    fn add(&mut self, text: &str, room: usize) -> u64 {
        let [(_, later), _] = &self.halves;
        if later.capacity().saturating_sub(later.len()) < text.len() {
            self.halves.reverse();
            let [(begin, later), (before, earlier)] = &mut self.halves;
            *begin = before.saturating_add(earlier.len() as u64);
            later.clear();
            later.reserve_exact(room);
        }
        let [(begin, later), _] = &mut self.halves;
        let place = begin.saturating_add(later.len() as u64);
        later.push_str(text);
        place
    }

    const fn is_late(&self, place: u64) -> bool {
        let [(begin, _), _] = &self.halves;
        place >= *begin
    }

    fn get(&self, place: u64, length: u8) -> Option<&str> {
        self.halves.iter().find_map(|(begin, half)| {
            let start = usize::try_from(place.checked_sub(*begin)?).ok()?;
            half.get(start..start.checked_add(length.into())?)
        })
    }
}

/// The lemmas in no table whose words have returned. A caller may borrow them for as
/// long as the lexicon, so none is ever moved or dropped.
#[derive(Default)]
struct Settled {
    parts: Vec<String>,
    room: usize,
}

impl Settled {
    /// Adds a text while there is room for more of them.
    fn add(&mut self, text: &str) -> Option<&str> {
        let free = |part: &String| part.capacity().saturating_sub(part.len());
        if self.parts.last().map_or(0, free) < text.len() {
            // As much again as there is.
            let more = self.room.max(1 << 12);
            self.room = Some(self.room.saturating_add(more)).filter(|room| *room <= SETTLED)?;
            self.parts.push(String::with_capacity(more));
        }
        let part = self.parts.last_mut()?;
        let start = part.len();
        part.push_str(text);
        part.get(start..)
    }
}

#[derive(Default)]
struct Slots {
    pairs: Vec<Pair>,
    /// What the neighbours know of the words in the pairs, once any [is told](Held::tell).
    beside: Vec<[Beside; 2]>,
    /// Words kept since the pairs were last multiplied.
    kept: usize,
    /// The tokens counted by [`Held::are_early`].
    tokens: usize,
    passing: Passing,
    settled: Settled,
}

impl Slots {
    /// Multiplies the pairs after many words have been kept. The first size is for texts
    /// of a few hundred.
    #[inline]
    fn grow(&mut self) {
        let count = self.pairs.len();
        let room = count.saturating_mul(if count == KEPT.start { 1 } else { 2 });
        if count < KEPT.start || count < KEPT.end && self.kept > room {
            self.multiply();
        }
    }

    #[cold]
    fn multiply(&mut self) {
        let more = self.pairs.len().saturating_mul(4).max(KEPT.start);
        let before = std::mem::replace(&mut self.pairs, vec![Pair([FREE; 2]); more]);
        let beside = std::mem::take(&mut self.beside);
        if !beside.is_empty() {
            self.beside = vec![[Beside::default(); 2]; more];
        }
        let beside = beside.into_iter().flatten();
        let beside = beside.chain(std::iter::repeat(Beside::default()));
        let slots = before.into_iter().flat_map(|pair| pair.0);
        for (slot, beside) in slots.zip(beside) {
            if slot.places != 0 {
                self.put(slot, beside);
            }
        }
        self.kept = 0;
    }

    /// Adds a lemma that is in no table to the passing ones, unless the word has it there
    /// or among the settled ones already.
    fn pass(&mut self, key: Key, lemma: &str) -> u64 {
        let place = key.place(self.pairs.len());
        let pair = self.pairs.get(place).map_or(&[][..], |Pair(pair)| pair);
        let mut slots = pair.iter().filter(|slot| slot.key == key);
        if let Some(slot) = slots.find(|slot| self.text(slot) == Some(lemma)) {
            return slot.lemma;
        }
        let room = self.pairs.len().saturating_mul(MADE);
        PASSING | self.passing.add(lemma, room)
    }

    /// The text of a lemma that is another than its word.
    fn text(&self, slot: &Slot) -> Option<&str> {
        match slot.lemma {
            0 => None,
            place if place >= PASSING => self.passing.get(place ^ PASSING, slot.lemma_length),
            // SAFETY: a kept text lives longer than these words.
            _ => Some(unsafe { slot.lasting() }),
        }
    }

    fn put(&mut self, slot: Slot, beside: Beside) {
        let place = slot.key.place(self.pairs.len());
        if let Some(pair) = self.pairs.get_mut(place) {
            let mut untold = [Beside::default(); 2];
            let others = self.beside.get_mut(place).unwrap_or(&mut untold);
            pair.keep(slot, others, beside);
        }
    }
}

/// The kept words: a memory for each thread that asks at the same time as others.
#[derive(Default)]
pub struct Recent(Box<[Memory; THREADS]>);

/// Two lines of the cache away from the next one, which another thread uses.
#[derive(Default)]
#[repr(align(128))]
struct Memory(Mutex<Slots>);

impl std::fmt::Debug for Recent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Recent").finish_non_exhaustive()
    }
}

/// What a thread knows of the lexicon that it asked last.
#[derive(Default, Clone, Copy)]
struct Last {
    /// The address of its [`Recent`] words.
    owner: usize,
    /// The number of the memory that the thread used.
    number: usize,
    /// For how many tokens the thread does without any.
    without: usize,
}

thread_local! {
    static LAST: Cell<Last> = Cell::default();
}

impl Recent {
    /// The words of the memory that this thread used last. If another one uses it now, a
    /// long batch gets the first that is free, so that there are no more of them than
    /// threads that ask at once. The others go on without for a while and then try the next.
    pub fn hold(&self, tokens: usize) -> Option<Held<'_>> {
        let mut last = LAST.get();
        let owner = std::ptr::from_ref(self).addr();
        if last.owner != owner {
            last = Last {
                owner,
                ..Last::default()
            };
        }
        if last.without > 0 {
            last.without = last.without.saturating_sub(tokens);
            LAST.set(last);
            return None;
        }
        // One stays locked if another thread had it when the process forked.
        let free = |number: usize| Some((number, self.0.get(number)?.0.try_lock().ok()?));
        let others = if tokens < LONG { 0..0 } else { 0..THREADS };
        let found = free(last.number).or_else(|| others.into_iter().find_map(free));
        (last.number, last.without) = match found {
            Some((number, _)) => (number, 0),
            None => (last.number.wrapping_add(1) % THREADS, APART),
        };
        LAST.set(last);
        let (_, mut slots) = found?;
        slots.grow();
        Some(Held(slots))
    }
}

/// The kept words of a lexicon that is borrowed for `'a`.
pub struct Held<'a>(MutexGuard<'a, Slots>);

impl<'a> Held<'a> {
    /// Counts the tokens of a batch, and tells whether it is one of the first.
    pub fn are_early(&mut self, tokens: usize) -> bool {
        let before = self.0.tokens;
        self.0.tokens = before.saturating_add(tokens);
        before < EARLY
    }

    /// The lemma of a word, `None` for one that is its own, and what else is known of it.
    #[inline]
    pub fn get(&mut self, key: Key) -> Option<(Option<Cow<'a, str>>, Known)> {
        let Slots { pairs, beside, .. } = &*self.0;
        let place = key.place(pairs.len());
        let mut slots = pairs.get(place)?.0.iter().enumerate();
        let (which, slot) = slots.find(|(_, slot)| slot.key == key)?;
        let beside = beside.get(place).and_then(|told| told.get(which));
        let known = Known {
            places: slot.places,
            form: slot.form,
            beside: beside.copied().unwrap_or_default(),
        };
        let lemma = match slot.lemma {
            0 => None,
            address if address < PASSING => {
                // SAFETY: a kept text lives as long as the owner of these words, which
                // `'a` does not outlive.
                Some(Cow::Borrowed(unsafe { slot.lasting() }))
            }
            _ => Some(self.settle(place, which)?),
        };
        Some((lemma, known))
    }

    /// The passing lemma of a word that has returned. It settles, so that callers borrow it
    /// from now on, or where there is no more room stays among the last ones.
    #[cold]
    fn settle(&mut self, place: usize, which: usize) -> Option<Cow<'a, str>> {
        let Slots {
            pairs,
            passing,
            settled,
            ..
        } = &mut *self.0;
        let room = pairs.len().saturating_mul(MADE);
        let Pair(slots) = pairs.get_mut(place)?;
        let slot = slots.get_mut(which)?;
        let text = passing.get(slot.lemma ^ PASSING, slot.lemma_length)?;
        if let Some(address) = settled.add(text).and_then(address) {
            slot.lemma = address;
            // SAFETY: a settled text is not changed, moved or dropped while the owner of
            // these words lives, which `'a` does not outlive.
            return Some(Cow::Borrowed(unsafe { slot.lasting() }));
        }
        let text = text.to_owned();
        if !passing.is_late(slot.lemma ^ PASSING) {
            slot.lemma = PASSING | passing.add(&text, room);
        }
        Some(Cow::Owned(text))
    }

    /// Adds what the neighbours know of a word, if it is still kept.
    pub fn tell(&mut self, key: Key, known: Beside) {
        let Slots { pairs, beside, .. } = &mut *self.0;
        beside.resize(pairs.len(), [Beside::default(); 2]);
        let place = key.place(pairs.len());
        if let (Some(Pair(pair)), Some(beside)) = (pairs.get(place), beside.get_mut(place)) {
            for (slot, beside) in pair.iter().zip(beside) {
                if slot.key == key {
                    *beside = known;
                }
            }
        }
    }

    /// Keeps a word in place of another. `None` stands for a word that is its own lemma.
    ///
    /// # Safety
    ///
    /// A borrowed lemma must be a text of the lexicon that these words belong to: one that
    /// lives, in its place and unchanged, as long as they do.
    #[inline]
    pub unsafe fn keep(&mut self, key: Key, lemma: Option<&Cow<'a, str>>, known: Known) {
        let Ok(lemma_length) = u8::try_from(lemma.map_or(0, |lemma| lemma.len())) else {
            return;
        };
        let lemma = match lemma {
            None => 0,
            Some(Cow::Owned(lemma)) => self.0.pass(key, lemma),
            Some(Cow::Borrowed(lemma)) => {
                let Some(address) = address(lemma) else {
                    return;
                };
                address
            }
        };
        self.0.kept = self.0.kept.saturating_add(1);
        let slot = Slot {
            key,
            places: known.places,
            lemma_length,
            form: known.form,
            lemma,
        };
        self.0.put(slot, known.beside);
    }
}

/// The address of a text, unless it could be taken for a place among the passing ones.
fn address(text: &str) -> Option<u64> {
    let address = text.as_ptr().expose_provenance() as u64;
    (address < PASSING).then_some(address)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::usual_tags::Tag;

    fn keep(held: &mut Held<'static>, word: &str, lemma: impl Into<Cow<'static, str>>, form: u32) {
        let known = Known {
            places: if form == PLAIN { 1 } else { EVERY },
            form,
            beside: Beside::default(),
        };
        let key = Key::of(word).unwrap();
        // SAFETY: a borrowed lemma lives for ever.
        unsafe { held.keep(key, Some(&lemma.into()), known) };
        held.tell(key, Beside::of(word, 7, Tag::EDGE));
    }

    fn get(held: &mut Held<'static>, word: &str) -> Option<(Option<Cow<'static, str>>, u8, u32)> {
        let (lemma, known) = held.get(Key::of(word)?)?;
        assert_eq!(known.beside, Beside::of(word, 7, Tag::EDGE));
        Some((lemma, known.places, known.form))
    }

    #[test]
    fn a_key_tells_words_apart_and_refuses_long_ones() {
        let long = "aaaaaaaaaaaaaaaab";
        let mut words: Vec<_> = (0..=LONGEST).map(|end| long[..end].to_owned()).collect();
        words.extend(
            words
                .clone()
                .iter()
                .filter_map(|word| {
                    let shorter = word.get(1..)?;
                    Some([
                        format!("{shorter}b"),
                        format!("b{shorter}"),
                        format!("{shorter}\0"),
                    ])
                })
                .flatten(),
        );
        // By letter from nine letters on, which other scripts share the bytes of.
        for word in words.clone() {
            for (first, null) in [('\u{430}', '\u{400}'), ('\u{530}', '\u{500}')] {
                let other = |letter| match letter {
                    '\0' => null,
                    letter => char::from_u32(u32::from(first) + u32::from(letter) - 97).unwrap(),
                };
                words.push(word.chars().map(other).collect());
            }
        }
        words.sort();
        words.dedup();
        for (index, word) in words.iter().enumerate() {
            for (other, another) in words.iter().enumerate() {
                assert_eq!(
                    Key::of(word).unwrap() == Key::of(another).unwrap(),
                    index == other,
                    "{word:?} {another:?}"
                );
            }
        }
        let mixed = "\u{430}\u{430}\u{430}\u{430}\u{430}\u{430}\u{430}\u{430}-";
        let far = "\u{10348}".repeat(5);
        for word in [
            long,
            &"\u{e9}".repeat(9),
            &"\u{430}".repeat(17),
            mixed,
            &far,
        ] {
            assert!(Key::of(word).is_none(), "{word}");
        }
        assert_eq!(size_of::<Pair>(), 64);
    }

    #[test]
    fn kept_words_answer_after_their_slots_are_multiplied() {
        let recent: &'static Recent = Box::leak(Box::default());
        let mut held = recent.hold(LONG).unwrap();
        assert_eq!(get(&mut held, ""), None);
        for _ in 0..KEPT.start * 5 {
            keep(&mut held, "mice", "mouse", 7);
        }
        keep(&mut held, "", "", PLAIN);
        assert_eq!(held.0.pairs.len(), KEPT.start);
        drop(held);
        let mut held = recent.hold(LONG).unwrap();
        assert_eq!(held.0.pairs.len(), KEPT.start * 4);
        let mouse = Some((Some("mouse".into()), EVERY, 7));
        assert_eq!(get(&mut held, "mice"), mouse);
        assert_eq!(get(&mut held, ""), Some((Some("".into()), 1, PLAIN)));
        assert_eq!(get(&mut held, "mouse"), None);
    }

    #[test]
    fn a_made_lemma_settles_when_its_word_returns_and_never_becomes_another() {
        let recent: &'static Recent = Box::leak(Box::default());
        let lemma = |number: usize| format!("a lemma made for word {number}");
        let (mut settled, mut owned) = (Vec::new(), 0);
        for number in 0..100_000 {
            let mut held = recent.hold(LONG).unwrap();
            // At another place of a sentence it has had another one.
            keep(&mut held, &number.to_string(), lemma(number + 1), PLAIN);
            keep(&mut held, &number.to_string(), lemma(number), PLAIN);
            // One returns at once and once more, the others after some and after many, when
            // the later half of the passing texts is nearly full.
            let earlier = [300, 3000].map(|back| number.saturating_sub(back));
            for number in [number, number].into_iter().chain(earlier) {
                match get(&mut held, &number.to_string()) {
                    Some((Some(Cow::Borrowed(text)), ..)) => settled.push((number, text)),
                    Some((Some(Cow::Owned(text)), ..)) => {
                        assert_eq!(text, lemma(number));
                        owned += 1;
                    }
                    known => assert_eq!(known, None),
                }
            }
        }
        assert!(owned > 150_000 && settled.len() > 50_000, "{owned}");
        assert!(settled.iter().all(|(number, text)| *text == lemma(*number)));
        // The word that returned at once has been given the same text twice.
        let [(_, first), (_, again), ..] = settled[..] else {
            unreachable!()
        };
        assert_eq!(first.as_ptr(), again.as_ptr());
        let held = recent.hold(LONG).unwrap();
        let Slots {
            pairs,
            passing,
            settled,
            ..
        } = &*held.0;
        let room = |texts: &[&String]| texts.iter().map(|text| text.capacity()).sum::<usize>();
        let [(_, later), (_, earlier)] = &passing.halves;
        assert_eq!(room(&[later, earlier]), 2 * MADE * pairs.len());
        assert_eq!(room(&settled.parts.iter().collect::<Vec<_>>()), SETTLED);
    }

    #[test]
    fn a_lemma_too_long_to_be_kept_takes_no_room() {
        let recent: &'static Recent = Box::leak(Box::default());
        let mut held = recent.hold(LONG).unwrap();
        for length in [255, 256] {
            keep(&mut held, "word", "a".repeat(length), PLAIN);
            let (lemma, ..) = get(&mut held, "word").unwrap();
            assert_eq!(lemma.unwrap().len(), 255);
            assert_eq!(held.0.passing.halves[0].1.len(), 255);
        }
    }

    #[test]
    fn threads_that_meet_get_words_of_their_own() {
        let recent = Recent::default();
        let number = |held: &Option<Held<'_>>| held.as_ref().map(|held| held.0.tokens);
        let take = |number| {
            let mut held = recent.hold(LONG).unwrap();
            assert_eq!(std::mem::replace(&mut held.0.tokens, number), 0);
            held
        };
        let all: Vec<_> = (0..THREADS).map(take).collect();
        assert!(recent.hold(LONG).is_none());
        drop(all);
        // For a while it does without, then it goes on with the next one.
        assert!(recent.hold(APART).is_none());
        let first = recent.hold(1);
        assert_eq!(number(&first), Some(0));
        // A single word does not look for another one, and a batch takes the first.
        assert!(recent.hold(1).is_none());
        assert!(recent.hold(APART).is_none());
        let second = recent.hold(1);
        assert_eq!(number(&second), Some(1));
        drop(first);
        drop(second);
        assert_eq!(number(&recent.hold(LONG)), Some(1));
        // It begins with the first one of another lexicon.
        let other = Recent::default();
        other.0.first().unwrap().0.lock().unwrap().tokens = 7;
        assert_eq!(number(&other.hold(1)), Some(7));
    }
}
