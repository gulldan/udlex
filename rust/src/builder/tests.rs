#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]

use super::build_lexicon_required as build_lexicon;
use super::corpus::{Line, read_jsonl, scorable};
use super::input::{MAX_SOURCE_LINE_BYTES, for_each_line};
use super::sources::{entity_pairs, external_pairs, read_paradigm, training_signal};
use super::*;

fn write_jsonl(path: &std::path::Path, row: &serde_json::Value) {
    std::fs::write(path, format!("{row}\n")).unwrap();
}

/// The underscore convention: a marker against an ordinary form, a real
/// lemma when the form is an underscore itself.
#[test]
fn an_underscore_lemma_is_only_a_marker_for_other_forms() {
    assert!(!scorable("кот", "_"));
    assert!(!scorable("кот", ""));
    assert!(scorable("_", "_"));
    assert!(scorable("кот", "кот"));
}

/// Python's text mode translated `\r\n` and lone `\r`; the reader must
/// see the same rows either way.
#[test]
fn carriage_returns_are_line_breaks() {
    let directory = std::env::temp_dir().join(format!("udlex-crlf-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("zxx.tsv");
    std::fs::write(&path, b"cats\tcat\r\ndogs\tdog\rbirds\tbird\n").unwrap();
    let pairs = read_paradigm(&path, false).unwrap();
    std::fs::remove_dir_all(&directory).ok();
    assert_eq!(
        pairs,
        vec![
            ("cats".to_owned(), "cat".to_owned()),
            ("dogs".to_owned(), "dog".to_owned()),
            ("birds".to_owned(), "bird".to_owned()),
        ]
    );
}

/// Tables, entities and corpora all come through this reader.
#[test]
fn a_byte_order_mark_is_not_part_of_the_first_word() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("windows.tsv");
    std::fs::write(&path, "\u{feff}mice\tmouse\r\n\u{feff}geese\tgoose\r\n").unwrap();
    let mut rows = Vec::new();
    let read = for_each_line(&path, |_number, row| {
        rows.push(row.to_owned());
        Ok(())
    })
    .unwrap();
    assert_eq!(rows, ["mice\tmouse", "\u{feff}geese\tgoose"]);

    let file = crate::secure_fs::file_integrity(&path).unwrap();
    assert_eq!((read.size, read.sha256), (file.size, file.sha256));
}

#[test]
fn a_line_break_token_is_left_out_and_a_word_with_one_is_refused_at_its_line() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("train.jsonl");
    let from_spacy = r#"{"tokens": ["dogs", "\n"], "lemmas": ["dog", "\n"]}"#;
    std::fs::write(&path, from_spacy).unwrap();
    let (sentences, _) = read_jsonl_observed(&path, Some("xx_test")).unwrap();
    assert_eq!(pairs_from(&sentences).len(), 1);

    let damaged = r#"{"tokens": ["cats\r"], "lemmas": ["cat"]}"#;
    std::fs::write(&path, format!("{from_spacy}\n{damaged}\n")).unwrap();
    let refusal = read_jsonl_observed(&path, Some("xx_test"))
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("train.jsonl: line 2: "), "{refusal}");
    // Nothing is stored of a split that is only scored.
    assert_eq!(read_jsonl(&path).unwrap().len(), 2);
}

/// `UniMorph` ships `lemma <TAB> form`; the flag swaps the columns.
#[test]
fn column_order_follows_the_source() {
    let directory = std::env::temp_dir().join(format!("udlex-cols-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("zxx.tsv");
    std::fs::write(&path, "кот\tкотами\tINS;PL\n").unwrap();
    let swapped = read_paradigm(&path, true).unwrap();
    std::fs::remove_dir_all(&directory).ok();
    assert_eq!(swapped, vec![("котами".to_owned(), "кот".to_owned())]);
}

#[test]
fn malformed_paradigm_rows_report_their_source_line() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("bad.tsv");
    std::fs::write(&path, "cats\tcat\nmissing-column\n").unwrap();
    assert!(matches!(
        read_paradigm(&path, false),
        Err(Error::Paradigm { line: 2, .. })
    ));
    std::fs::write(&path, "cats\tcat\nname\tbad\0lemma\n").unwrap();
    assert!(matches!(
        read_paradigm(&path, false),
        Err(Error::Paradigm { line: 2, .. })
    ));
}

#[test]
fn legacy_paradigms_ignore_only_declared_compatibility_rows() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.tsv");
    std::fs::write(
        &path,
        "\n# upstream metadata\ncats\tcat\nmissing\t\nmissing\t \n \tlemma\n  \n\r\n",
    )
    .unwrap();
    assert_eq!(
        read_paradigm(&path, false).unwrap(),
        vec![("cats".to_owned(), "cat".to_owned())]
    );

    for payload in ["#not-a-comment\ncats\tcat\n", " # comment\ncats\tcat\n"] {
        std::fs::write(&path, payload).unwrap();
        assert!(matches!(
            read_paradigm(&path, false),
            Err(Error::Paradigm { line: 1, .. })
        ));
    }
}

#[test]
fn paradigm_rows_are_normalized_to_nfc() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("nfd.tsv");
    std::fs::write(&path, "cafe\u{301}s\tcafe\u{301}\n").unwrap();
    assert_eq!(
        read_paradigm(&path, false).unwrap(),
        vec![("cafés".to_owned(), "café".to_owned())]
    );
}

#[test]
fn overlong_source_lines_are_rejected_before_unbounded_allocation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("long.jsonl");
    std::fs::write(&path, vec![b'x'; MAX_SOURCE_LINE_BYTES + 1]).unwrap();
    assert!(matches!(
        read_jsonl(&path),
        Err(Error::LineTooLong { line: 1, .. })
    ));
}

#[test]
fn a_word_too_long_for_a_table_is_refused_with_its_line() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("words.tsv");
    let long = "a".repeat(65_536);
    for row in [format!("{long}\ta"), format!("a\t{long}")] {
        std::fs::write(&path, format!("cats\tcat\n{row}\n")).unwrap();
        let error = read_paradigm(&path, false).unwrap_err().to_string();
        assert!(
            error.contains("line 2") && error.ends_with("not 65536"),
            "{error}"
        );
    }
}

#[cfg(unix)]
#[test]
fn builder_inputs_never_follow_symlinks() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let outside = directory.path().join("outside.tsv");
    let linked = directory.path().join("linked.tsv");
    std::fs::write(&outside, "cats\tcat\n").unwrap();
    symlink(&outside, &linked).unwrap();
    assert!(matches!(
        read_paradigm(&linked, false),
        Err(Error::Io { .. })
    ));

    let paradigms = [Paradigm {
        label: "linked".to_owned(),
        path: linked,
        lemma_first: false,
        normalized_unique: false,
        expected: None,
    }];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &paradigms,
        entities: &[],
        name: "xx_linked",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };
    assert!(matches!(training_signal(&spec), Err(Error::Io { .. })));
}

#[test]
fn builder_rejects_an_authenticated_digest_that_does_not_match_parsed_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("authenticated.tsv");
    std::fs::write(&path, "cats\tcat\n").unwrap();
    let paradigms = [Paradigm {
        label: "authenticated".to_owned(),
        path,
        lemma_first: false,
        normalized_unique: true,
        expected: Some(crate::lexicon::FileIntegrity {
            size: 9,
            sha256: "0".repeat(64),
        }),
    }];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &paradigms,
        entities: &[],
        name: "xx_authenticated",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    assert!(matches!(
        training_signal(&spec),
        Err(Error::InputIntegrity { .. })
    ));
}

#[cfg(unix)]
#[test]
fn builder_detects_a_regular_path_swap_after_descriptor_open() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("source.tsv");
    let opened = directory.path().join("opened.tsv");
    std::fs::write(&path, "cats\tcat\n").unwrap();

    let result = for_each_line(&path, |_line, _text| {
        std::fs::rename(&path, &opened).unwrap();
        std::fs::write(&path, "dogs\tdog\n").unwrap();
        Ok(())
    });

    assert!(matches!(result, Err(Error::Io { .. })));
}

#[test]
fn training_source_exclusion_uses_identity_not_label_substrings() {
    let directory = tempfile::tempdir().unwrap();
    let foobar = directory.path().join("foobar.tsv");
    let foo = directory.path().join("foo.tsv");
    std::fs::write(&foobar, "cats\tcat\n").unwrap();
    std::fs::write(&foo, "dogs\tdog\n").unwrap();
    let paradigms = vec![
        Paradigm {
            label: "foobar".to_owned(),
            path: foobar,
            lemma_first: false,
            normalized_unique: false,
            expected: None,
        },
        Paradigm {
            label: "foo".to_owned(),
            path: foo,
            lemma_first: false,
            normalized_unique: false,
            expected: None,
        },
    ];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &paradigms,
        entities: &[],
        name: "xx_test",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };
    let signal = training_signal(&spec).unwrap().unwrap();
    assert_eq!(signal.paradigm_index, Some(0));
    assert_eq!(
        external_pairs(&spec, signal.paradigm_index)
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        vec![("dogs".to_owned(), "dog".to_owned())]
    );
}

#[test]
fn earlier_external_source_owns_conflicting_forms() {
    let directory = tempfile::tempdir().unwrap();
    let preferred = directory.path().join("preferred.tsv");
    let fallback = directory.path().join("fallback.tsv");
    std::fs::write(&preferred, "axes\taxis\naxes\taxe\ncats\tcat\n").unwrap();
    std::fs::write(&fallback, "axes\tax\naxes\tax\naxes\tax\ndogs\tdog\n").unwrap();
    let paradigms = vec![
        Paradigm {
            label: "preferred".to_owned(),
            path: preferred,
            lemma_first: false,
            normalized_unique: false,
            expected: None,
        },
        Paradigm {
            label: "fallback".to_owned(),
            path: fallback,
            lemma_first: false,
            normalized_unique: false,
            expected: None,
        },
    ];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &paradigms,
        entities: &[],
        name: "xx_test",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    assert_eq!(
        external_pairs(&spec, None)
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        vec![
            ("axes".to_owned(), "axe".to_owned()),
            ("cats".to_owned(), "cat".to_owned()),
            ("dogs".to_owned(), "dog".to_owned()),
        ]
    );
}

#[test]
fn later_source_frequency_cannot_flip_an_earlier_ambiguous_form() {
    let directory = tempfile::tempdir().unwrap();
    let preferred = directory.path().join("preferred.tsv");
    let fallback = directory.path().join("fallback.tsv");
    std::fs::write(&preferred, "axes\taxis\naxes\taxe\n").unwrap();
    std::fs::write(&fallback, "other-a\taxis\nother-b\taxis\nother-c\taxis\n").unwrap();
    let paradigms = vec![
        Paradigm {
            label: "preferred".to_owned(),
            path: preferred,
            lemma_first: false,
            normalized_unique: false,
            expected: None,
        },
        Paradigm {
            label: "fallback".to_owned(),
            path: fallback,
            lemma_first: false,
            normalized_unique: false,
            expected: None,
        },
    ];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &paradigms,
        entities: &[],
        name: "xx_test",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    let merged = external_pairs(&spec, None).unwrap();
    assert_eq!(merged.get("axes").map(String::as_str), Some("axe"));
}

#[test]
fn external_rewrites_preserve_strong_unicode_scripts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("arabic.tsv");
    std::fs::write(
        &path,
        concat!(
            "għoxorَيْ\tعشر\n",
            "الكتب\tكِتَاب\n",
            "كَتَبُوا!\tكَتَب\n",
            "123\t456\n",
            "Latinعربي\tLatinعربي\n",
        ),
    )
    .unwrap();
    let paradigms = [Paradigm {
        label: "arabic".to_owned(),
        path,
        lemma_first: false,
        normalized_unique: false,
        expected: None,
    }];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &paradigms,
        entities: &[],
        name: "ar_test",
        language: "Arabic",
        iso639_3: "ara",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    let merged = external_pairs(&spec, None).unwrap();
    assert_eq!(merged.get("الكتب").map(String::as_str), Some("كِتَاب"));
    assert_eq!(merged.get("كَتَبُوا!").map(String::as_str), Some("كَتَب"));
    assert_eq!(
        merged.get("Latinعربي").map(String::as_str),
        Some("Latinعربي")
    );
    assert!(!merged.contains_key("għoxorَيْ"));
    assert!(!merged.contains_key("123"));
}

#[test]
fn japanese_han_and_kana_are_one_compatible_writing_system() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("japanese.tsv");
    std::fs::write(
        &path,
        "食べた\t食べる\nカタカナ\tかたかな\n東京へ\t東京\nTokyo\t東京\n",
    )
    .unwrap();
    let paradigms = [Paradigm {
        label: "japanese".to_owned(),
        path,
        lemma_first: false,
        normalized_unique: false,
        expected: None,
    }];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &paradigms,
        entities: &[],
        name: "ja_test",
        language: "Japanese",
        iso639_3: "jpn",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    let merged = external_pairs(&spec, None).unwrap();
    assert_eq!(merged.get("食べた").map(String::as_str), Some("食べる"));
    assert_eq!(merged.get("カタカナ").map(String::as_str), Some("かたかな"));
    assert_eq!(merged.get("東京へ").map(String::as_str), Some("東京"));
    assert!(!merged.contains_key("Tokyo"));
}

#[test]
fn authenticated_import_skips_a_cross_script_semantic_mismatch() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("strict.tsv");
    std::fs::write(&path, "għoxorَيْ\tعشر\n").unwrap();
    let paradigms = [Paradigm {
        label: "strict".to_owned(),
        path,
        lemma_first: false,
        normalized_unique: true,
        expected: None,
    }];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &paradigms,
        entities: &[],
        name: "ar_test",
        language: "Arabic",
        iso639_3: "ara",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    assert!(external_pairs(&spec, None).unwrap().is_empty());
}

#[test]
fn normalized_unique_fast_path_validates_its_explicit_contract() {
    let directory = tempfile::tempdir().unwrap();
    for (name, payload, expected) in [
        ("blank", "\na\tA\n", "expected at least two"),
        (
            "empty-field",
            "a\t\n",
            "first two columns must be non-empty",
        ),
        ("unsorted", "b\tB\na\tA\n", "strictly sorted and unique"),
        ("not-nfc", "e\u{301}\tlemma\n", "must already be NFC"),
    ] {
        let path = directory.path().join(format!("{name}.tsv"));
        std::fs::write(&path, payload).unwrap();
        let paradigms = [Paradigm {
            label: name.to_owned(),
            path,
            lemma_first: false,
            normalized_unique: true,
            expected: None,
        }];
        let spec = Spec {
            destination: directory.path(),
            train: None,
            dev: None,
            test: None,
            paradigms: &paradigms,
            entities: &[],
            name: "xx_test",
            language: "Test",
            iso639_3: "zxx",
            span_case: None,
            span_multiword: None,
            entity_lower: false,
            compound_marker: None,
            token_case: None,
            lemma_adapter: false,
            context_keys: false,
            guesser: false,
            phrases: &[],
            proper_noun_threshold: None,
        };

        assert!(matches!(
            external_pairs(&spec, None),
            Err(Error::Paradigm { message, .. }) if message.contains(expected)
        ));
    }

    let path = directory.path().join("valid-combining.tsv");
    std::fs::write(&path, "Na\u{331}mg\u{331}is\tname\n").unwrap();
    let paradigms = [Paradigm {
        label: "valid-combining".to_owned(),
        path,
        lemma_first: false,
        normalized_unique: true,
        expected: None,
    }];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &paradigms,
        entities: &[],
        name: "xx_test",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };
    assert_eq!(
        external_pairs(&spec, None)
            .unwrap()
            .get("Na\u{331}mg\u{331}is")
            .map(String::as_str),
        Some("name")
    );
}

#[test]
fn entity_sources_fail_closed_on_conflicting_inflections() {
    let directory = tempfile::tempdir().unwrap();
    let preferred = directory.path().join("preferred-entities.tsv");
    let fallback = directory.path().join("fallback-entities.tsv");
    std::fs::write(
        &preferred,
        "New York\tNew York\tinflection\nWarsaw Pacts\tWarsaw Pact\tinflection\n",
    )
    .unwrap();
    std::fs::write(
        &fallback,
        "Ile de Paris\tIle de Paris\tidentity\nNew York\tNew York City\tinflection\nWarsaw Pacts\tWarsaw Pacts\tidentity\n",
    )
    .unwrap();
    let entities = vec![
        Paradigm {
            label: "preferred".to_owned(),
            path: preferred,
            lemma_first: false,
            normalized_unique: false,
            expected: None,
        },
        Paradigm {
            label: "fallback".to_owned(),
            path: fallback,
            lemma_first: false,
            normalized_unique: false,
            expected: None,
        },
    ];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &[],
        entities: &entities,
        name: "xx_test",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    assert_eq!(
        entity_pairs(&spec, &[]).unwrap(),
        vec![
            ("New York".to_owned(), "New York".to_owned()),
            ("New York".to_owned(), "New York City".to_owned()),
            ("Warsaw Pacts".to_owned(), "Warsaw Pacts".to_owned()),
            ("Ile de Paris".to_owned(), "Ile de Paris".to_owned()),
        ]
    );
}

#[test]
fn entity_inflections_fall_back_to_identity_across_scripts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("entities.tsv");
    std::fs::write(
        &path,
        "għoxorَيْ عشرين\tعشر عشرين\tinflection\nكَتَبُوا! فِيهَا\tكَتَب فِيهَا\tinflection\n",
    )
    .unwrap();
    let entities = [Paradigm {
        label: "entities".to_owned(),
        path,
        lemma_first: false,
        normalized_unique: false,
        expected: None,
    }];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &[],
        entities: &entities,
        name: "ar_test",
        language: "Arabic",
        iso639_3: "ara",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    assert_eq!(
        entity_pairs(&spec, &[]).unwrap(),
        vec![
            ("għoxorَيْ عشرين".to_owned(), "għoxorَيْ عشرين".to_owned()),
            ("كَتَبُوا! فِيهَا".to_owned(), "كَتَب فِيهَا".to_owned()),
        ]
    );
}

#[test]
fn entity_identity_protection_dominates_inflections_in_either_source_order() {
    let directory = tempfile::tempdir().unwrap();
    let identity = directory.path().join("identity.tsv");
    let inflection = directory.path().join("inflection.tsv");
    std::fs::write(&identity, "Shared Name\tShared Name\tidentity\n").unwrap();
    std::fs::write(&inflection, "Shared Name\tShare Name\tinflection\n").unwrap();

    for (first, second) in [(&identity, &inflection), (&inflection, &identity)] {
        let entities = [
            Paradigm {
                label: "first".to_owned(),
                path: first.clone(),
                lemma_first: false,
                normalized_unique: false,
                expected: None,
            },
            Paradigm {
                label: "second".to_owned(),
                path: second.clone(),
                lemma_first: false,
                normalized_unique: false,
                expected: None,
            },
        ];
        let spec = Spec {
            destination: directory.path(),
            train: None,
            dev: None,
            test: None,
            paradigms: &[],
            entities: &entities,
            name: "xx_test",
            language: "Test",
            iso639_3: "zxx",
            span_case: None,
            span_multiword: None,
            entity_lower: false,
            compound_marker: None,
            token_case: None,
            lemma_adapter: false,
            context_keys: false,
            guesser: false,
            phrases: &[],
            proper_noun_threshold: None,
        };

        assert_eq!(
            entity_pairs(&spec, &[]).unwrap(),
            vec![("Shared Name".to_owned(), "Shared Name".to_owned())]
        );
    }
}

#[test]
fn single_word_source_rows_yield_to_the_corpus_that_claims_them() {
    // Measured policy, not a heuristic: a source row that contradicts a corpus
    // `PROPN` is reduced to identity together with it, so the annotated rewrite
    // is destroyed. Where no corpus `PROPN` claims the surface there is nothing
    // to destroy, and those rows are the gate's gain.
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("entities.tsv");
    std::fs::write(
        &path,
        "Parises\tParis\tinflection\nOpenAI\tOpenAI\tidentity\nNew Yorkses\tNew York\tinflection\n",
    )
    .unwrap();
    let entities = [Paradigm {
        label: "entities".to_owned(),
        path,
        lemma_first: false,
        normalized_unique: false,
        expected: None,
    }];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &[],
        entities: &entities,
        name: "xx_test",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    let claimed = [("Parises".to_owned(), "Paris".to_owned())];
    assert_eq!(
        entity_pairs(&spec, &claimed).unwrap(),
        vec![
            ("OpenAI".to_owned(), "OpenAI".to_owned()),
            ("New Yorkses".to_owned(), "New York".to_owned()),
        ]
    );
    assert_eq!(
        entity_pairs(&spec, &[]).unwrap(),
        vec![
            ("Parises".to_owned(), "Paris".to_owned()),
            ("OpenAI".to_owned(), "OpenAI".to_owned()),
            ("New Yorkses".to_owned(), "New York".to_owned()),
        ]
    );
}

#[test]
fn corpus_claims_are_matched_on_the_normalization_the_reducer_uses() {
    // The corpus keeps whatever spelling the treebank shipped, while entity
    // tables pair the two sides only after NFC. Comparing the raw corpus form
    // would admit this row and let it destroy the corpus rewrite downstream.
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("entities.tsv");
    std::fs::write(&path, "\u{c5}ngstr\u{f6}m\tAngstrom\tinflection\n").unwrap();
    let entities = [Paradigm {
        label: "entities".to_owned(),
        path,
        lemma_first: false,
        normalized_unique: false,
        expected: None,
    }];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &[],
        entities: &entities,
        name: "xx_test",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    let decomposed = [(
        "A\u{30a}ngstro\u{308}m".to_owned(),
        "A\u{30a}ngstro\u{308}m".to_owned(),
    )];
    assert_eq!(
        entity_pairs(&spec, &decomposed).unwrap(),
        [] as [(std::string::String, std::string::String); 0]
    );
}

#[test]
fn legacy_or_dishonest_entity_rows_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let legacy = directory.path().join("legacy.tsv");
    std::fs::write(&legacy, "London\tOther\n").unwrap();
    let sources = [Paradigm {
        label: "legacy".to_owned(),
        path: legacy,
        lemma_first: false,
        normalized_unique: false,
        expected: None,
    }];
    let spec = Spec {
        destination: directory.path(),
        train: None,
        dev: None,
        test: None,
        paradigms: &[],
        entities: &sources,
        name: "xx_test",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };
    assert!(matches!(
        entity_pairs(&spec, &[]),
        Err(Error::Paradigm { message, .. }) if message.contains("semantics")
    ));

    std::fs::write(&sources[0].path, "London\tOther\tidentity\n").unwrap();
    assert!(matches!(
        entity_pairs(&spec, &[]),
        Err(Error::Paradigm { message, .. }) if message.contains("preserve")
    ));

    std::fs::write(&sources[0].path, "London\tLondon\tGPE\n").unwrap();
    assert!(matches!(
        entity_pairs(&spec, &[]),
        Err(Error::Paradigm { message, .. })
            if message.contains("GPE") && message.contains("\"identity\" or \"inflection\"")
    ));
}

#[test]
fn a_text_without_dev_ships_everything_it_teaches() {
    let temporary = tempfile::tempdir().unwrap();
    let train = temporary.path().join("train.jsonl");
    let forms: Vec<String> = (0..300).map(|index| format!("word{index:04}s")).collect();
    // A narrow majority for a rule is still what the text teaches.
    let lemmas: Vec<&str> = (0..13)
        .cycle()
        .zip(&forms)
        .map(|(turn, form)| form.strip_suffix('s').filter(|_| turn < 7).unwrap_or(form))
        .collect();
    let row = serde_json::json!({"tokens": forms, "lemmas": lemmas});
    std::fs::write(&train, format!("{row}\n")).unwrap();
    let destination = temporary.path().join("xx_no_dev");
    let spec = Spec {
        destination: &destination,
        train: Some(&train),
        dev: None,
        test: None,
        paradigms: &[],
        entities: &[],
        name: "xx_no_dev",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    let built = build_lexicon(&spec).unwrap();
    assert_eq!(built.selected_on, None);
    assert_eq!(built.variant, Variant::Full.name());
    assert!(!built.tuned_on_dev);
    assert_eq!(built.thresholds, (0.0, 0.0));
}

/// The sentence reader keeps unannotated positions as rows without a
/// lemma and drops nothing, exactly like the reference's `graded_rows`.
#[test]
fn graded_rows_keep_unannotated_positions() {
    let sentences = vec![Line {
        tokens: vec!["Коты".to_owned(), "спят".to_owned(), "_".to_owned()],
        lemmas: Some(vec![Some("кот".to_owned()), None, Some("_".to_owned())]),
        upos: Some(vec![Some("NOUN".to_owned()), Some("VERB".to_owned()), None]),
    }];
    let rows = graded_rows(&sentences);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].lemma.as_deref(), Some("кот"));
    assert!(rows[0].sentence_initial);
    assert_eq!(rows[1].lemma, None);
    // `_` against the form `_` is a real lemma, not a marker.
    assert_eq!(rows[2].lemma.as_deref(), Some("_"));

    let pairs = pairs_from(&sentences);
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].form, "Коты");
}

#[test]
fn misaligned_annotation_arrays_fail_at_the_source_line() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("bad.jsonl");
    std::fs::write(
        &path,
        r#"{"tokens":["cats","dogs"],"lemmas":["cat"],"upos":["NOUN","NOUN"]}
"#,
    )
    .unwrap();
    assert!(matches!(
        read_jsonl(&path),
        Err(Error::Alignment {
            line: 1,
            field: "lemmas",
            tokens: 2,
            found: 1,
            ..
        })
    ));
}

#[test]
fn corpus_jsonl_accepts_position_level_null_upos() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("nullable-upos.jsonl");
    std::fs::write(
        &path,
        "{\"tokens\":[\"word\"],\"lemmas\":[\"word\"],\"upos\":[null]}\n",
    )
    .unwrap();

    let sentences = read_jsonl(&path).unwrap();

    assert_eq!(sentences[0].upos, Some(vec![None]));
}

#[test]
fn invalid_utf8_is_not_collapsed_to_a_replacement_character() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("bad.tsv");
    std::fs::write(&path, b"cat\tcat\n\xff\tbad\n").unwrap();
    assert!(matches!(
        read_paradigm(&path, false),
        Err(Error::Encoding { .. })
    ));
}

#[test]
fn losing_the_last_source_publishes_identity_for_new_readers() {
    let temporary = tempfile::tempdir().unwrap();
    let destination = temporary.path().join("xx_stale");
    let train = temporary.path().join("train.jsonl");
    std::fs::write(
        &train,
        "{\"tokens\":[\"Cats\"],\"lemmas\":[\"cat\"],\"upos\":[\"NOUN\"]}\n",
    )
    .unwrap();
    let spec = Spec {
        destination: &destination,
        train: Some(&train),
        dev: None,
        test: None,
        paradigms: &[],
        entities: &[],
        name: "xx_stale",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };
    build_lexicon(&spec).unwrap();
    let old = crate::lexicon::Lexicon::open(&destination).unwrap();
    assert_eq!(old.lemma("Cats", false), "cat");
    let no_op = crate::lexicon::compile(&destination).unwrap();
    assert!(!no_op.from_sources);

    std::fs::write(&train, "").unwrap();
    let identity = build_lexicon(&spec).unwrap();
    assert_eq!(identity.source, "identity/no-signal");
    assert_eq!(identity.training_tokens, 0);
    assert_eq!(identity.variant, Variant::Identity.name());
    assert_eq!(identity.selected_on, None);
    assert_eq!(identity.gold_tokens, None);
    assert!(destination.join("current").is_file());
    let replacement = crate::lexicon::Lexicon::open(&destination).unwrap();
    assert_eq!(replacement.lemma("Cats", false), "Cats");
    assert_eq!(old.lemma("Cats", false), "cat");
}

#[test]
fn no_common_signal_keeps_entities_and_never_opens_dev_or_test() {
    let temporary = tempfile::tempdir().unwrap();
    let destination = temporary.path().join("xx_entity_identity");
    let dev = temporary.path().join("invalid-dev.jsonl");
    let test = temporary.path().join("invalid-test.jsonl");
    let entities = temporary.path().join("entities.tsv");
    std::fs::write(&dev, "this is deliberately not JSON\n").unwrap();
    std::fs::write(&test, "this is deliberately not JSON either\n").unwrap();
    std::fs::write(
        &entities,
        "Open AI\tOpen AI\tidentity\nNew Yorkses\tNew York\tinflection\n",
    )
    .unwrap();
    let entity_sources = [Paradigm {
        label: "entities/test".to_owned(),
        path: entities,
        lemma_first: false,
        normalized_unique: false,
        expected: None,
    }];
    let spec = Spec {
        destination: &destination,
        train: None,
        dev: Some(&dev),
        test: Some(&test),
        paradigms: &[],
        entities: &entity_sources,
        name: "xx_entity_identity",
        language: "Test",
        iso639_3: "eng",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    let built = build_lexicon(&spec).unwrap();
    assert_eq!(built.source, "identity/no-signal");
    assert_eq!(built.training_tokens, 0);
    assert_eq!(built.thresholds, (0.0, 0.0));
    assert!(!built.tuned_on_dev);
    assert_eq!(built.variant, Variant::Identity.name());
    assert_eq!(built.selected_on, None);
    assert_eq!(built.gold_tokens, None);
    assert_eq!(built.accuracy, None);
    assert_eq!(built.baseline, None);
    assert_eq!(built.beats_baseline, None);
    assert_eq!(
        built
            .entries
            .iter()
            .filter(|(name, _)| name != "entities" && name != "strings")
            .map(|(_, count)| *count)
            .sum::<usize>(),
        0
    );
    assert!(
        built
            .entries
            .iter()
            .any(|(name, count)| name == "entities" && *count >= 2)
    );
    assert_eq!(
        built
            .observed_inputs
            .iter()
            .map(|input| input.role)
            .collect::<Vec<_>>(),
        vec!["entity"]
    );

    let lexicon = crate::lexicon::Lexicon::open(&destination).unwrap();
    let options = crate::probe::Options::default().entity_lookup();
    assert_eq!(
        lexicon.lemma_with_info("New Yorkses", false, options).lemma,
        "New York"
    );
    assert_eq!(lexicon.lemma("ordinary", false), "ordinary");
}

#[test]
fn span_conventions_round_trip_from_spec_through_metadata_to_the_probe() {
    let temporary = tempfile::tempdir().unwrap();
    let destination = temporary.path().join("xx_conventions");
    let entities = temporary.path().join("entities.tsv");
    // A multiword row: single-word source rows are not admitted by policy.
    std::fs::write(&entities, "CNN'ler kanalı\tcnn kanal\tinflection\n").unwrap();
    let entity_sources = [Paradigm {
        label: "entities/test".to_owned(),
        path: entities,
        lemma_first: false,
        normalized_unique: false,
        expected: None,
    }];
    let spec = Spec {
        destination: &destination,
        train: None,
        dev: None,
        test: None,
        paradigms: &[],
        entities: &entity_sources,
        name: "xx_conventions",
        language: "Test",
        iso639_3: "eng",
        span_case: Some("verbatim"),
        span_multiword: Some("compose"),
        entity_lower: false,
        compound_marker: None,
        token_case: Some("surface"),
        lemma_adapter: true,
        context_keys: true,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };
    let built = build_lexicon(&spec).unwrap();
    let meta_path = destination
        .join(".generations")
        .join(&built.generation)
        .join("meta.json");
    let meta: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(meta_path).unwrap()).unwrap();
    assert_eq!(meta.get("lemma_adapter"), Some(&serde_json::json!(true)));
    assert_eq!(meta.get("context_keys"), Some(&serde_json::json!(true)));

    let lexicon = crate::lexicon::Lexicon::open(&destination).unwrap();
    let conventions = lexicon.span_conventions();
    assert!(!conventions.case_transfer);
    assert_eq!(conventions.multiword, crate::format::SpanMultiword::Compose);
    // The stamp turns the token case convention on; spans never consult it.
    assert!(lexicon.surface_case());

    // Behavioural check through the span path: the entity value keeps its
    // stored lowercase spelling instead of inheriting the surface casing.
    let options = crate::probe::Options::default().entity_lookup();
    let answer = lexicon.lemma_span_with_info(
        "CNN'ler kanalı",
        &["CNN'ler", "kanalı"],
        None,
        false,
        options,
    );
    assert_eq!(answer.lemma, "cnn kanal");
    assert_eq!(answer.source, crate::probe::Source::Entity);

    // A build that does not stamp the conventions opens with the defaults.
    let plain_destination = temporary.path().join("xx_plain");
    let plain = Spec {
        destination: &plain_destination,
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        name: "xx_plain",
        ..spec
    };
    build_lexicon(&plain).unwrap();
    let plain_lexicon = crate::lexicon::Lexicon::open(&plain_destination).unwrap();
    assert_eq!(
        plain_lexicon.span_conventions(),
        crate::probe::SpanConventions::default()
    );
    assert!(!plain_lexicon.surface_case());
}

#[test]
fn test_data_never_selects_the_shipped_variant() {
    let temporary = tempfile::tempdir().unwrap();
    let train = temporary.path().join("train.jsonl");
    let test = temporary.path().join("test.jsonl");
    std::fs::write(
        &train,
        "{\"tokens\":[\"Cats\"],\"lemmas\":[\"cat\"],\"upos\":[\"NOUN\"]}\n",
    )
    .unwrap();
    // Copying wins on this deliberately hostile test set.  It may change
    // the reported score, but it must not make the builder select an
    // identity/table subset on the data it later reports.
    std::fs::write(
        &test,
        "{\"tokens\":[\"Cats\"],\"lemmas\":[\"Cats\"],\"upos\":[\"NOUN\"]}\n",
    )
    .unwrap();
    let destination = temporary.path().join("xx_no_test_selection");
    let spec = Spec {
        destination: &destination,
        train: Some(&train),
        dev: None,
        test: Some(&test),
        paradigms: &[],
        entities: &[],
        name: "xx_no_test_selection",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    let built = build_lexicon(&spec).unwrap();
    assert_eq!(built.variant, Variant::Full.name());
    assert_eq!(built.selected_on, None);
    assert_eq!(built.beats_baseline, Some(false));
    assert_eq!(
        crate::lexicon::Lexicon::open(&destination)
            .unwrap()
            .lemma("Cats", false),
        "cat"
    );
}

#[test]
#[allow(clippy::too_many_lines)] // two Spec fields pushed it past the limit
fn dev_proper_nouns_arrive_only_after_selection_and_test_never_trains() {
    let temporary = tempfile::tempdir().unwrap();
    let train = temporary.path().join("train.jsonl");
    let dev_proper = temporary.path().join("dev-proper.jsonl");
    let dev_common = temporary.path().join("dev-common.jsonl");
    let test = temporary.path().join("test.jsonl");
    let entities = temporary.path().join("entities.tsv");
    write_jsonl(
        &train,
        &serde_json::json!({
            "tokens": ["cats", "Berlins", "Ambigs", "Ambigs"],
            "lemmas": ["cat", "Berlin", "Ambig", "Other"],
            "upos": ["NOUN", "PROPN", "PROPN", "PROPN"]
        }),
    );
    let dev_tokens = ["Parises", "Anchors"];
    let dev_lemmas = ["Paris", "Anchor"];
    write_jsonl(
        &dev_proper,
        &serde_json::json!({
            "tokens": dev_tokens,
            "lemmas": dev_lemmas,
            "upos": ["PROPN", "PROPN"]
        }),
    );
    write_jsonl(
        &dev_common,
        &serde_json::json!({
            "tokens": dev_tokens,
            "lemmas": dev_lemmas,
            "upos": ["NOUN", "NOUN"]
        }),
    );
    write_jsonl(
        &test,
        &serde_json::json!({
            "tokens": ["Londons"],
            "lemmas": ["London"],
            "upos": ["PROPN"]
        }),
    );
    std::fs::write(
        &entities,
        "Anchors\tAnchors\tidentity\nBerlins\tBerlins\tidentity\n",
    )
    .unwrap();
    let entity_sources = [Paradigm {
        label: "entities/test".to_owned(),
        path: entities,
        lemma_first: false,
        normalized_unique: false,
        expected: None,
    }];

    let proper_destination = temporary.path().join("xx_dev_proper");
    let common_destination = temporary.path().join("xx_dev_common");
    let proper_spec = Spec {
        destination: &proper_destination,
        train: Some(&train),
        dev: Some(&dev_proper),
        test: Some(&test),
        paradigms: &[],
        entities: &entity_sources,
        name: "xx_dev_proper",
        language: "Test",
        iso639_3: "eng",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };
    let common_spec = Spec {
        destination: &common_destination,
        dev: Some(&dev_common),
        name: "xx_dev_common",
        ..proper_spec
    };
    let proper = build_lexicon(&proper_spec).unwrap();
    let common = build_lexicon(&common_spec).unwrap();

    // UPOS changes only the entity evidence here: with fewer than 50 PROPN
    // rows it cannot select another proper-noun threshold. Common dev forms,
    // lemmas and every selection outcome remain exactly equal.
    assert_eq!(proper.variant, common.variant);
    assert_eq!(proper.thresholds, common.thresholds);
    assert_eq!(proper.selected_on, common.selected_on);
    assert_eq!(proper.traffic, common.traffic);

    let options = crate::probe::Options::default().entity_lookup();
    let proper_lexicon = crate::lexicon::Lexicon::open(&proper_destination).unwrap();
    let common_lexicon = crate::lexicon::Lexicon::open(&common_destination).unwrap();
    for (surface, lemma) in [("Berlins", "Berlin"), ("Parises", "Paris")] {
        let answer = proper_lexicon.lemma_with_info(surface, false, options);
        assert_eq!(answer.lemma, lemma);
        assert_eq!(answer.source, crate::probe::Source::Entity);
    }
    assert_eq!(
        common_lexicon
            .lemma_with_info("Parises", false, options)
            .source,
        crate::probe::Source::Identity
    );
    // Ambiguous train PROPN evidence still protects itself. `Berlins` above
    // shows the guard doing its work end to end: the source carries a
    // single-word identity row for it, and because the train split claims that
    // surface the row never enters, so the annotated rewrite survives.
    let ambiguous = proper_lexicon.lemma_with_info("Ambigs", false, options);
    assert_eq!(ambiguous.lemma, "Ambigs");
    assert_eq!(ambiguous.source, crate::probe::Source::Entity);
    // The guard is the training signal, which is all that exists when sources
    // are read; development proper nouns only arrive after selection. A source
    // row about a surface only the dev split knows is therefore still admitted
    // and still dominates. The measured gate buys back the train collisions,
    // not these, and comes out ahead anyway.
    let anchors = proper_lexicon.lemma_with_info("Anchors", false, options);
    assert_eq!(anchors.lemma, "Anchors");
    assert_eq!(anchors.source, crate::probe::Source::Entity);
    for lexicon in [&proper_lexicon, &common_lexicon] {
        assert_eq!(
            lexicon.lemma_with_info("Londons", false, options).source,
            crate::probe::Source::Identity
        );
    }
}

#[test]
fn corpus_proper_nouns_use_the_common_script_guard() {
    assert_eq!(
        guarded_proper_nouns(
            vec![
                ("كَتَبُوا!".to_owned(), "كَتَب".to_owned()),
                ("għoxorَيْ".to_owned(), "عشر".to_owned()),
                ("Latinعربي".to_owned(), "Latinعربي".to_owned()),
            ],
            "ara",
        ),
        vec![
            ("كَتَبُوا!".to_owned(), "كَتَب".to_owned()),
            ("għoxorَيْ".to_owned(), "għoxorَيْ".to_owned()),
            ("Latinعربي".to_owned(), "Latinعربي".to_owned()),
        ]
    );
}

#[test]
fn compiled_entities_keep_exact_and_lowercase_namespaces_separate() {
    let temporary = tempfile::tempdir().unwrap();
    let train = temporary.path().join("train.jsonl");
    let entities = temporary.path().join("entities.tsv");
    std::fs::write(
        &train,
        "{\"tokens\":[\"cats\"],\"lemmas\":[\"cat\"],\"upos\":[\"NOUN\"]}\n",
    )
    .unwrap();
    std::fs::write(
        &entities,
        "2 2\t2 2\tidentity\nOpen AI\tOpen AI\tidentity\n",
    )
    .unwrap();
    let destination = temporary.path().join("xx_entity_case");
    let entity_sources = [Paradigm {
        label: "entities/test".to_owned(),
        path: entities,
        lemma_first: false,
        normalized_unique: false,
        expected: None,
    }];
    let spec = Spec {
        destination: &destination,
        train: Some(&train),
        dev: None,
        test: None,
        paradigms: &[],
        entities: &entity_sources,
        name: "xx_entity_case",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };
    build_lexicon(&spec).unwrap();
    let lexicon = crate::lexicon::Lexicon::open(&destination).unwrap();

    let exact = lexicon.lemma_with_info(
        "Open AI",
        false,
        crate::probe::Options::default().entity_lookup(),
    );
    assert_eq!(exact.lemma, "Open AI");
    assert_eq!(exact.source, crate::probe::Source::Entity);

    let case_sensitive_miss = lexicon.lemma_with_info(
        "OPEN AI",
        false,
        crate::probe::Options::default().entity_lookup(),
    );
    assert_eq!(case_sensitive_miss.source, crate::probe::Source::Identity);

    let folded = lexicon.lemma_with_info(
        "OPEN AI",
        false,
        crate::probe::Options {
            use_entities_lower: true,
            ..crate::probe::Options::default().entity_lookup()
        },
    );
    assert_eq!(folded.lemma, "Open AI");
    assert_eq!(folded.source, crate::probe::Source::EntityLower);

    // Stored keys are `0<exact>` and `1<lower>`. A raw surface that happens
    // to equal either internal key must remain a miss; the removed legacy
    // unprefixed fallback used to turn both of these into false entity hits.
    for surface in ["02 2", "12 2", "0Open AI", "1open ai"] {
        let collision = lexicon.lemma_with_info(
            surface,
            false,
            crate::probe::Options::default().entity_lookup(),
        );
        assert_eq!(collision.lemma, surface);
        assert_eq!(
            collision.source,
            crate::probe::Source::Identity,
            "{surface}"
        );
    }

    let protected = lexicon.lemma_with_info(
        "Open AI",
        false,
        crate::probe::Options {
            protected: true,
            ..crate::probe::Options::default().entity_lookup()
        },
    );
    assert_eq!(protected.lemma, "Open AI");
    assert_eq!(protected.source, crate::probe::Source::Protected);
}

#[test]
fn identical_builds_reuse_one_content_addressed_generation() {
    let temporary = tempfile::tempdir().unwrap();
    let train = temporary.path().join("train.jsonl");
    std::fs::write(
        &train,
        "{\"tokens\":[\"Cats\"],\"lemmas\":[\"cat\"],\"upos\":[\"NOUN\"]}\n",
    )
    .unwrap();
    let destination = temporary.path().join("xx_reproducible");
    let spec = Spec {
        destination: &destination,
        train: Some(&train),
        dev: None,
        test: None,
        paradigms: &[],
        entities: &[],
        name: "xx_reproducible",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    build_lexicon(&spec).unwrap();
    let first = std::fs::read_to_string(destination.join("current")).unwrap();
    build_lexicon(&spec).unwrap();
    let second = std::fs::read_to_string(destination.join("current")).unwrap();
    assert_eq!(first, second);
    let leaves = std::fs::read_dir(destination.join(".generations"))
        .unwrap()
        .filter_map(std::result::Result::ok)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .count();
    assert_eq!(leaves, 1);
}

#[test]
fn the_written_receipt_carries_both_profiles_and_every_pairwise_counter() {
    let temporary = tempfile::tempdir().unwrap();
    let train = temporary.path().join("train.jsonl");
    let dev = temporary.path().join("dev.jsonl");
    // A leading full stop keeps every interesting token out of the
    // sentence-initial bucket, and four agreeing `-ed` pairs give the suffix
    // rule the support it needs.
    write_jsonl(
        &train,
        &serde_json::json!({
            "tokens": [".", "walked", "talked", "jumped", "looked"],
            "lemmas": [".", "walk", "talk", "jump", "look"],
            "upos": ["PUNCT", "VERB", "VERB", "VERB", "VERB"]
        }),
    );
    // Sixty unseen forms only the rule answers: the lattice ships `rules`
    // with a lead of 60 on 60 discordant tokens, and with rules off every
    // candidate falls back to copying — the NER profile the receipt must say.
    let dev_tokens: Vec<&str> = std::iter::once(".").chain([("helped"); 60]).collect();
    let dev_lemmas: Vec<&str> = std::iter::once(".").chain([("help"); 60]).collect();
    write_jsonl(
        &dev,
        &serde_json::json!({
            "tokens": dev_tokens,
            "lemmas": dev_lemmas,
            "upos": vec!["X"; 61]
        }),
    );
    let destination = temporary.path().join("xx_receipt");
    let spec = Spec {
        destination: &destination,
        train: Some(&train),
        dev: Some(&dev),
        test: None,
        paradigms: &[],
        entities: &[],
        name: "xx_receipt",
        language: "Test",
        iso639_3: "zxx",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker: None,
        token_case: None,
        lemma_adapter: false,
        context_keys: false,
        guesser: false,
        phrases: &[],
        proper_noun_threshold: None,
    };

    let built = build_lexicon(&spec).unwrap();
    assert_eq!(built.variant, Variant::Rules.name());
    let receipt = built.selection.expect("dev selection receipt");
    assert_eq!(receipt.tokens(), 61);
    assert_eq!(receipt.copied(), 1);
    let hits: Vec<u64> = receipt
        .candidates()
        .iter()
        .map(|candidate| candidate.hits)
        .collect();
    assert_eq!(hits, [1, 1, 61, 1, 61]);
    let profiles = receipt.profiles().expect("both profiles measured");
    assert_eq!(profiles.map(|profile| profile.ner_hits), [1, 1, 1, 1, 1]);
    assert_eq!(
        profiles.map(|profile| profile.rivals),
        [
            [0, 0, 60, 0, 60],
            [0, 0, 60, 0, 60],
            [60, 60, 0, 60, 0],
            [0, 0, 60, 0, 60],
            [60, 60, 0, 60, 0],
        ]
    );

    // The generation's own metadata carries the same rows, and the reader —
    // which re-derives the verdict from them — accepts the bundle.
    let generation = std::fs::read_to_string(destination.join("current")).unwrap();
    let meta_path = destination
        .join(".generations")
        .join(generation.trim_end())
        .join("meta.json");
    let meta: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(meta_path).unwrap()).unwrap();
    let rules_row = meta
        .get("selection")
        .and_then(|selection| selection.get("candidates"))
        .and_then(|candidates| candidates.get("rules"))
        .unwrap();
    assert_eq!(rules_row.get("hits"), Some(&serde_json::json!(61)));
    assert_eq!(rules_row.get("ner_hits"), Some(&serde_json::json!(1)));
    assert_eq!(
        rules_row.get("rivals"),
        Some(&serde_json::json!({
            "identity": 60, "corpus": 60, "rules": 0, "lookup": 60, "full": 0
        }))
    );
    assert_eq!(
        crate::lexicon::Lexicon::open(&destination)
            .unwrap()
            .lemma("helped", false),
        "help"
    );
}

/// The refusals the imported-table contract owes its Python ancestor, worded
/// and numbered exactly as that loop worded and numbered them.
#[test]
fn a_normalized_import_is_refused_the_way_the_pipeline_always_refused_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("zxx.tsv");
    let name = path.display().to_string();

    let cases: [(&[u8], String); 8] = [
        (
            b"cats\tcat".as_slice(),
            format!("{name}:1: final row must end with a newline"),
        ),
        (
            b"ants\tant\ncats\tcat".as_slice(),
            format!("{name}:2: final row must end with a newline"),
        ),
        // A lone carriage return ends a row for Python's text reader, so the
        // row it opens is one that does not end with a newline.
        (
            b"ants\tant\rcats\tcat\n".as_slice(),
            format!("{name}:1: final row must end with a newline"),
        ),
        (
            b"cats\n".as_slice(),
            format!("{name}:1: expected non-empty form<TAB>lemma"),
        ),
        (
            b"cats\t\n".as_slice(),
            format!("{name}:1: expected non-empty form<TAB>lemma"),
        ),
        (
            b"cats\tcat\tNOUN\n".as_slice(),
            format!("{name}:1: expected non-empty form<TAB>lemma"),
        ),
        (
            "cafe\u{301}s\tcafe\u{301}\n".as_bytes(),
            format!("{name}:1: table text must be NFC-normalized"),
        ),
        (
            b"cats\tca\x00t\n".as_slice(),
            format!("{name}:1: table contains a control character"),
        ),
    ];
    for (bytes, expected) in cases {
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(
            validate_normalized_rows(&path).unwrap_err().to_string(),
            expected
        );
    }

    for bytes in [
        b"cats\tcat\nants\tant\n".as_slice(),
        b"cats\tcat\ncats\tcat\n".as_slice(),
    ] {
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(
            validate_normalized_rows(&path).unwrap_err().to_string(),
            format!("{name}:2: forms must be strictly sorted and unique")
        );
    }

    // Ordering is over the form column alone, whatever the lemma does, and a
    // CRLF row is as terminated as an LF one.
    std::fs::write(&path, b"ants\tzebra\r\ncats\tcat\n").unwrap();
    assert_eq!(validate_normalized_rows(&path).unwrap(), 2);

    // Zero-width joiners are not controls; the Persian imports need them.
    std::fs::write(&path, "\u{645}\u{6cc}\u{200c}\u{631}\u{648}\u{645}\tx\n").unwrap();
    assert_eq!(validate_normalized_rows(&path).unwrap(), 1);

    std::fs::write(&path, b"").unwrap();
    assert_eq!(validate_normalized_rows(&path).unwrap(), 0);

    std::fs::write(&path, b"cats\tca\xfft\n").unwrap();
    assert_eq!(
        validate_normalized_rows(&path).unwrap_err().to_string(),
        format!("{name}:1: table is not valid UTF-8")
    );
}

/// A row breaking two rules is refused for the one its ancestor named first.
#[test]
fn imported_row_refusals_keep_their_precedence() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("zxx.tsv");
    let name = path.display().to_string();

    // Unordered *and* not NFC: NFC came first in the Python loop.
    std::fs::write(&path, "zzz\tz\ncafe\u{301}\tcafe\u{301}\n").unwrap();
    assert_eq!(
        validate_normalized_rows(&path).unwrap_err().to_string(),
        format!("{name}:2: table text must be NFC-normalized")
    );

    // Unordered *and* carrying a control: the control came first.
    std::fs::write(&path, b"zzz\tz\nca\x01t\tcat\n").unwrap();
    assert_eq!(
        validate_normalized_rows(&path).unwrap_err().to_string(),
        format!("{name}:2: table contains a control character")
    );
}

#[test]
fn context_learns_from_train_and_dev() {
    use crate::probe::{Options, Source};

    let temporary = tempfile::tempdir().unwrap();
    let train = temporary.path().join("train.jsonl");
    let dev = temporary.path().join("dev.jsonl");
    let verb = serde_json::json!({
        "tokens": ["Они", "стали", "ждать"],
        "lemmas": ["они", "стать", "ждать"],
        "upos": ["PRON", "VERB", "VERB"]
    });
    let noun = serde_json::json!({
        "tokens": ["Из", "стали"],
        "lemmas": ["из", "сталь"],
        "upos": ["ADP", "NOUN"]
    });
    let rows = [&verb, &verb, &verb, &noun].map(ToString::to_string);
    std::fs::write(&train, rows.join("\n") + "\n").unwrap();
    // The second noun arrives with dev: the tag has a key only if dev joins.
    // The filler gives the lattice a lead to ship the corpus tables on.
    let filler = serde_json::json!({
        "tokens": vec!["Они"; 12],
        "lemmas": vec!["они"; 12],
        "upos": vec!["PRON"; 12]
    });
    std::fs::write(&dev, format!("{noun}\n{filler}\n")).unwrap();
    let build = |name: &str, context_keys: bool| {
        let destination = temporary.path().join(name);
        let spec = Spec {
            destination: &destination,
            train: Some(&train),
            dev: Some(&dev),
            test: None,
            paradigms: &[],
            entities: &[],
            name,
            language: "Russian",
            iso639_3: "rus",
            span_case: None,
            span_multiword: None,
            entity_lower: false,
            compound_marker: None,
            token_case: None,
            lemma_adapter: false,
            context_keys,
            guesser: false,
            phrases: &[],
            proper_noun_threshold: None,
        };
        build_lexicon(&spec).unwrap();
        crate::lexicon::Lexicon::open(&destination).unwrap()
    };

    let lexicon = build("ru_context", true);
    let options = Options::default();
    let ask = |upos, previous, next| {
        let answer = lexicon.lemma_in_context("стали", false, options, upos, previous, next);
        (answer.lemma.into_owned(), answer.source)
    };
    let context = ("сталь".to_owned(), Source::Context);
    let exact = ("стать".to_owned(), Source::Exact);
    assert_eq!(lexicon.lemma("стали", false), "стать");
    assert_eq!(ask(None, None, None), exact);
    assert_eq!(ask(Some("NOUN"), None, None), context);
    assert_eq!(ask(Some("VERB"), Some("ИЗ"), None), context);
    assert_eq!(ask(Some("VERB"), Some("они"), Some("ждать")), exact);
    // A stress mark or a soft hyphen in the text hides no key.
    for (token, previous) in [("ста\u{301}ли", "Из"), ("стали", "И\u{AD}з")] {
        let answer = lexicon.lemma_in_context(token, false, options, None, Some(previous), None);
        assert_eq!((answer.lemma.into_owned(), answer.source), context);
    }
    // At first the tables of a small lexicon answer, then its recent words do.
    for _ in 0..500 {
        assert_eq!(lexicon.lemmatize(&["Из", "стали"]), ["из", "сталь"]);
        assert_eq!(lexicon.lemmatize(&["Они", "стали"]), ["они", "стать"]);
    }
    let rows = [
        vec!["Из", "стали"],
        vec!["Они", "стали"],
        vec!["Они", "Из"],
        vec!["стали", "ждать"],
        vec!["Из"],
        vec!["стали"],
        vec![],
        vec!["Из", "ста\u{301}ли"],
    ];
    let expected: Vec<_> = rows.iter().map(|row| lexicon.lemmatize(row)).collect();
    assert_eq!(lexicon.lemmatize_many(rows).collect::<Vec<_>>(), expected);
    for (beside, source) in [(true, Source::Context), (false, Source::Exact)] {
        let sentence = lexicon.lemmatize_in_context(&["Из", "стали"], None, beside);
        assert_eq!(sentence.get(1).map(|answer| answer.source), Some(source));
    }

    let plain = build("ru_plain", false);
    assert_eq!(plain.lemmatize(&["Из", "стали"]), ["из", "стать"]);
    let answer = plain.lemma_in_context("стали", false, options, Some("NOUN"), None, None);
    assert_eq!(
        (answer.lemma.as_ref(), answer.source),
        ("стать", Source::Exact)
    );
}

/// A corpus whose dev has unknown words in `-ами` and an ambiguous form that only
/// the word before tells apart.
fn corpus_with_lessons(folder: &Path) -> (PathBuf, PathBuf) {
    let row = |tokens: &[&str], lemmas: &[&str]| {
        serde_json::json!({"tokens": tokens, "lemmas": lemmas}).to_string()
    };
    let verb = row(&["они", "стали", "ждать"], &["они", "стать", "ждать"]);
    let noun = row(&["из", "стали"], &["из", "сталь"]);
    let mut train = vec![verb.clone(), verb.clone(), verb.clone()];
    train.extend([noun.clone(), noun.clone()]);
    for stem in [
        "кот",
        "стол",
        "дом",
        "плод",
        "завод",
        "сад",
        "мост",
        "нос",
        "лес",
    ] {
        for ending in ["ами", "ом", "у", "е", "ов", "ах"] {
            train.push(row(&[&format!("{stem}{ending}")], &[stem]));
        }
    }
    let dev = [
        row(&["хвостами"], &["хвост"]),
        row(&["зонтами"], &["зонт"]),
        noun,
        verb,
    ];
    let files = (folder.join("train.jsonl"), folder.join("dev.jsonl"));
    std::fs::write(&files.0, train.join("\n") + "\n").unwrap();
    std::fs::write(&files.1, dev.join("\n") + "\n").unwrap();
    files
}

fn build_with_lessons(
    folder: &Path,
    dev: Option<&Path>,
    train: &Path,
    compound_marker: Option<char>,
) -> PathBuf {
    let destination = folder.join("ru_lessons");
    build_lexicon(&Spec {
        destination: &destination,
        train: Some(train),
        dev,
        test: None,
        paradigms: &[],
        entities: &[],
        name: "ru_lessons",
        language: "Russian",
        iso639_3: "rus",
        span_case: None,
        span_multiword: None,
        entity_lower: false,
        compound_marker,
        token_case: None,
        lemma_adapter: false,
        context_keys: true,
        guesser: true,
        phrases: &[],
        proper_noun_threshold: None,
    })
    .unwrap();
    destination
}

#[test]
fn models_ship_and_survive_compiling() {
    use crate::lexicon::{GUESSER_FILE, Lexicon, NEIGHBOURS_FILE};
    use crate::probe::Source;

    let temporary = tempfile::tempdir().unwrap();
    let (train, _) = corpus_with_lessons(temporary.path());
    let destination = build_with_lessons(temporary.path(), None, &train, None);
    let answers = |lexicon: &Lexicon| {
        let words = ["из", "стали", "зонтами"];
        let answers = lexicon.lemmatize_with_info(&words);
        let answers = answers.into_iter();
        answers
            .map(|answer| (answer.lemma.into_owned(), answer.source))
            .collect::<Vec<_>>()
    };
    let expected = [
        ("из".to_owned(), Source::Exact),
        ("сталь".to_owned(), Source::Context),
        ("зонт".to_owned(), Source::Rule),
    ];
    let lexicon = Lexicon::open(&destination).unwrap();
    let models: Vec<_> = lexicon.meta().models.keys().cloned().collect();
    assert_eq!(models, [GUESSER_FILE, NEIGHBOURS_FILE]);
    assert_eq!(answers(&lexicon), expected);

    crate::lexicon::compile(&destination).unwrap();
    assert_eq!(answers(&Lexicon::open(&destination).unwrap()), expected);
    assert!(crate::lexicon::prune(&destination).unwrap());
    let lexicon = Lexicon::open(&destination).unwrap();
    assert_eq!(answers(&lexicon), expected);
}

/// As for the tables in `the_format_number_stands_for_the_files_of_a_large_dictionary`:
/// how each model file begins and how many sections it has.
#[test]
fn the_format_number_stands_for_the_models_too() {
    use crate::lexicon::{Lexicon, MODEL_FILES};

    let temporary = tempfile::tempdir().unwrap();
    let (train, _) = corpus_with_lessons(temporary.path());
    let corpus = std::fs::read_to_string(&train).unwrap();
    let tagged = corpus.lines().map(|line| {
        let mut row: serde_json::Value = serde_json::from_str(line).unwrap();
        row["upos"] = vec!["NOUN"; row["tokens"].as_array().unwrap().len()].into();
        format!("{row}\n")
    });
    std::fs::write(&train, tagged.collect::<String>()).unwrap();
    let destination = build_with_lessons(temporary.path(), None, &train, None);
    let lexicon = Lexicon::open(&destination).unwrap();
    let generation = lexicon.meta().generation.as_deref().unwrap();
    let directory = destination.join(".generations").join(generation);
    assert!(lexicon.meta().models.keys().eq(MODEL_FILES));
    let models = MODEL_FILES.map(|name| {
        let file = std::fs::read(directory.join(name)).unwrap();
        let kind = String::from_utf8_lossy(file.get(..7).unwrap()).into_owned();
        format!("{name} {kind} {}", file.get(8).unwrap())
    });
    let expected = [
        "guesser.bin udlexS1 7",
        "neighbours.bin udlexS1 4",
        "usual_tags.bin udlexS1 3",
    ];
    assert_eq!(models, expected);
    assert_eq!(crate::FORMAT_VERSION, 6);
}

#[test]
fn a_damaged_model_is_refused() {
    use crate::lexicon::{Lexicon, NEIGHBOURS_FILE};

    let temporary = tempfile::tempdir().unwrap();
    let (train, _) = corpus_with_lessons(temporary.path());
    let destination = build_with_lessons(temporary.path(), None, &train, None);
    let generation = std::fs::read_to_string(destination.join("current")).unwrap();
    let path = destination
        .join(".generations")
        .join(generation.trim())
        .join(NEIGHBOURS_FILE);
    let mut bytes = std::fs::read(&path).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    assert!(Lexicon::open(&destination).is_err());
    std::fs::remove_file(&path).unwrap();
    assert!(Lexicon::open(&destination).is_err());
}

#[test]
fn a_model_ships_unless_dev_speaks_against_it() {
    use crate::lexicon::{GUESSER_FILE, Lexicon, NEIGHBOURS_FILE};

    let temporary = tempfile::tempdir().unwrap();
    let (train, dev) = corpus_with_lessons(temporary.path());
    let row = |tokens: [&str; 2], lemmas: [&str; 2]| {
        let row = serde_json::json!({"tokens": tokens, "lemmas": lemmas});
        format!("{row}\n")
    };
    let nothing = row(["котами", "они"], ["кот", "они"]);
    let against = row(["из", "стали"], ["из", "стать"]).repeat(7);
    for (text, kept) in [
        (nothing, vec![GUESSER_FILE, NEIGHBOURS_FILE]),
        (against, vec![GUESSER_FILE]),
    ] {
        std::fs::write(&dev, text).unwrap();
        let destination = build_with_lessons(temporary.path(), Some(&dev), &train, None);
        let lexicon = Lexicon::open(&destination).unwrap();
        let models: Vec<_> = lexicon.meta().models.keys().cloned().collect();
        assert_eq!(models, kept);
    }
}

#[test]
fn compounds_are_divided_and_endless_words_are_not_searched() {
    use crate::lexicon::Lexicon;

    let temporary = tempfile::tempdir().unwrap();
    let train = temporary.path().join("train.jsonl");
    let (fronts, backs) = (
        [
            "kassi", "koera", "linnu", "hiire", "karu", "metsa", "piima", "vee", "kooli", "maa",
        ],
        ["maja", "tuba", "toit", "kool", "aed"],
    );
    let mut rows = Vec::new();
    for front in fronts {
        for back in backs {
            if (front, back) != ("karu", "aed") {
                let row = serde_json::json!({
                    "tokens": [format!("{front}{back}"), back],
                    "lemmas": [format!("{front}_{back}"), back],
                });
                rows.push(row.to_string());
            }
        }
    }
    std::fs::write(&train, rows.join("\n") + "\n").unwrap();
    let destination = build_with_lessons(temporary.path(), None, &train, Some('_'));
    let lexicon = Lexicon::open(&destination).unwrap();
    assert_eq!(lexicon.lemma("karuaed", false), "karu_aed");
    // Asked again, or where another word took its place, it gets the same answer.
    let words = [
        "karuaed", "Karuaed", "karutuba", "KARUAED", "aedkaru", "karuaed",
    ];
    for word in words.iter().chain(&words) {
        for opens in [false, true] {
            let first = Lexicon::open(&destination).unwrap();
            assert_eq!(lexicon.lemma(word, opens), first.lemma(word, opens));
        }
    }
    // Trying every split would take minutes.
    let endless = "karuaed".repeat(100_000);
    assert!(!lexicon.lemma(&endless, false).contains('_'));
}
