//! Streaming decoder for the inline `form NUL varint(cut) tail` codec.

use super::automaton::{footer, only, step};
use super::{Bytes, SEP};
use crate::sections::prefetch;

/// Decodes an LEB128 value from a byte slice for format regression tests.
#[cfg(any(kani, all(test, feature = "train")))]
pub(in crate::lexicon) fn decode_varint(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut value = 0_usize;
    let mut shift = 0_u32;
    for (position, &byte) in bytes.iter().enumerate() {
        if decode_group(&mut value, &mut shift, position, byte)? {
            return Some((value, position.saturating_add(1)));
        }
    }
    None
}

fn decode_group(value: &mut usize, shift: &mut u32, position: usize, byte: u8) -> Option<bool> {
    if *shift >= usize::BITS {
        return None;
    }
    let part = usize::from(byte & 0x7F);
    if part > (usize::MAX >> *shift) {
        return None;
    }
    *value |= part << *shift;
    if byte & 0x80 == 0 {
        // Only the shortest LEB128 spelling is part of the bundle format.
        return (position == 0 || part != 0).then_some(true);
    }
    *shift = shift.saturating_add(7);
    Some(false)
}

/// Room for a tail longer than the cut it replaces, so the buffer is sized once.
const TAIL_HEADROOM: usize = 8;

/// The bytes that a lemma may add to its form, more than any word needs: the nodes of a
/// crafted table go on for as long as the file, for every token of a text.
const LONGEST_TAIL: usize = 1 << 16;

/// A table of forms with their lemmas spelled out, one automaton.
///
/// Opening it reads the footer alone. Every read of a node is checked, so a damaged
/// file gives wrong lemmas or none.
pub struct InlineTable {
    bytes: Bytes,
    root: usize,
    keys: usize,
}

impl InlineTable {
    pub(in crate::lexicon) fn open(bytes: Bytes) -> Option<Self> {
        let (root, keys) = footer(&bytes)?;
        Some(Self { bytes, root, keys })
    }

    /// How many keys the file says it has.
    pub(in crate::lexicon) const fn len(&self) -> usize {
        self.keys
    }

    /// The lemma of a form.
    pub(in crate::lexicon) fn get(&self, form: &str) -> Option<String> {
        let mut lemma = None;
        self.get_block::<1>(&[form], |_, found| lemma = Some(found));
        lemma
    }

    /// Gives the lemmas of up to `N` forms that it holds. The forms take each step
    /// together, so that the processor waits for the nodes of all of them at once.
    #[allow(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        reason = "no count passes `N`"
    )]
    pub(in crate::lexicon) fn get_block<const N: usize>(
        &self,
        forms: &[&str],
        mut hit: impl FnMut(usize, String),
    ) {
        let bytes = &*self.bytes;
        // The node that a form has come to, its bytes yet to go, and its number.
        let mut walks = [(self.root, &[][..], 0); N];
        let mut count = 0;
        for (walk, (index, form)) in walks.iter_mut().zip(forms.iter().enumerate()) {
            *walk = (self.root, form.as_bytes(), index);
            count += 1;
        }
        let (mut payloads, mut ended) = ([(0, 0); N], 0);
        while count > 0 {
            let mut left = 0;
            for at in 0..count {
                let (node, rest, index) = walks[at];
                let (byte, rest) = match rest {
                    [byte, rest @ ..] => (*byte, Some(rest)),
                    [] => (SEP, None),
                };
                let Some(next) = step(bytes, node, byte) else {
                    continue;
                };
                if N > 1 {
                    prefetch(bytes, next);
                }
                // Most nodes with seven transitions or more go on in the line below.
                prefetch(bytes, next.wrapping_sub(64));
                if let Some(rest) = rest {
                    walks[left] = (next, rest, index);
                    // Behind a separator there are no forms.
                    left += usize::from(byte != SEP);
                } else {
                    payloads[ended] = (next, index);
                    ended += 1;
                }
            }
            count = left;
        }
        for &(node, index) in &payloads[..ended] {
            if let Some(lemma) = forms.get(index).and_then(|form| lemma(bytes, node, form)) {
                hit(index, lemma);
            }
        }
    }
}

/// Makes the lemma that the only path from a node gives for a form.
pub(super) fn lemma(bytes: &[u8], mut node: usize, form: &str) -> Option<String> {
    let mut next = || {
        let (input, target) = only(bytes, node)?;
        node = target;
        Some((input, target == 0))
    };
    let (mut cut, mut shift, mut position) = (0_usize, 0_u32, 0_usize);
    let mut ended;
    loop {
        let input;
        (input, ended) = next()?;
        if decode_group(&mut cut, &mut shift, position, input)? {
            break;
        }
        position = position.saturating_add(1);
    }
    let kept = form.len().checked_sub(cut)?;
    // The cut is a byte prefix (`яблоки`/`яблоко` share a lead byte), so the
    // head may end inside a character; validation starts at the last boundary.
    let mut proved = kept;
    while !form.is_char_boundary(proved) {
        proved = proved.checked_sub(1)?;
    }
    let mut lemma = Vec::with_capacity(form.len().saturating_add(TAIL_HEADROOM));
    lemma.extend_from_slice(form.as_bytes().get(..kept)?);
    while !ended {
        let input;
        (input, ended) = next()?;
        lemma.push(input);
        if lemma.len() > kept.saturating_add(LONGEST_TAIL) {
            return None;
        }
    }

    // Authenticated is not trusted: prove the tail (and the torn head bytes) UTF-8.
    std::str::from_utf8(lemma.get(proved..)?).ok()?;
    // SAFETY: everything below `proved` is `form` cut on a character boundary,
    // the rest was just validated, and valid text joined at a boundary to
    // valid text is valid text.
    Some(unsafe { String::from_utf8_unchecked(lemma) })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::{InlineTable, LONGEST_TAIL};
    use crate::lexicon::table::{Bytes, encode_key, encode_key_into};

    fn table(key: &[u8]) -> InlineTable {
        let mut builder = fst::raw::Builder::memory();
        builder
            .insert(key, 0)
            .expect("one key is sorted and unique");
        let bytes = builder.into_inner().expect("memory writer cannot fail");
        InlineTable::open(Bytes::Owned(bytes)).expect("fresh automaton opens")
    }

    #[test]
    fn decodes_a_multibyte_cut_and_long_tail() {
        let form = "a".repeat(130);
        let lemma = "словарный-хвост-длиннее-прежнего-reserve";
        let table = table(&encode_key(form.as_bytes(), lemma.as_bytes()));
        assert_eq!(table.get(&form).as_deref(), Some(lemma));
    }

    #[test]
    fn a_cut_inside_a_character_is_kept_when_the_tail_completes_it() {
        // The shared byte prefix ends between the two bytes of the last
        // letter, which is what the encoder writes for this pair.
        let table = table(&encode_key("яблоки".as_bytes(), "яблоко".as_bytes()));
        assert_eq!(table.get("яблоки").as_deref(), Some("яблоко"));
    }

    #[test]
    fn a_cut_landing_inside_a_character_is_a_miss() {
        // The head would end between the two bytes of `я`, so the lemma the
        // table spells is not text; a miss, never a panic or a torn string.
        assert_eq!(table(b"\xd1\x8f\0\x01!").get("я"), None);
    }

    #[test]
    fn a_tail_that_is_not_utf8_is_a_miss() {
        assert_eq!(table(b"cat\0\x03\xff").get("cat"), None);
    }

    #[test]
    fn a_lemma_with_an_endless_tail_is_a_miss() {
        let found = |length| {
            let tail = "s".repeat(length);
            table(&encode_key(b"cat", format!("cat{tail}").as_bytes()))
                .get("cat")
                .map(|lemma| lemma.len())
        };
        assert_eq!(found(LONGEST_TAIL), Some(3 + LONGEST_TAIL));
        assert_eq!(found(LONGEST_TAIL + 1), None);
    }

    /// What follows the form in a key is no part of a form, whatever a token holds.
    #[test]
    fn a_token_with_a_separator_is_a_miss() {
        // Long enough for a letter of the tail to be taken for a cut.
        let form = "s".repeat(200);
        let lemma = format!("{form}up");
        let key = encode_key(form.as_bytes(), lemma.as_bytes());
        let table = table(&key);
        for end in ["\0", "\0\0", "\0\0u", "\0\0up", "\0\0up\0"] {
            let token = format!("{form}{end}");
            assert_eq!(table.get(&token), None, "{end:?}");
            let mut found = Vec::new();
            table.get_block::<3>(&[&token, &form, &token], |at, lemma| {
                found.push((at, lemma));
            });
            assert_eq!(found, [(1, lemma.clone())], "{end:?}");
        }
    }

    #[test]
    fn reusable_encoder_is_byte_for_byte_identical() {
        let mut storage = b"old allocation".to_vec();
        for (form, lemma) in [
            ("cats", "cat"),
            ("unchanged", "unchanged"),
            ("a very long shared prefix", "a very long shared suffix"),
            ("слова", "слово"),
        ] {
            encode_key_into(form.as_bytes(), lemma.as_bytes(), &mut storage);
            assert_eq!(storage, encode_key(form.as_bytes(), lemma.as_bytes()));
        }
    }

    #[test]
    fn rejects_a_noncanonical_streamed_varint() {
        assert_eq!(table(b"cat\0\x81\x00tail").get("cat"), None);
    }
}
