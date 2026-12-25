//! Hash tables stored without their free slots.

use std::ops::Range;

use super::{Row, prefetch, tag};

/// How many slots have their marks in one number.
const MARKS: usize = 32;

/// Where a table that [`pack`] wrote is in its file. The slots that are taken stand
/// one after another, behind marks that tell which ones they are.
#[derive(Clone, Copy)]
pub struct Packed {
    /// The number of the last slot; there is a power of two of them.
    last: usize,
    /// For every [`MARKS`] slots a bit for each one taken, and how many are taken
    /// before them.
    marks: usize,
    entries: usize,
    /// The bytes of a slot: the tag and the value, which takes one to four.
    width: usize,
}

/// How many entries a search looks at first, and the number of the first one.
pub type Run = (usize, usize);

#[allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    reason = "slots are counted in 32 bits; a position that a damaged file makes up \
              may wrap, for the bytes there are only read when the file has them"
)]
impl Packed {
    /// The table in a part of a file; `None` when there is none.
    pub fn open(file: &[u8], part: Range<usize>) -> Option<Self> {
        let mut header = Row::at(file, part.start)?;
        let (last, width) = (header.number()? as usize, header.number()? as usize);
        let marks = part.start + 8;
        let entries = marks.checked_add((last / MARKS + 1).checked_mul(8)?)?;
        ((5..=8).contains(&width) && entries <= part.end).then_some(Self {
            last,
            marks,
            entries,
            width,
        })
    }

    /// Asks for what [`Self::run`] reads.
    #[inline]
    pub fn expect(self, file: &[u8], hash: u64) {
        prefetch(file, self.marks + (hash as usize & self.last) / MARKS * 8);
    }

    /// Where the table has the hash, if at all: asks for it ahead of [`Self::find_in`].
    #[inline]
    pub fn run(self, file: &[u8], hash: u64) -> Option<Run> {
        let run = self.run_at(file, hash as usize & self.last)?;
        prefetch(file, self.entry(run.1));
        Some(run)
    }

    pub fn find(self, file: &[u8], hash: u64) -> Option<u32> {
        self.find_in(file, self.run(file, hash), hash)
    }

    /// [`Self::find`], given the [`Self::run`] of the hash.
    pub fn find_in(self, file: &[u8], mut run: Option<Run>, hash: u64) -> Option<u32> {
        let mut slot = hash as usize & self.last;
        // The last turn is for the slots before the first one. A damaged table
        // without a free slot must not hold the reader forever.
        for _ in 0..=self.last / MARKS + 1 {
            let (count, first) = run?;
            for number in first..first.wrapping_add(count) {
                let entry = read(file, self.entry(number))?;
                if entry as u32 == tag(hash) {
                    let unread = 64 - 8 * self.width;
                    return Some((entry << unread >> unread >> 32) as u32);
                }
            }
            if slot % MARKS + count <= self.last.min(MARKS - 1) {
                return None;
            }
            slot = ((slot | (MARKS - 1)) + 1) & self.last;
            run = self.run_at(file, slot);
        }
        None
    }

    #[inline]
    const fn entry(self, number: usize) -> usize {
        self.entries.wrapping_add(number.wrapping_mul(self.width))
    }

    /// How many slots from this one on are taken, up to the next [`MARKS`], and the
    /// number of the first among those taken; `None` when it is free.
    #[inline]
    fn run_at(self, file: &[u8], slot: usize) -> Option<Run> {
        let marks = read(file, self.marks + slot / MARKS * 8)?;
        let (taken, before) = (marks as u32, (marks >> 32) as usize);
        let count = (!(taken >> (slot % MARKS))).trailing_zeros();
        if count == 0 {
            return None;
        }
        let earlier = taken & !(u32::MAX << (slot % MARKS));
        let first = before.wrapping_add(earlier.count_ones() as usize);
        Some((count as usize, first))
    }
}

/// Eight bytes as a number.
#[inline]
fn read(file: &[u8], at: usize) -> Option<u64> {
    let bytes = file.get(at..)?.first_chunk()?;
    Some(u64::from_le_bytes(*bytes))
}

/// Leaves the free slots of a [table](super::hash_table) out.
#[cfg(feature = "train")]
pub fn pack(slots: &[u8]) -> Vec<u8> {
    use super::{SLOT, offset, put_number};

    let (slots, _) = slots.as_chunks::<SLOT>();
    let Some(last) = slots.len().checked_sub(1) else {
        return Vec::new();
    };
    let taken = |slot: &[u8; SLOT]| slot.first_chunk() != Some(&[0; 4]);
    let used = |at: &usize| slots.iter().any(|slot| slot.get(*at) != Some(&0));
    let width = (5..SLOT).rfind(used).map_or(5, |at| at.saturating_add(1));
    let (mut table, mut entries, mut before) = (Vec::new(), Vec::new(), 0_usize);
    put_number(&mut table, last);
    put_number(&mut table, width);
    for slots in slots.chunks(MARKS) {
        let mark = |marks, slot| marks << 1 | u32::from(taken(slot));
        table.extend_from_slice(&slots.iter().rev().fold(0_u32, mark).to_le_bytes());
        table.extend_from_slice(&offset(before).to_le_bytes());
        for slot in slots.iter().filter(|slot| taken(slot)) {
            entries.extend(slot.iter().take(width));
            before = before.saturating_add(1);
        }
    }
    table.append(&mut entries);
    // The last slot too is read as eight bytes.
    table.extend_from_slice(&[0; 3]);
    table
}

#[cfg(all(test, feature = "train"))]
#[allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]
mod tests {
    use super::super::{find, hash, hash_table, mix};
    use super::*;

    fn open(table: &[u8]) -> Option<Packed> {
        Packed::open(table, 0..table.len())
    }

    #[test]
    fn a_packed_table_answers_as_the_whole_one() {
        for count in [1_u32, 2, 3, 23, 24, 100, 1000] {
            let key = |number: u32| hash(1, &format!("слово{number}"));
            for step in [0, 1, 0x100, 0x1_0000, 0x10_0000] {
                let mut rows: Vec<_> = (0..count).map(|row| (key(row), row * step)).collect();
                let whole = hash_table(&mut rows);
                let table = pack(&whole);
                let packed = open(&table).unwrap();
                for number in 0..count + 1000 {
                    let value = (number < count).then_some(number * step);
                    assert_eq!(find(&whole, key(number)), value);
                    assert_eq!(packed.find(&table, key(number)), value);
                }
            }
        }
        assert_eq!(pack(&hash_table(&mut [])), b"");
        assert!(open(b"").is_none());
    }

    #[test]
    fn a_damaged_table_does_no_harm() {
        let mut rows: Vec<_> = (0..40).map(|row| (mix(1, row.into()), row)).collect();
        let table = pack(&hash_table(&mut rows));
        let ask = |table: &[u8]| {
            let Some(packed) = open(table) else {
                return;
            };
            for &(hash, _) in &rows {
                packed.expect(table, hash);
                packed.find(table, hash);
            }
        };
        for at in 0..table.len() {
            for damage in [1, 0x80, 0xFF] {
                let mut table = table.clone();
                *table.get_mut(at).unwrap() ^= damage;
                ask(&table);
                ask(table.get(..at).unwrap());
            }
        }
        // Without a free slot either.
        for last in [1_u32, 31, 95] {
            let mut full = [last.to_le_bytes(), 5_u32.to_le_bytes()].concat();
            full.resize(1000, u8::MAX);
            assert_eq!(open(&full).unwrap().find(&full, 0), None);
        }
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;
    use crate::proofs::{bytes, file};

    /// A table with up to three entries, or with up to three numbers of marks.
    #[kani::proof]
    #[kani::unwind(6)]
    fn a_table_of_any_bytes_is_refused_or_reads_inside_them() {
        let file = bytes(file::<35>());
        if let Some(table) = Packed::open(file, 0..file.len()) {
            let hash = kani::any();
            let run = table.run_at(file, hash as usize & table.last);
            kani::cover!(table.find_in(file, run, hash).is_some());
        }
    }
}
