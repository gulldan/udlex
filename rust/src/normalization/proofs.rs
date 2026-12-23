//! The byte scan never loses step with the characters, whatever its tables.

use super::*;
use crate::proofs::text;

#[kani::proof]
#[kani::unwind(14)]
fn the_scan_answers_for_every_character() {
    let mut buffer = [0; 12];
    let text = text::<3, 12>(&mut buffer);
    let (blocks, ascii): ([u64; 51], u128) = kani::any();
    let expected = !text.chars().any(|character| {
        let mut encoded = [0; 4];
        let encoded = character.encode_utf8(&mut encoded).as_bytes();
        match encoded {
            [byte] => ascii >> byte & 1 != 0,
            _ => blocks[usize::from(encoded[0] - 0xC2)] >> (encoded[1] & 0x3F) & 1 != 0,
        }
    });
    let scanned = none_flagged(text.as_bytes(), &blocks, |byte| ascii >> byte & 1 != 0);
    assert_eq!(scanned, expected);
}
