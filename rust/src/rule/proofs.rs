//! The packed layout for every value, and rule application for every cut.

use super::*;

#[kani::proof]
fn packing_is_lossless_and_refuses_what_does_not_fit() {
    let (cut, add, byte): (usize, u64, u8) = kani::any();
    let Some(case) = CaseAction::from_byte(byte) else {
        return;
    };
    assert_eq!(case.byte(), byte);
    match Rule::pack(cut, case, add) {
        Some(packed) => assert_eq!(Rule::unpack_checked(packed), Some(Rule { cut, add, case })),
        None => {
            assert!(cut > 0xFF || add >= 1 << 48);
        }
    }
}

#[kani::proof]
fn every_stored_word_unpacks_and_packs_back() {
    let packed: u64 = kani::any();
    let rule = Rule::unpack(packed);
    if Rule::unpack_checked(packed).is_some() {
        assert_eq!(Rule::pack(rule.cut, rule.case, rule.add), Some(packed));
    } else {
        assert_eq!(rule.case, CaseAction::Stop);
    }
}

/// Any stored numbers on a word with letters of every width.
#[kani::proof]
#[kani::unwind(12)]
fn a_rule_cuts_whole_characters_and_appends() {
    let form = "aж€😀";
    let suffix = if kani::any() { "ж" } else { "" };
    let rule = Rule {
        cut: kani::any(),
        add: kani::any(),
        case: CaseAction::Lower,
    };
    let kept = match rule.cut {
        0 => form,
        1 => "aж€",
        2 => "aж",
        3 => "a",
        _ => "",
    };
    let lemma = rule.apply(form, suffix);
    if rule.cut > 4 || kept.is_empty() && suffix.is_empty() {
        assert!(lemma.is_none());
    } else {
        let lemma = lemma.unwrap();
        assert_eq!(lemma.as_bytes().split_at(kept.len()).0, kept.as_bytes());
        assert_eq!(lemma.as_bytes().split_at(kept.len()).1, suffix.as_bytes());
    }
}
