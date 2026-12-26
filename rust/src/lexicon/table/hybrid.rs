//! The `hybrid` codec: a double array for short keys, a pilot hash for long.
//!
//! A double array costs one dependent load per key byte, a hash a fixed price,
//! so short keys walk the array and long ones hash. The long side stores the
//! lemma beside its form, saving the string-table lookup.
//!
//! The hash side is a minimal-space perfect hash in the `PtrHash` family:
//! every key hashes to a bucket, each bucket carries one 16-bit pilot, and the
//! slot is the hash mixed with that pilot. No key set is stored; a key outside
//! the set lands on some slot and is refused by the byte comparison there.
//!
//! Layout, all little-endian, every section 16-byte aligned:
//!
//! ```text
//! magic "UDLXHYB1" | split u32 | 0 u32 | n_short | n_long | seed |
//! n_buckets | n_slots | da_len | blob_len | zero to 128 bytes
//! double-array units (da_len)
//! pilots: u16 × n_buckets
//! offsets: u32 × (n_slots + 1)
//! blob: [flen u16][llen u16][form][lemma] per occupied slot, in slot order
//! ```

use std::io::Read;
use std::ops::Range;

use super::Bytes;
use crate::sections::prefetch;
use crate::secure_fs::pass;

#[cfg(kani)]
mod proofs;

/// Keys up to this many bytes walk the double array; longer ones are hashed.
pub const SPLIT_BYTES: usize = 8;
const MAGIC: &[u8; 8] = b"UDLXHYB1";
const HEADER: usize = 128;
const ALIGN: usize = 16;
const ENTRY_HEAD: usize = 4;
/// How many keys [`HybridTable::get_block`] looks up together.
pub const BLOCK: usize = 32;
const K1: u64 = 0x9E37_79B9_7F4A_7C15;
const K2: u64 = 0xD6E8_FEB8_6659_FD93;

/// The low and high halves of a 64×64 product, folded: both are kept, so the
/// truncating casts are the operation itself.
#[inline]
#[allow(clippy::cast_possible_truncation)]
const fn fold(a: u64, b: u64) -> u64 {
    let product = (a as u128).wrapping_mul(b as u128);
    (product as u64) ^ ((product >> 64) as u64)
}

/// One folded multiply per eight bytes of a long key; part of the on-disk
/// format.
#[expect(clippy::inline_always, reason = "part of the inlined hybrid read")]
#[inline(always)]
fn key_hash(key: &[u8], seed: u64) -> u64 {
    let mut h = fold(seed ^ (key.len() as u64), K1);
    let (chunks, rest) = key.as_chunks::<8>();
    for chunk in chunks {
        h = fold(h ^ u64::from_le_bytes(*chunk), K2);
    }
    if !rest.is_empty() {
        h = fold(h ^ tail_word(key), K1);
    }
    h
}

/// The 1–7 bytes past the last whole word of a long key as a zero-padded
/// little-endian word: its last eight bytes, shifted, so that no branch depends
/// on how many they are.
#[expect(clippy::inline_always, reason = "part of the inlined hybrid read")]
#[inline(always)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "the tail is not empty, so the shift stays below 64"
)]
fn tail_word(key: &[u8]) -> u64 {
    key.last_chunk::<8>().map_or(0, |last| {
        u64::from_le_bytes(*last) >> (8 * (8 - key.len() % 8))
    })
}

/// Maps a hash onto `0..n` without a division: the top 64 bits of `h × n`
/// are below `n` by construction, so the final cast cannot truncate.
#[inline]
#[allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
const fn reduce(h: u64, n: usize) -> usize {
    (((h as u128) * (n as u128)) >> 64) as usize
}

#[inline]
const fn slot_of(h: u64, pilot: u16, n_slots: usize) -> usize {
    reduce(fold(h ^ (pilot as u64 + 1).wrapping_mul(K2), K1), n_slots)
}

/// Equality of two same-length long keys without a `memcmp` call. The last
/// eight bytes overlap the word before them: a loop over the tail would end
/// after an unpredictable number of bytes.
#[expect(clippy::inline_always, reason = "part of the inlined hybrid read")]
#[inline(always)]
fn same(a: &[u8], b: &[u8]) -> bool {
    let word = |bytes: &[u8; 8]| u64::from_le_bytes(*bytes);
    for (x, y) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        if word(x) != word(y) {
            return false;
        }
    }
    match (a.last_chunk(), b.last_chunk()) {
        (Some(x), Some(y)) => word(x) == word(y),
        _ => a == b,
    }
}

const fn aligned(at: usize) -> usize {
    at.div_ceil(ALIGN).saturating_mul(ALIGN)
}

/// Where each section of a parsed file lies; every range was checked to fit.
struct Layout {
    n_short: usize,
    n_long: usize,
    seed: u64,
    n_buckets: usize,
    n_slots: usize,
    da: Range<usize>,
    pilots_at: usize,
    offsets_at: usize,
    blob: Range<usize>,
}

fn u64_at(data: &[u8], at: usize) -> Result<u64, String> {
    data.get(at..at.checked_add(8).ok_or("overflow")?)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u64::from_le_bytes)
        .ok_or_else(|| "truncated header".to_owned())
}

fn count_at(data: &[u8], at: usize) -> Result<usize, String> {
    usize::try_from(u64_at(data, at)?).map_err(|_| "count exceeds this platform".to_owned())
}

fn parse_layout(data: &[u8]) -> Result<Layout, String> {
    if data.get(..8) != Some(MAGIC.as_slice()) {
        return Err("not a hybrid table".to_owned());
    }
    let split = data
        .get(8..12)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or("truncated header")?;
    if usize::try_from(split).ok() != Some(SPLIT_BYTES) {
        return Err(format!("split {split} is not the format's {SPLIT_BYTES}"));
    }
    let n_short = count_at(data, 16)?;
    let n_long = count_at(data, 24)?;
    let seed = u64_at(data, 32)?;
    let n_buckets = count_at(data, 40)?;
    let n_slots = count_at(data, 48)?;
    let da_len = count_at(data, 56)?;
    let blob_len = count_at(data, 64)?;
    let overflow = || "section offsets overflow".to_owned();
    let da_end = HEADER.checked_add(da_len).ok_or_else(overflow)?;
    let pilots_at = aligned(da_end);
    let offsets_at = aligned(
        pilots_at
            .checked_add(n_buckets.checked_mul(2).ok_or_else(overflow)?)
            .ok_or_else(overflow)?,
    );
    let blob_at = aligned(
        offsets_at
            .checked_add(
                n_slots
                    .checked_add(1)
                    .and_then(|words| words.checked_mul(4))
                    .ok_or_else(overflow)?,
            )
            .ok_or_else(overflow)?,
    );
    let blob_end = blob_at.checked_add(blob_len).ok_or_else(overflow)?;
    if blob_end != data.len() {
        return Err("section sizes do not add up to the file".to_owned());
    }
    if (n_long == 0) != (n_slots == 0) || (n_long == 0) != (n_buckets == 0) {
        return Err("an empty hash side has no buckets and no slots".to_owned());
    }
    Ok(Layout {
        n_short,
        n_long,
        seed,
        n_buckets,
        n_slots,
        da: HEADER..da_end,
        pilots_at,
        offsets_at,
        blob: blob_at..blob_end,
    })
}

/// Slots whose entries are read together and share one UTF-8 pass: checking
/// each short text on its own was half of opening a lexicon.
const GROUP_SLOTS: usize = 4096;

/// Whether a run of entries is all text. `std` reads one character at a time
/// outside ASCII; here the three bytes before a byte settle whether it is
/// misplaced, so the loop compiles to vector code. A run opens with an entry
/// head, so one that does not open with ASCII is left to the entries.
#[expect(
    clippy::needless_bitwise_bool,
    reason = "a branch per byte would undo the vector code"
)]
fn is_text(run: &[u8]) -> bool {
    let misplaced = run.windows(4).fold(false, |misplaced, window| {
        let &[a, b, c, byte] = window else {
            return true;
        };
        let continues = (a >= 0xF0) | (b >= 0xE0) | (c >= 0xC0);
        misplaced
            | (continues != (byte & 0xC0 == 0x80))
            | (byte & 0xFE == 0xC0)
            | (byte >= 0xF5)
            | ((c == 0xE0) & (byte < 0xA0))
            | ((c == 0xED) & (byte >= 0xA0))
            | ((c == 0xF0) & (byte < 0x90))
            | ((c == 0xF4) & (byte >= 0x90))
    });
    let cut = matches!(
        run,
        [.., 0xC0..=0xFF] | [.., 0xE0..=0xFF, _] | [.., 0xF0..=0xFF, _, _]
    );
    !misplaced && !cut && run.iter().take(3).all(u8::is_ascii)
}

/// Checks every entry of `blob` once: ascending offsets, lengths that add up,
/// keys on the long side only, text on both sides. Returns the occupied slot
/// count.
fn validate_entries(data: &[u8], layout: &Layout, blob: &mut dyn Read) -> Result<usize, String> {
    let words = layout.n_slots.checked_add(1).ok_or("overflow")?;
    let offsets_end = layout
        .offsets_at
        .checked_add(words.checked_mul(4).ok_or("overflow")?)
        .ok_or("overflow")?;
    let offsets = data
        .get(layout.offsets_at..offsets_end)
        .ok_or("offsets")?
        .as_chunks::<4>()
        .0;
    let blob_len = layout.blob.len();
    if offset(offsets.first())? != 0 || offset(offsets.last())? != blob_len {
        return Err("offsets must open at zero and close the blob".to_owned());
    }
    let mut occupied = 0_usize;
    let mut entries = Vec::new();
    for first in (0..layout.n_slots).step_by(GROUP_SLOTS) {
        let last = first.saturating_add(GROUP_SLOTS).min(layout.n_slots);
        let group = offsets.get(first..=last).ok_or("offsets")?;
        let (start, end) = (offset(group.first())?, offset(group.last())?);
        if end < start || end > blob_len {
            return Err("offsets are not ascending".to_owned());
        }
        entries.resize(end.saturating_sub(start), 0);
        blob.read_exact(&mut entries)
            .map_err(|error| error.to_string())?;
        occupied = occupied.saturating_add(validate_group(group, &entries, first)?);
    }
    Ok(occupied)
}

fn offset(word: Option<&[u8; 4]>) -> Result<usize, String> {
    word.and_then(|word| usize::try_from(u32::from_le_bytes(*word)).ok())
        .ok_or_else(|| "offset".to_owned())
}

/// `str::is_char_boundary` for text that was checked as bytes.
fn is_boundary(text: &[u8], at: usize) -> bool {
    text.get(at)
        .map_or(at == text.len(), |byte| byte & 0xC0 != 0x80)
}

/// Checks the entries that the offsets of one group delimit.
fn validate_group(offsets: &[[u8; 4]], entries: &[u8], first: usize) -> Result<usize, String> {
    // An entry head with a length above 127 is not text; its group is checked
    // entry by entry.
    let text = is_text(entries).then_some(entries);
    let base = offset(offsets.first())?;
    let mut occupied = 0_usize;
    for (slot, pair) in offsets.windows(2).enumerate() {
        let slot = first.saturating_add(slot);
        let (start, end) = (offset(pair.first())?, offset(pair.get(1))?);
        if end < start {
            return Err("offsets are not ascending".to_owned());
        }
        if end == start {
            continue;
        }
        let (start, end) = (start.saturating_sub(base), end.saturating_sub(base));
        let entry = entries.get(start..end).ok_or("entry outside the blob")?;
        let (head, body) = entry.split_at_checked(ENTRY_HEAD).ok_or("entry")?;
        let flen = usize::from(u16::from_le_bytes([
            *head.first().ok_or("entry")?,
            *head.get(1).ok_or("entry")?,
        ]));
        let llen = usize::from(u16::from_le_bytes([
            *head.get(2).ok_or("entry")?,
            *head.get(3).ok_or("entry")?,
        ]));
        let (form, lemma) = body.split_at_checked(flen).ok_or("entry")?;
        if lemma.len() != llen || flen <= SPLIT_BYTES {
            return Err(format!("slot {slot} entry is malformed"));
        }
        let is_text = text.map_or_else(
            || std::str::from_utf8(form).is_ok() && std::str::from_utf8(lemma).is_ok(),
            |text| {
                // A part of valid text is valid exactly when it is cut at
                // character boundaries.
                let form_at = start.saturating_add(ENTRY_HEAD);
                let lemma_at = form_at.saturating_add(flen);
                [form_at, lemma_at, lemma_at.saturating_add(llen)]
                    .iter()
                    .all(|&at| is_boundary(text, at))
            },
        );
        if !is_text {
            return Err(format!("slot {slot} entry is not UTF-8"));
        }
        occupied = occupied.saturating_add(1);
    }
    Ok(occupied)
}

/// What a hybrid probe answered.
pub(in crate::lexicon) enum Hit<'a> {
    /// A short key's string identifier, from the double array.
    Id(u32),
    /// A long key's lemma, spelled in its own entry.
    Text(&'a str),
}

/// One `<name>.hybrid` file, validated once so lookups read unchecked.
pub struct HybridTable {
    bytes: Bytes,
    layout: Layout,
    short_entries: usize,
}

impl std::fmt::Debug for HybridTable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HybridTable")
            .field("short", &self.short_entries)
            .field("long", &self.layout.n_long)
            .finish_non_exhaustive()
    }
}

impl HybridTable {
    /// Parses and validates the whole table; every later read is unchecked.
    pub(in crate::lexicon) fn open(bytes: Bytes) -> Result<Self, String> {
        let (layout, short_entries) = Self::validate(&bytes, &mut &*bytes)?;
        Ok(Self {
            bytes,
            layout,
            short_entries,
        })
    }

    /// [`HybridTable::open`] for a mapped file whose `content` is being read:
    /// the entries, most of the file, are checked there and never paged in.
    pub(in crate::lexicon) fn open_read(
        bytes: Bytes,
        content: &mut dyn Read,
    ) -> Result<Self, String> {
        let (layout, short_entries) = Self::validate(&bytes, content)?;
        Ok(Self {
            bytes,
            layout,
            short_entries,
        })
    }

    pub(in crate::lexicon) const fn bytes(&self) -> &Bytes {
        &self.bytes
    }

    /// Checks `bytes`, their entries as `content` brings them.
    fn validate(bytes: &[u8], content: &mut dyn Read) -> Result<(Layout, usize), String> {
        // Reading goes first: a failing disk is an error there and a signal
        // in a mapping.
        let mut read = |length| pass(content, length).map_err(|error| error.to_string());
        read(HEADER)?;
        let layout = parse_layout(bytes)?;
        read(layout.blob.start.saturating_sub(HEADER))?;
        let short_entries = if layout.da.is_empty() {
            0
        } else {
            let units = bytes.get(layout.da.clone()).ok_or("double array")?;
            yada::DoubleArray::new(units).map_err(|error| format!("double array: {error:?}"))?;
            super::da_leaf_values(units).count()
        };
        if short_entries != layout.n_short {
            return Err(format!(
                "double array holds {short_entries} keys, header declares {}",
                layout.n_short
            ));
        }
        let occupied = validate_entries(bytes, &layout, content)?;
        if occupied != layout.n_long {
            return Err(format!(
                "{occupied} occupied slots, header declares {}",
                layout.n_long
            ));
        }
        Ok((layout, short_entries))
    }

    /// The double-array units, empty when no key was short.
    pub(in crate::lexicon) fn units(&self) -> &[u8] {
        self.bytes.get(self.layout.da.clone()).unwrap_or(&[])
    }

    pub(in crate::lexicon) fn file_len(&self) -> usize {
        self.bytes.len()
    }

    pub(in crate::lexicon) const fn len(&self) -> usize {
        self.short_entries.saturating_add(self.layout.n_long)
    }

    /// Looks one form up; the key's length decides which side answers.
    // Every index is `reduce` output, below a count whose section
    // `parse_layout` proved to lie inside the file, so the offsets cannot
    // overflow and the unchecked reads stay inside the mapping.
    // Always inline: returned from a call, `Hit` travels through memory.
    #[inline(always)]
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        clippy::inline_always
    )]
    pub(in crate::lexicon) fn get(&self, key: &[u8]) -> Option<Hit<'_>> {
        let layout = &self.layout;
        if key.len() <= SPLIT_BYTES {
            if layout.da.is_empty() {
                return None;
            }
            return super::da_search_units(self.units(), None, key).map(Hit::Id);
        }
        if layout.n_long == 0 {
            return None;
        }
        let h = key_hash(key, layout.seed);
        self.held(self.bounds(self.offset_at(h, self.pilot_at(h))), key)
    }

    /// Where the pilot of a hash lies in the file.
    #[expect(clippy::inline_always, reason = "part of the inlined hybrid read")]
    #[inline(always)]
    #[allow(clippy::arithmetic_side_effects)]
    const fn pilot_at(&self, h: u64) -> usize {
        self.layout.pilots_at + reduce(h, self.layout.n_buckets) * 2
    }

    /// Where the slot of a hash keeps the bounds of its entry, given the place
    /// of the hash's pilot.
    #[expect(clippy::inline_always, reason = "part of the inlined hybrid read")]
    #[inline(always)]
    #[allow(clippy::arithmetic_side_effects)]
    fn offset_at(&self, h: u64, pilot_at: usize) -> usize {
        // SAFETY: `pilot_at` lies below `n_buckets` pilots, a section that was
        // measured against the file length.
        let pilot = u16::from_le_bytes(unsafe {
            self.bytes
                .as_ptr()
                .add(pilot_at)
                .cast::<[u8; 2]>()
                .read_unaligned()
        });
        self.layout.offsets_at + slot_of(h, pilot, self.layout.n_slots) * 4
    }

    /// The bounds of an entry inside the blob; equal for an empty slot.
    #[expect(clippy::inline_always, reason = "part of the inlined hybrid read")]
    #[inline(always)]
    fn bounds(&self, offset_at: usize) -> (usize, usize) {
        // SAFETY: the slot is below `n_slots`, and the section holds one offset
        // more than there are slots.
        let pair = unsafe {
            self.bytes
                .as_ptr()
                .add(offset_at)
                .cast::<[u8; 8]>()
                .read_unaligned()
        };
        (
            u32::from_le_bytes([pair[0], pair[1], pair[2], pair[3]]) as usize,
            u32::from_le_bytes([pair[4], pair[5], pair[6], pair[7]]) as usize,
        )
    }

    /// The lemma of the entry within `bounds` when it is that of `key`.
    #[inline(always)]
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        clippy::inline_always
    )]
    fn held(&self, (at, end): (usize, usize), key: &[u8]) -> Option<Hit<'_>> {
        if at == end {
            return None;
        }
        let blob = self.layout.blob.start;
        // SAFETY: `validate_entries` proved this range is one well-formed
        // entry inside the blob: four bytes of lengths, the form, the lemma.
        let entry = unsafe { self.bytes.get_unchecked(blob + at..blob + end) };
        let flen = usize::from(u16::from_le_bytes([entry[0], entry[1]]));
        if flen != key.len() {
            return None;
        }
        let form = unsafe { entry.get_unchecked(ENTRY_HEAD..ENTRY_HEAD + flen) };
        if !same(form, key) {
            return None;
        }
        let lemma = unsafe { entry.get_unchecked(ENTRY_HEAD + flen..) };
        Some(Hit::Text(unsafe { std::str::from_utf8_unchecked(lemma) }))
    }

    /// Looks up to `N` keys up. The short ones take each step together, and so do
    /// the long ones: the processor waits for the memory of all of them at once.
    #[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
    pub(in crate::lexicon) fn get_block<'a, const N: usize>(
        &'a self,
        keys: &[&str],
        mut hit: impl FnMut(usize, Hit<'a>),
    ) {
        let layout = &self.layout;
        // The numbers of the short keys. Of the long ones also the hash and the place
        // that the next step reads.
        let (mut few, mut fews) = ([0; N], 0);
        let (mut long, mut longs) = ([(0, 0_u64, 0); N], 0);
        for (index, key) in keys.iter().enumerate().take(N) {
            // Which side a key is on cannot be foreseen: no branch.
            (few[fews], long[longs].0) = (index, index);
            fews += usize::from(key.len() <= SPLIT_BYTES);
            longs += usize::from(key.len() > SPLIT_BYTES);
        }
        if layout.n_long == 0 {
            longs = 0;
        }
        for (index, h, at) in &mut long[..longs] {
            *h = key_hash(keys[*index].as_bytes(), layout.seed);
            *at = self.pilot_at(*h);
            prefetch(&self.bytes, *at);
        }
        if !layout.da.is_empty() {
            let few = few[..fews]
                .iter()
                .map(|&index| (index, keys[index].as_bytes()));
            super::da_search_block::<N>(self.units(), few, |index, id| hit(index, Hit::Id(id)));
        }
        for (_, h, at) in &mut long[..longs] {
            *at = self.offset_at(*h, *at);
            prefetch(&self.bytes, *at);
        }
        let mut entries = [(0, 0); N];
        for (entry, (_, _, at)) in entries.iter_mut().zip(&long[..longs]) {
            *entry = self.bounds(*at);
            prefetch(&self.bytes, layout.blob.start + entry.0);
            prefetch(&self.bytes, layout.blob.start + entry.1);
        }
        for (&entry, &(index, ..)) in entries.iter().zip(&long[..longs]) {
            if let Some(found) = self.held(entry, keys[index].as_bytes()) {
                hit(index, found);
            }
        }
    }
}

/// Seed, pilots, slot count and the key index each slot holds.
#[cfg(feature = "train")]
type Placement = (u64, Vec<u16>, usize, Vec<Option<usize>>);

/// Builds the file from sorted, unique `(form, id)` rows and their lemmas.
///
/// `lemma` resolves a string id; a row whose id has no string is an error.
#[cfg(feature = "train")]
pub fn build_hybrid(
    rows: &[(String, u64)],
    lemma: impl Fn(u64) -> Option<String>,
) -> Result<Vec<u8>, String> {
    let (short, long): (Vec<_>, Vec<_>) =
        rows.iter().partition(|(form, _)| form.len() <= SPLIT_BYTES);
    let da = if short.is_empty() {
        Vec::new()
    } else {
        let keyset = short
            .iter()
            .map(|(form, id)| {
                u32::try_from(*id)
                    .map(|id| (form.as_bytes(), id))
                    .map_err(|_| format!("value {id} exceeds the double-array u32 limit"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        yada::builder::DoubleArrayBuilder::build(&keyset)
            .map_err(|error| format!("double array: {error:?}"))?
    };
    let (seed, pilots, n_slots, order) = place(&long)?;
    let mut offsets = Vec::with_capacity(n_slots.saturating_add(1));
    let mut blob = Vec::new();
    let blob_offset = |blob: &Vec<u8>| u32::try_from(blob.len()).map_err(|_| "blob exceeds 4 GiB");
    for index in order {
        offsets.push(blob_offset(&blob)?);
        let Some((form, id)) = index.and_then(|index| long.get(index)) else {
            continue;
        };
        let text = lemma(*id).ok_or_else(|| format!("string identifier {id} is out of range"))?;
        let flen = u16::try_from(form.len()).map_err(|_| format!("form {form:?} is too long"))?;
        let llen =
            u16::try_from(text.len()).map_err(|_| format!("lemma of {form:?} is too long"))?;
        blob.extend_from_slice(&flen.to_le_bytes());
        blob.extend_from_slice(&llen.to_le_bytes());
        blob.extend_from_slice(form.as_bytes());
        blob.extend_from_slice(text.as_bytes());
    }
    offsets.push(blob_offset(&blob)?);

    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&u32::try_from(SPLIT_BYTES).unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    for value in [
        short.len() as u64,
        long.len() as u64,
        seed,
        pilots.len() as u64,
        n_slots as u64,
        da.len() as u64,
        blob.len() as u64,
    ] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.resize(HEADER, 0);
    out.extend_from_slice(&da);
    out.resize(aligned(out.len()), 0);
    for pilot in &pilots {
        out.extend_from_slice(&pilot.to_le_bytes());
    }
    out.resize(aligned(out.len()), 0);
    for offset in &offsets {
        out.extend_from_slice(&offset.to_le_bytes());
    }
    out.resize(aligned(out.len()), 0);
    out.extend_from_slice(&blob);
    Ok(out)
}

/// Finds a seed and pilots placing every long key on its own slot.
///
/// Ten slots per nine keys and three keys per bucket. Buckets are filled
/// largest first with the smallest pilot that keeps all of a bucket's keys on
/// free slots; a bucket that exhausts its pilots restarts under the next seed.
// Indices come from `reduce` into vectors sized by the same counts.
#[cfg(feature = "train")]
#[allow(clippy::indexing_slicing)]
fn place(long: &[&(String, u64)]) -> Result<Placement, String> {
    const SEED_ATTEMPTS: u64 = 64;
    if long.is_empty() {
        return Ok((0, Vec::new(), 0, Vec::new()));
    }
    let n = long.len();
    let n_slots = n.saturating_mul(10).div_ceil(9);
    let n_buckets = n.div_ceil(3).max(1);
    let bucket_of = |&(h, _): &(u64, usize)| reduce(h, n_buckets);
    'seeds: for seed in 0..SEED_ATTEMPTS {
        let mut keys: Vec<_> = long
            .iter()
            .enumerate()
            .map(|(index, (form, _))| (key_hash(form.as_bytes(), seed), index))
            .collect();
        // `reduce` keeps the order of the hashes, so each bucket is one run.
        keys.sort_unstable();
        let mut buckets: Vec<_> = keys.chunk_by(|a, b| bucket_of(a) == bucket_of(b)).collect();
        buckets.sort_by_key(|bucket| std::cmp::Reverse(bucket.len()));
        // The search asks for random slots all the time; one bit each fits the cache.
        let mut taken = vec![0_u64; n_slots.div_ceil(64)];
        let mut slots = vec![None; n_slots];
        let mut pilots = vec![0_u16; n_buckets];
        let mut scratch = Vec::new();
        for bucket in buckets {
            let fitting = (0..=u16::MAX).find(|&pilot| {
                scratch.clear();
                bucket.iter().all(|&(h, _)| {
                    let slot = slot_of(h, pilot, n_slots);
                    let free = taken[slot / 64] >> (slot % 64) & 1 == 0 && !scratch.contains(&slot);
                    scratch.push(slot);
                    free
                })
            });
            let Some(pilot) = fitting else {
                continue 'seeds;
            };
            for (&(_, key), &slot) in bucket.iter().zip(&scratch) {
                taken[slot / 64] |= 1 << (slot % 64);
                slots[slot] = Some(key);
            }
            pilots[bucket_of(&bucket[0])] = pilot;
        }
        return Ok((seed, pilots, n_slots, slots));
    }
    Err(format!(
        "no pilot placement for {n} keys in {SEED_ATTEMPTS} seeds"
    ))
}

#[cfg(all(test, feature = "train"))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod tests {
    use super::*;

    fn rows(keys: &[&str]) -> Vec<(String, u64)> {
        let mut rows: Vec<(String, u64)> = keys
            .iter()
            .enumerate()
            .map(|(id, key)| ((*key).to_owned(), id as u64))
            .collect();
        rows.sort();
        rows.iter_mut()
            .enumerate()
            .for_each(|(id, row)| row.1 = id as u64);
        rows
    }

    fn table(keys: &[&str]) -> (HybridTable, Vec<(String, u64)>) {
        let rows = rows(keys);
        let bytes = build_hybrid(&rows, |id| Some(format!("lemma{id}"))).unwrap();
        (HybridTable::open(Bytes::Owned(bytes)).unwrap(), rows)
    }

    #[test]
    fn a_block_of_keys_answers_as_each_key_does() {
        let (table, rows) = table(&["the", "cat", "котами", "кошками", "a", "verylongword"]);
        let missing = [
            "",
            "th",
            "thee",
            "a\0",
            "\0a",
            "a\0a",
            "ко\0ами",
            "котами\0",
            "кошкам",
            "verylongwore",
            "котами и кошками",
        ];
        let forms = rows.iter().map(|(form, _)| form.as_str());
        let keys: Vec<&str> = forms.chain(missing).cycle().take(BLOCK).collect();
        for keys in [&keys[..], &keys[3..9], &[]] {
            let told = |hit| match hit {
                Hit::Id(id) => id.to_string(),
                Hit::Text(text) => text.to_owned(),
            };
            let mut found = vec![None; keys.len()];
            let hit = |index: usize, hit| found[index] = Some(told(hit));
            if keys.len() == 6 {
                table.get_block::<6>(keys, hit);
            } else {
                table.get_block::<BLOCK>(keys, hit);
            }
            for (key, found) in keys.iter().zip(found) {
                assert_eq!(found, table.get(key.as_bytes()).map(told), "{key:?}");
            }
        }
    }

    #[test]
    fn short_keys_answer_ids_and_long_keys_answer_text() {
        let (table, rows) = table(&["the", "cat", "котами", "кошками", "a", "verylongword"]);
        for (form, id) in &rows {
            match table.get(form.as_bytes()).expect(form) {
                Hit::Id(found) => {
                    assert!(form.len() <= SPLIT_BYTES, "{form}");
                    assert_eq!(u64::from(found), *id);
                }
                Hit::Text(text) => {
                    assert!(form.len() > SPLIT_BYTES, "{form}");
                    assert_eq!(text, format!("lemma{id}"));
                }
            }
        }
        for miss in ["", "th", "thee", "котам", "котамиx", "verylongwor", "z"] {
            assert!(table.get(miss.as_bytes()).is_none(), "{miss}");
        }
        assert_eq!(table.len(), rows.len());
    }

    #[test]
    fn one_sided_tables_open_and_miss_the_other_side() {
        let (short_only, _) = table(&["a", "bb", "ccc"]);
        assert!(short_only.get(b"a").is_some());
        assert!(short_only.get(b"a-long-key").is_none());
        let (long_only, _) = table(&["first-long", "second-long"]);
        assert!(long_only.get(b"first-long").is_some());
        assert!(long_only.get(b"a").is_none());
        let empty = build_hybrid(&[], |_| None).unwrap();
        let empty = HybridTable::open(Bytes::Owned(empty)).unwrap();
        assert!(empty.get(b"a").is_none() && empty.get(b"something-long").is_none());
        assert_eq!(empty.len(), 0);
    }

    /// A key length above 127 makes an entry head that is not text, so its
    /// group is checked entry by entry; a torn character is refused either way.
    #[test]
    fn text_is_checked_with_and_without_long_entries() {
        let long = "k".repeat(200);
        for keys in [&["ordinary-key"][..], &["ordinary-key", &long]] {
            let bytes = build_hybrid(&rows(keys), |_| Some("л".to_owned())).unwrap();
            let table = HybridTable::open(Bytes::Owned(bytes.clone())).unwrap();
            for key in keys {
                assert!(matches!(table.get(key.as_bytes()), Some(Hit::Text("л"))));
            }
            let at = bytes
                .windows(2)
                .position(|pair| pair == "л".as_bytes())
                .unwrap();
            for torn_at in [at, at + 1] {
                let mut torn = bytes.clone();
                torn[torn_at] = b'x';
                let error = HybridTable::open(Bytes::Owned(torn)).unwrap_err();
                assert!(error.contains("not UTF-8"), "{error}");
            }
        }
    }

    /// Each part is text only if no character straddles the border between them.
    #[test]
    fn an_entry_that_splits_a_character_is_refused() {
        let mut bytes = build_hybrid(&rows(&["ordinary-key"]), |_| Some("л".to_owned())).unwrap();
        let head = bytes.len() - "ordinary-keyл".len() - ENTRY_HEAD;
        bytes[head] += 1;
        bytes[head + 2] -= 1;
        let error = HybridTable::open(Bytes::Owned(bytes)).unwrap_err();
        assert!(error.contains("not UTF-8"), "{error}");
    }

    /// Every four bytes drawn from both sides of each limit in the rules.
    #[test]
    fn a_run_is_text_when_std_says_so() {
        let limits = [
            0x00, 0x7F, 0x80, 0x8F, 0x90, 0x9F, 0xA0, 0xBF, 0xC0, 0xC1, 0xC2, 0xDF, 0xE0, 0xE1,
            0xEC, 0xED, 0xEE, 0xEF, 0xF0, 0xF1, 0xF3, 0xF4, 0xF5, 0xFF,
        ];
        for index in 0..limits.len().pow(4) {
            let byte = |place: u32| limits[index / limits.len().pow(place) % limits.len()];
            let run = [b'k', 0, b'v', byte(3), byte(2), byte(1), byte(0)];
            for run in [&run[..], &run[..6], &run[..5], &run[..4]] {
                assert_eq!(is_text(run), std::str::from_utf8(run).is_ok(), "{run:x?}");
            }
        }
        assert!(is_text(b"") && !is_text("ключ".as_bytes()));
    }

    #[test]
    fn placement_is_deterministic_and_scales() {
        let keys: Vec<String> = (0..50_000).map(|i| format!("ключ-{i}-слово")).collect();
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        let rows = rows(&refs);
        let first = build_hybrid(&rows, |id| Some(id.to_string())).unwrap();
        let second = build_hybrid(&rows, |id| Some(id.to_string())).unwrap();
        assert_eq!(first, second);
        // The file of the released builders: the same rows must keep giving it.
        assert_eq!(
            crate::secure_fs::hex_lower(&<sha2::Sha256 as sha2::Digest>::digest(&first)),
            "224bac74c7e7752b066bcac4de39552e33c30f875e30bb7aeeb5a8d75b202016"
        );
        let table = HybridTable::open(Bytes::Owned(first)).unwrap();
        for (form, id) in rows.iter().step_by(997) {
            let Some(Hit::Text(text)) = table.get(form.as_bytes()) else {
                panic!("{form}");
            };
            assert_eq!(text, id.to_string());
        }
        assert!(table.get("ключ-50000-слово".as_bytes()).is_none());
    }

    #[test]
    fn tail_word_equals_the_zero_padded_copy() {
        // The hash is part of the on-disk format: the new read must give the old value.
        let bytes: Vec<u8> = (0..=255_u8).rev().chain(0..=255).collect();
        for len in (9..24).filter(|len| len % 8 != 0) {
            for window in bytes.windows(len) {
                let tail = &window[len / 8 * 8..];
                let mut padded = [0_u8; 8];
                padded[..tail.len()].copy_from_slice(tail);
                assert_eq!(tail_word(window), u64::from_le_bytes(padded), "{window:?}");
            }
        }
    }

    #[test]
    fn damaged_files_are_refused() {
        let (_, rows) = table(&["one-long-key", "two-long-key", "ab"]);
        let good = build_hybrid(&rows, |id| Some(format!("l{id}"))).unwrap();
        let mut truncated = good.clone();
        truncated.pop();
        assert!(HybridTable::open(Bytes::Owned(truncated)).is_err());
        let mut wrong_count = good.clone();
        wrong_count[24] ^= 1;
        assert!(HybridTable::open(Bytes::Owned(wrong_count)).is_err());
        let mut bad_utf8 = good;
        let last = bad_utf8.len() - 1;
        bad_utf8[last] = 0xFF;
        assert!(HybridTable::open(Bytes::Owned(bad_utf8)).is_err());
        assert!(HybridTable::open(Bytes::Owned(b"nothing".to_vec())).is_err());
    }

    /// Opening checks the entries in the order of the file and a lookup finds
    /// them by offset: the same bytes only while the first offset is zero.
    #[test]
    fn offsets_that_skip_bytes_are_refused() {
        let good = build_hybrid(&rows(&["ordinary-key"]), |_| Some("lemma".to_owned())).unwrap();
        let layout = parse_layout(&good).unwrap();
        for word in [0, layout.n_slots] {
            let mut moved = good.clone();
            moved[layout.offsets_at + word * 4] ^= 1;
            let error = HybridTable::open(Bytes::Owned(moved)).unwrap_err();
            assert!(error.contains("open at zero"), "{error}");
        }
    }
}
