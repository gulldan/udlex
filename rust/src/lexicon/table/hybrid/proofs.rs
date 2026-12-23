//! The unchecked reads of [`HybridTable::get`] for every small file that
//! [`HybridTable::open`] accepts, hashes replaced by arbitrary values.

#![allow(
    dead_code,
    unused_imports,
    reason = "stubs are named only in attributes"
)]

use super::*;
use crate::proofs::{bytes, file, no_format, not_text, text, utf8};

fn any_fold(_: u64, _: u64) -> u64 {
    kani::any()
}

/// All [`HybridTable::get`] needs of `reduce`; proved by
/// [`a_reduced_hash_is_below_its_count`].
fn any_reduce(_: u64, n: usize) -> usize {
    kani::any_where(|slot| *slot < n)
}

/// For every count up to a million; above it the bound is arithmetic:
/// `h < 2^64`, so `h * n / 2^64 < n`.
#[kani::proof]
fn a_reduced_hash_is_below_its_count() {
    let (h, n): (u64, u32) = kani::any();
    kani::assume(0 < n && n <= 1 << 20);
    assert!(reduce(h, n as usize) < n as usize);
}

#[kani::proof]
#[kani::unwind(9)]
fn a_tail_word_is_the_zero_padded_tail() {
    let key: [u8; 15] = kani::any();
    let len: usize = kani::any_where(|len| (9..16).contains(len));
    let mut expected = [0; 8];
    expected[..len - 8].copy_from_slice(&key[8..len]);
    assert_eq!(tail_word(&key[..len]), u64::from_le_bytes(expected));
}

#[kani::proof]
#[kani::unwind(19)]
fn same_is_equality_of_equally_long_keys() {
    let (a, b): ([u8; 18], [u8; 18]) = kani::any();
    let len: usize = kani::any_where(|len| *len <= 18);
    assert_eq!(same(&a[..len], &b[..len]), a[..len] == b[..len]);
}

/// Either verdict, so that memory safety is proved apart from UTF-8.
fn any_text(bytes: &[u8]) -> Result<&str, std::str::Utf8Error> {
    if kani::any() {
        // SAFETY: the harness never looks at the characters.
        Ok(unsafe { std::str::from_utf8_unchecked(bytes) })
    } else {
        Err(not_text())
    }
}

fn any_verdict(_: &[u8]) -> bool {
    kani::any()
}

/// A run the vector check accepts is text; one it refuses is not, or opens
/// with a byte no entry head of a text run has.
#[kani::proof]
#[kani::unwind(9)]
fn a_run_is_text_as_unicode_defines_it() {
    let buffer: [u8; 8] = kani::any();
    let run = bytes(&buffer);
    let opens = run.iter().take(3).all(u8::is_ascii);
    kani::cover!(opens && is_text(run) && !run.is_ascii());
    assert_eq!(is_text(run), opens && utf8(run).is_ok());
}

/// Two slots over a 28-byte blob, room for two entries. The sections stand
/// where [`every_parsed_section_lies_inside_the_file`] allows them to, and
/// the outer offsets have the only values that are not refused at once, which
/// the test `offsets_that_skip_bytes_are_refused` holds.
#[kani::proof]
#[kani::unwind(29)]
#[kani::stub(fold, any_fold)]
#[kani::stub(reduce, any_reduce)]
#[kani::stub(is_text, any_verdict)]
#[kani::stub(std::str::from_utf8, any_text)]
#[kani::stub(std::fmt::format, no_format)]
fn a_validated_table_reads_only_its_own_bytes() {
    let data = file::<44>();
    data[4..8].copy_from_slice(&0_u32.to_le_bytes());
    data[12..16].copy_from_slice(&28_u32.to_le_bytes());
    let layout = Layout {
        n_short: 0,
        n_long: 2,
        seed: kani::any(),
        n_buckets: 2,
        n_slots: 2,
        da: 0..0,
        pilots_at: 0,
        offsets_at: 4,
        blob: 16..44,
    };
    kani::assume(validate_entries(data, &layout, &mut &data[16..]).is_ok());
    let table = HybridTable {
        bytes: Bytes::Static(data),
        layout,
        short_entries: 0,
    };
    let key: [u8; 10] = kani::any();
    let hit = table.get(bytes(&key));
    kani::cover!(hit.is_some());
}

/// What lets one pass over a group stand for a check of each text in it.
#[kani::proof]
#[kani::unwind(10)]
fn a_part_of_text_is_text_exactly_between_boundaries() {
    let mut buffer = [0; 8];
    let whole = text::<2, 8>(&mut buffer).as_bytes();
    let end: usize = kani::any_where(|end| *end <= whole.len());
    let start: usize = kani::any_where(|start| *start <= end);
    assert_eq!(
        is_boundary(whole, start) && is_boundary(whole, end),
        start == end && is_boundary(whole, start)
            || start != end && std::str::from_utf8(&whole[start..end]).is_ok()
    );
}

/// Section arithmetic for any header, at any claimed size.
#[kani::proof]
#[kani::unwind(10)]
#[kani::stub(std::fmt::format, no_format)]
fn every_parsed_section_lies_inside_the_file() {
    let file: [u8; 2 * HEADER] = kani::any();
    let data = bytes(&file);
    if let Ok(layout) = parse_layout(data) {
        kani::cover!(layout.n_long > 0);
        assert!(layout.da.end <= layout.pilots_at);
        assert!(layout.pilots_at + 2 * layout.n_buckets <= layout.offsets_at);
        assert!(layout.offsets_at + 4 * (layout.n_slots + 1) <= layout.blob.start);
        assert_eq!(layout.blob.end, data.len());
    }
}
