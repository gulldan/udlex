//! Files of numbered byte sections, and the hash tables that find a row in one.
//!
//! The guesser and the context model are such files. A hash table maps a 64-bit
//! hash to a `u32`; of the key it keeps only the upper half of the hash.

use crate::lexicon::Bytes;

mod packed;

#[cfg(feature = "train")]
pub use packed::pack;
pub use packed::{Packed, Run};

const MAGIC: [u8; 8] = *b"udlexS1\n";

/// Bytes of one slot: the tag, zero when the slot is free, and the value.
const SLOT: usize = 8;

/// Folds one number into a hash. Files on disk rely on it never changing.
pub const fn mix(state: u64, value: u64) -> u64 {
    let mixed = (state.rotate_left(5) ^ value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    mixed ^ (mixed >> 29)
}

/// Hashes text for one of the uses that `seed` tells apart.
pub fn hash(seed: u64, text: &str) -> u64 {
    let mut state = seed;
    let (chunks, rest) = text.as_bytes().as_chunks::<8>();
    for &chunk in chunks {
        state = mix(state, u64::from_le_bytes(chunk));
    }
    let word = match text.as_bytes().last_chunk::<8>() {
        // The shift drops the bytes that the last chunk has given already.
        Some(&last) if !rest.is_empty() => {
            u64::from_le_bytes(last) >> SLOT.saturating_sub(rest.len()).saturating_mul(8)
        }
        _ => short(rest),
    };
    mix(mix(state, word), text.len() as u64)
}

/// Fewer than eight bytes as a number, the first one lowest. Their count is hard
/// to foresee, so none of the steps depends on it alone.
pub fn short(bytes: &[u8]) -> u64 {
    let shift = |at: usize| at.saturating_mul(8);
    match (bytes.first_chunk::<4>(), bytes.last_chunk::<4>()) {
        (Some(&first), Some(&last)) => {
            let last = u64::from(u32::from_le_bytes(last));
            u64::from(u32::from_le_bytes(first)) | last << shift(bytes.len().saturating_sub(4))
        }
        _ => [0, bytes.len() / 2, bytes.len().saturating_sub(1)]
            .into_iter()
            .fold(0, |word, at| {
                word | u64::from(bytes.get(at).copied().unwrap_or(0)) << shift(at)
            }),
    }
}

const fn tag(hash: u64) -> u32 {
    // Zero marks a free slot.
    (hash >> 32) as u32 | 1
}

/// Asks the processor for the bytes at `offset` ahead of their use.
#[inline]
pub fn prefetch(bytes: &[u8], offset: usize) {
    if let Some(byte) = bytes.get(offset) {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: a hint, which reads nothing and never faults.
        unsafe {
            std::arch::x86_64::_mm_prefetch::<{ std::arch::x86_64::_MM_HINT_T0 }>(
                std::ptr::from_ref(byte).cast(),
            );
        }
        #[cfg(target_arch = "aarch64")]
        // SAFETY: as above.
        unsafe {
            std::arch::asm!(
                "prfm pldl1keep, [{}]",
                in(reg) std::ptr::from_ref(byte),
                options(readonly, nostack, preserves_flags)
            );
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        let _ = byte;
    }
}

/// [`prefetch`] for the slot where [`find`] starts to look for a hash.
#[inline]
#[allow(clippy::cast_possible_truncation)]
pub fn prefetch_slot(slots: &[u8], hash: u64) {
    let last = (slots.len() / SLOT).wrapping_sub(1);
    prefetch(slots, (hash as usize & last).wrapping_mul(SLOT));
}

/// Looks a hash up in a table that [`hash_table`] wrote.
pub fn find(slots: &[u8], hash: u64) -> Option<u32> {
    let (slots, _) = slots.as_chunks::<SLOT>();
    let last = slots.len().checked_sub(1)?;
    #[expect(clippy::cast_possible_truncation, reason = "only the low bits matter")]
    let mut index = hash as usize & last;
    // A damaged table without a free slot must not hold the reader forever.
    for _ in slots {
        let mut slot = Row(slots.get(index)?);
        let (found, value) = (slot.number()?, slot.number()?);
        if found == tag(hash) {
            return Some(value);
        }
        if found == 0 {
            return None;
        }
        index = index.wrapping_add(1) & last;
    }
    None
}

/// Lays out a hash table with a quarter of its slots free.
#[cfg(feature = "train")]
pub fn hash_table(rows: &mut [(u64, u32)]) -> Vec<u8> {
    if rows.is_empty() {
        return Vec::new();
    }
    // The layout must not depend on the order the caller met the keys in.
    rows.sort_unstable();
    let count = rows
        .len()
        .saturating_mul(4)
        .div_ceil(3)
        .saturating_add(1)
        .next_power_of_two();
    let last = count.saturating_sub(1);
    let mut slots = vec![(0_u32, 0_u32); count];
    for &(hash, value) in &*rows {
        #[expect(clippy::cast_possible_truncation, reason = "only the low bits matter")]
        let start = hash as usize;
        let free = (0..count)
            .map(|step| start.wrapping_add(step) & last)
            .find(|&index| slots.get(index).is_some_and(|slot| slot.0 == 0));
        if let Some(slot) = free.and_then(|index| slots.get_mut(index)) {
            *slot = (tag(hash), value);
        }
    }
    slots
        .iter()
        .flat_map(|(tag, value)| [tag.to_le_bytes(), value.to_le_bytes()])
        .flatten()
        .collect()
}

/// The fields of one row, read in turn; `None` past the end of the section.
#[derive(Clone, Copy)]
pub struct Row<'a>(&'a [u8]);

impl<'a> Row<'a> {
    pub fn at(section: &'a [u8], offset: usize) -> Option<Self> {
        section.get(offset..).map(Self)
    }

    /// The row a hash table points at.
    pub fn find(slots: &[u8], section: &'a [u8], hash: u64) -> Option<Self> {
        Self::at(section, find(slots, hash)? as usize)
    }

    #[inline]
    pub fn number(&mut self) -> Option<u32> {
        let (field, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_le_bytes(*field))
    }

    /// A number with seven bits in each byte, and the eighth in all but the last.
    pub fn short(&mut self) -> Option<u32> {
        let mut number = 0;
        for shift in (0..u32::BITS).step_by(7) {
            let (&byte, rest) = self.0.split_first()?;
            self.0 = rest;
            number |= u32::from(byte & 0x7F) << shift;
            if byte < 0x80 {
                return Some(number);
            }
        }
        None
    }

    pub fn float(&mut self) -> Option<f32> {
        self.number().map(f32::from_bits)
    }

    pub fn bytes(&mut self, length: usize) -> Option<&'a [u8]> {
        let (field, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(field)
    }

    /// Text stored after its length.
    pub fn text(&mut self) -> Option<&'a str> {
        let length = self.number()? as usize;
        std::str::from_utf8(self.bytes(length)?).ok()
    }
}

/// Appends a section's text after its length, as [`Row::text`] reads it.
#[cfg(feature = "train")]
pub fn put_text(section: &mut Vec<u8>, text: &str) {
    put_number(section, text.len());
    section.extend_from_slice(text.as_bytes());
}

/// Appends a number, as [`Row::number`] reads it.
#[cfg(feature = "train")]
pub fn put_number(section: &mut Vec<u8>, number: usize) {
    section.extend_from_slice(&offset(number).to_le_bytes());
}

/// Appends a number, as [`Row::short`] reads it.
#[cfg(feature = "train")]
#[allow(clippy::cast_possible_truncation, reason = "only the low bits matter")]
pub fn put_short(section: &mut Vec<u8>, number: usize) {
    let mut rest = offset(number);
    while rest > 0x7F {
        section.push(rest as u8 | 0x80);
        rest >>= 7;
    }
    section.push(rest as u8);
}

/// A length or a position as a file stores it. No section comes near 4 GB, and
/// one that did would read as damaged, not as another row.
#[cfg(feature = "train")]
pub fn offset(position: usize) -> u32 {
    u32::try_from(position).unwrap_or(u32::MAX)
}

/// One file, split into its sections.
pub struct Sections {
    bytes: Bytes,
    ranges: Vec<std::ops::Range<usize>>,
}

impl Sections {
    /// How many sections a file says it holds.
    pub fn count(bytes: &[u8]) -> Option<usize> {
        Some(Row::at(bytes, MAGIC.len())?.number()? as usize)
    }

    /// Splits a file; `None` unless it holds exactly `count` sections.
    pub fn open(bytes: Bytes, count: usize) -> Option<Self> {
        let mut header = Row::at(&bytes, 0)?;
        if header.bytes(MAGIC.len())? != MAGIC.as_slice() || header.number()? as usize != count {
            return None;
        }
        let mut start = MAGIC
            .len()
            .checked_add(count.checked_add(1)?.checked_mul(4)?)?;
        let mut ranges = Vec::with_capacity(count);
        for _ in 0..count {
            let end = start.checked_add(header.number()? as usize)?;
            ranges.push(start..end);
            start = end;
        }
        (start == bytes.len()).then_some(Self { bytes, ranges })
    }

    /// The whole file.
    pub fn file(&self) -> &[u8] {
        &self.bytes
    }

    pub fn get(&self, number: usize) -> &[u8] {
        self.ranges
            .get(number)
            .and_then(|range| self.bytes.get(range.clone()))
            .unwrap_or_default()
    }

    /// The table that [`pack`] wrote into a section.
    pub fn packed(&self, number: usize) -> Option<Packed> {
        Packed::open(&self.bytes, self.ranges.get(number)?.clone())
    }
}

/// Joins sections into the file that [`Sections::open`] reads.
#[cfg(feature = "train")]
pub fn join(sections: &[&[u8]]) -> Vec<u8> {
    let mut file = MAGIC.to_vec();
    put_number(&mut file, sections.len());
    for section in sections {
        put_number(&mut file, section.len());
    }
    for section in sections {
        file.extend_from_slice(section);
    }
    file
}

#[cfg(all(test, feature = "train"))]
#[allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    #[test]
    fn a_few_bytes_are_one_number() {
        for count in 0..8 {
            let bytes: Vec<u8> = (0xF1..).take(count).collect();
            let mut padded = [0; 8];
            padded
                .iter_mut()
                .zip(&bytes)
                .for_each(|(to, &from)| *to = from);
            assert_eq!(short(&bytes), u64::from_le_bytes(padded));
        }
    }

    #[test]
    fn a_hash_table_answers_for_every_key_and_for_no_other() {
        for count in [1_u32, 2, 3, 100, 1000] {
            let key = |number: u32| hash(1, &format!("слово{number}"));
            let mut rows: Vec<(u64, u32)> =
                (0..count).map(|number| (key(number), number)).collect();
            let table = hash_table(&mut rows);
            assert!((0..count).all(|number| find(&table, key(number)) == Some(number)));
            assert!((count..count + 1000).all(|number| find(&table, key(number)).is_none()));
        }
        assert_eq!(find(&hash_table(&mut []), 7), None);
    }

    #[test]
    fn a_table_without_a_free_slot_ends_the_search() {
        let full = [[9_u8; 8]; 4].concat();
        assert_eq!(find(&full, 0), None);
    }

    #[test]
    fn hashes_on_disk_stay_what_they_were() {
        assert_eq!(hash(1, ""), 0x97e6_fc95_732e_afd6);
        assert_eq!(hash(2, "котами"), 0xb079_f8fe_7dd1_a158);
    }

    #[test]
    fn sections_come_back_and_damage_is_refused() {
        let file = join(&[b"one", b"", b"three"]);
        let open = |bytes: &[u8], count| Sections::open(Bytes::Owned(bytes.to_vec()), count);
        let sections = open(&file, 3).unwrap();
        assert_eq!(sections.get(0), b"one");
        assert_eq!(sections.get(1), b"");
        assert_eq!(sections.get(2), b"three");
        assert_eq!(sections.get(3), b"");
        assert!(open(&file, 2).is_none());
        assert!((0..file.len()).all(|length| open(file.get(..length).unwrap(), 3).is_none()));
    }

    #[test]
    fn a_short_number_comes_back() {
        for number in [0, 1, 0x7F, 0x80, 0x3FFF, 0x4000, 1 << 21, 1 << 28, u32::MAX] {
            let mut rest = Vec::new();
            put_short(&mut rest, number as usize);
            assert_eq!(Row(&rest).short(), Some(number));
            let (_, cut) = rest.split_last().unwrap();
            assert_eq!(Row(cut).short(), None);
        }
        assert_eq!(Row(&[0x80; 9]).short(), None);
    }

    #[test]
    fn a_row_ends_with_its_section() {
        let mut section = Vec::new();
        put_text(&mut section, "кот");
        put_number(&mut section, 7);
        let mut row = Row::at(&section, 0).unwrap();
        assert_eq!(row.text(), Some("кот"));
        assert_eq!(row.number(), Some(7));
        assert_eq!(row.number(), None);
        assert!(Row::at(&section, section.len() + 1).is_none());
    }
}
