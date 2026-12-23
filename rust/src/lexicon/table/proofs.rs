//! Every unchecked read of the double array, the string table and the inline
//! codec, for all inputs up to the bound each proof names.

#![allow(
    dead_code,
    unused_imports,
    reason = "stubs are named only in attributes"
)]

use super::*;
use crate::proofs::{bytes, file, text, utf8};
use yada::unit::Unit;

#[kani::proof]
fn a_unit_offset_is_what_yada_decodes() {
    let unit: u32 = kani::any();
    kani::assume(unit >> 31 == 0);
    assert_eq!(da_offset(unit), Unit::from_u32(unit).offset());
}

/// How many units the array under proof has.
static mut UNITS: u64 = 0;

/// Stands for [`da_unit`] over any array of any size that
/// [`DoubleArray::new`] lets through. Assumed of `yada` 0.7, not proved: it
/// takes whole blocks of 256 units and checks this condition on each one.
unsafe fn any_validated_unit(_: &[u8], index: u32) -> u32 {
    let units = unsafe { UNITS };
    assert!(u64::from(index) < units);
    kani::any_where(|&unit: &u32| unit >> 31 != 0 || u64::from(da_offset(unit) ^ index) < units)
}

#[kani::proof]
#[kani::unwind(7)]
#[kani::stub(da_unit, any_validated_unit)]
fn a_walk_stays_inside_every_validated_array() {
    let blocks: u64 = kani::any_where(|&blocks| 0 < blocks && blocks <= u64::MAX / 256);
    unsafe { UNITS = blocks * 256 };
    let key: [u8; 5] = kani::any();
    let prefix = kani::any::<bool>().then(kani::any);
    let answer = da_search_units(&[], prefix, bytes(&key));
    kani::cover!(answer.is_some());
}

static mut BLOCK: [u32; 256] = [0; 256];

/// Stands for [`da_unit`] over one block of arbitrary units.
unsafe fn unit_of_block(_: &[u8], index: u32) -> u32 {
    unsafe { BLOCK[index as usize % 256] }
}

/// A rule's bucket walked apart answers what the joined key would.
#[kani::proof]
#[kani::unwind(5)]
#[kani::stub(da_unit, unit_of_block)]
fn a_prefix_walked_apart_answers_as_the_joined_key() {
    unsafe { BLOCK = kani::any() };
    let key: [u8; 3] = kani::any();
    let len: usize = kani::any_where(|len| *len < 3);
    let apart = da_search_units(&[], Some(key[0]), &key[1..=len]);
    kani::cover!(apart.is_some() && len == 2);
    assert_eq!(apart, da_search_units(&[], None, &key[..=len]));
}

#[kani::proof]
#[kani::unwind(6)]
fn an_assembled_key_is_the_prefix_then_the_key() {
    let buffer: [u8; 5] = kani::any();
    let key = bytes(&buffer);
    let prefix: u8 = kani::any();
    let mut stack = [MaybeUninit::<u8>::uninit(); 4];
    match assemble_key(prefix, key, &mut stack) {
        Some(joined) => {
            assert_eq!(joined.len(), key.len() + 1);
            assert_eq!(joined[0], prefix);
            assert_eq!(&joined[1..], key);
        }
        None => {
            assert!(key.len() + 1 > 4);
        }
    }
}

#[kani::proof]
#[kani::unwind(20)]
fn an_offset_pair_is_read_only_when_it_is_there() {
    let raw = bytes(file::<17>());
    let offsets = Offsets(Bytes::Static(raw));
    let index: usize = kani::any();
    let expected = index
        .checked_mul(4)
        .and_then(|start| raw.get(start..start.checked_add(8)?))
        .map(|pair| {
            (
                u32::from_le_bytes([pair[0], pair[1], pair[2], pair[3]]),
                u32::from_le_bytes([pair[4], pair[5], pair[6], pair[7]]),
            )
        });
    assert_eq!(offsets.pair(index), expected);
}

/// An index the loader accepts for a text delimits exactly its lines, so every
/// entry it yields is whole, valid text.
#[kani::proof]
#[kani::unwind(10)]
fn an_accepted_string_index_slices_text() {
    let buffer: &'static mut [u8; 8] = Box::leak(Box::new([0; 8]));
    let blob = text::<2, 8>(buffer).as_bytes();
    let index = file::<16>();
    let index = &index[..4 * kani::any_where::<usize, _>(|words| *words <= 4)];
    kani::assume(index_matches(index, blob));
    let strings = Strings::new(Bytes::Static(blob), Offsets(Bytes::Static(index)));
    let lines = blob.iter().filter(|&&byte| byte == b'\n').count();
    let unfinished = usize::from(blob.last().is_some_and(|&byte| byte != b'\n'));
    assert_eq!(strings.len(), lines + unfinished);
    let id: u64 = kani::any();
    match strings.entry(id) {
        Some(entry) => {
            kani::cover!(id == 1 && !entry.is_empty());
            assert!((id as usize) < strings.len());
            assert!(std::str::from_utf8(entry.as_bytes()).is_ok());
            assert!(!entry.as_bytes().contains(&b'\n'));
        }
        None => {
            assert!(id >= strings.len() as u64);
        }
    }
}

/// One spelling per value: no overflow, no second encoding of the same cut.
#[kani::proof]
#[kani::unwind(12)]
fn a_varint_has_one_spelling() {
    let (left, right): ([u8; 10], [u8; 10]) = kani::any();
    let (Some((a, a_len)), Some((b, b_len))) = (decode_varint(&left), decode_varint(&right)) else {
        return;
    };
    assert_eq!(a == b, left[..a_len] == right[..b_len]);
}

/// An acceptor of one key, spelled as `fst` writes it: a header, then every
/// node from the last, each a single transition with an explicit input byte.
/// A fixed array keeps the node kinds known to the solver.
static mut ACCEPTOR: [u8; 50] = [0; 50];

/// Whatever tail an acceptor spells, a hit is valid text, also when the cut
/// tears the letter and the tail completes it.
#[kani::proof]
#[kani::unwind(8)]
#[kani::stub(std::str::from_utf8, utf8)]
fn an_inline_hit_is_text() {
    let form = "é";
    let [lead, rest] = [0xC3, 0xA9];
    let (node, last) = (0b1100_0000, 0b1000_0000);
    for cut in 0..=2 {
        let [second, third]: [u8; 2] = kani::any();
        #[rustfmt::skip]
        let raw = [
            3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0x10, third, last, second, node, cut, node, SEP, node, rest, node, lead, node,
            1, 0, 0, 0, 0, 0, 0, 0, 29, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        // SAFETY: a proof has one thread and nothing else names the array.
        let raw: &'static [u8; 50] = unsafe {
            ACCEPTOR = raw;
            &*std::ptr::addr_of!(ACCEPTOR)
        };
        let fsa = fst::raw::Fst::new(Bytes::Static(raw)).unwrap();
        if let Some(lemma) = lookup_inline(&fsa, form) {
            kani::cover!(cut == 1 && !lemma.is_ascii());
            assert!(utf8(lemma.as_bytes()).is_ok());
        }
    }
}
