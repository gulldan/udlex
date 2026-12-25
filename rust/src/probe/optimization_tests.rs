use std::borrow::Cow;
use std::cell::Cell;

use super::{
    Batch, Casing, NoUser, Options, Rule, SENTENCE_END, SENTENCE_START, Source, SpanConventions,
    Tables, UserTables, inherit_surface_case, lemma_with_info, lemma_with_layer, nearest,
    span_lemma_with_layer, token_span_answer,
};
use crate::rule::CaseAction;

fn lemmas<'a, T: Tables + ?Sized, U: UserTables + ?Sized>(
    tables: &'a T,
    user: &'a U,
    tokens: &[&'a str],
    row: impl Fn(usize) -> (bool, Options),
) -> Vec<Cow<'a, str>> {
    let (recent, beside, surface) = (None, false, None);
    Batch {
        tables,
        user,
        recent,
        tokens,
        beside,
        surface,
        row,
    }
    .lemmas()
}

/// The answers of a table to up to `N` keys.
fn together<'a, const N: usize>(
    keys: &[&str],
    ask: impl Fn(&str) -> Option<Cow<'a, str>>,
) -> [Option<Cow<'a, str>>; N] {
    let mut lemmas = keys.iter().map(|key| ask(key));
    [(); N].map(|()| lemmas.next().flatten())
}

struct CountingTables {
    exact_calls: Cell<usize>,
    external_calls: Cell<usize>,
    entity_calls: Cell<usize>,
    entity_lower_calls: Cell<usize>,
    exact_hit: Option<(&'static str, &'static str)>,
    entity_hit: Option<(&'static str, &'static str)>,
    entity_lower_hit: Option<(&'static str, &'static str)>,
    empty: bool,
    common_empty: bool,
}

impl CountingTables {
    const fn populated() -> Self {
        Self {
            exact_calls: Cell::new(0),
            external_calls: Cell::new(0),
            entity_calls: Cell::new(0),
            entity_lower_calls: Cell::new(0),
            exact_hit: None,
            entity_hit: None,
            entity_lower_hit: None,
            empty: false,
            common_empty: false,
        }
    }

    fn lookup(hit: Option<(&'static str, &'static str)>, key: &str) -> Option<Cow<'static, str>> {
        hit.and_then(|(stored, lemma)| (stored == key).then_some(Cow::Borrowed(lemma)))
    }
}

impl Tables for CountingTables {
    fn entities(&self, key: &str) -> Option<Cow<'_, str>> {
        self.entity_calls
            .set(self.entity_calls.get().saturating_add(1));
        Self::lookup(self.entity_hit, key)
    }

    fn entities_lower(&self, key: &str) -> Option<Cow<'_, str>> {
        self.entity_lower_calls
            .set(self.entity_lower_calls.get().saturating_add(1));
        Self::lookup(self.entity_lower_hit, key)
    }

    fn exact(&self, key: &str) -> Option<Cow<'_, str>> {
        self.exact_calls
            .set(self.exact_calls.get().saturating_add(1));
        Self::lookup(self.exact_hit, key)
    }

    fn lower(&self, _key: &str) -> Option<Cow<'_, str>> {
        None
    }

    fn external(&self, _key: &str) -> Option<Cow<'_, str>> {
        self.external_calls
            .set(self.external_calls.get().saturating_add(1));
        None
    }

    fn external_block<'a, const N: usize>(
        &'a self,
        keys: &[&str],
    ) -> Option<[Option<Cow<'a, str>>; N]> {
        Some(together(keys, |key| self.external(key)))
    }

    fn rule(&self, _bucket: u8, _suffix: &str) -> Option<(Rule, Cow<'_, str>)> {
        None
    }

    fn is_empty(&self) -> bool {
        self.empty
    }

    fn common_is_empty(&self) -> bool {
        self.common_empty
    }

    fn max_suffix(&self) -> usize {
        0
    }
}

struct User {
    lower_hit: Option<(&'static str, &'static str)>,
    empty_calls: Cell<usize>,
    lower_calls: Cell<usize>,
}

impl User {
    const fn overriding(lower_hit: Option<(&'static str, &'static str)>) -> Self {
        Self {
            lower_hit,
            empty_calls: Cell::new(0),
            lower_calls: Cell::new(0),
        }
    }
}

impl UserTables for User {
    const ENABLED: bool = true;

    fn exact(&self, key: &str) -> Option<Cow<'_, str>> {
        (key == "word").then_some(Cow::Borrowed("override"))
    }

    fn lower(&self, key: &str) -> Option<Cow<'_, str>> {
        self.lower_calls
            .set(self.lower_calls.get().saturating_add(1));
        CountingTables::lookup(self.lower_hit, key)
    }

    fn is_empty(&self) -> bool {
        self.empty_calls
            .set(self.empty_calls.get().saturating_add(1));
        false
    }

    fn lower_is_empty(&self) -> bool {
        self.lower_hit.is_none()
    }
}

#[test]
fn borrowed_nfc_does_not_repeat_a_failed_raw_exact_probe() {
    let tables = CountingTables::populated();
    let answer = lemma_with_info(&tables, "unknown", false, Options::default());
    assert_eq!(answer.source, Source::Identity);
    assert_eq!(tables.exact_calls.get(), 1);
}

/// The rows of a batch with one set of options.
fn rows(options: Options) -> impl Fn(usize) -> (bool, Options) {
    move |index| (index == 0, options)
}

#[test]
fn a_batch_probes_every_exact_key_once() {
    let mut tables = CountingTables::populated();
    tables.exact_hit = Some(("known", "lemma"));
    assert_eq!(
        lemmas(
            &tables,
            &NoUser,
            &["known", "unknown"],
            rows(Options::default())
        ),
        ["lemma", "unknown"]
    );
    assert_eq!(tables.exact_calls.get(), 2);
}

#[test]
fn a_batch_asks_the_outside_dictionary_once_for_each_word() {
    let tables = CountingTables::populated();
    let tokens = ["one", "two", "three"];
    assert_eq!(
        lemmas(&tables, &NoUser, &tokens, rows(Options::default())),
        tokens
    );
    assert_eq!(tables.external_calls.get(), tokens.len());
}

#[test]
fn changed_nfc_still_probes_the_normalised_exact_key() {
    let mut tables = CountingTables::populated();
    tables.exact_hit = Some(("café", "coffee"));
    let answer = lemma_with_info(&tables, "cafe\u{301}", false, Options::default());
    assert_eq!(answer.lemma, "coffee");
    assert_eq!(answer.source, Source::Exact);
    assert_eq!(tables.exact_calls.get(), 2);
}

#[test]
fn another_apostrophe_hyphen_or_an_invisible_character_finds_the_stored_word() {
    let mut tables = CountingTables::populated();
    for (stored, typed) in [
        ("l'", "l\u{2019}"),
        ("n\u{2019}", "n\u{2BC}"),
        ("o\u{2BB}zbek", "o\u{2018}zbek"),
        ("s-a", "s\u{2011}a"),
        ("wörter", "wör\u{AD}ter"),
        ("word", "\u{FEFF}word\u{200B}"),
        ("word", "\u{61C}word\u{200F}"),
        ("word", "\u{202B}word\u{202C}"),
        ("word", "\u{2067}word\u{2069}"),
    ] {
        tables.exact_hit = Some((stored, "found"));
        let answer = lemma_with_info(&tables, typed, false, Options::default());
        assert_eq!(answer.lemma, "found", "{typed}");
        assert_eq!(answer.source, Source::Exact);
    }
    // A word no spelling of which is stored, and lone punctuation.
    tables.exact_hit = Some(("'", "found"));
    for typed in ["d\u{2019}", "\u{2019}"] {
        let answer = lemma_with_info(&tables, typed, false, Options::default());
        assert_eq!(answer.lemma, typed);
        assert_eq!(answer.source, Source::Identity);
    }
    // A plain apostrophe is asked as typed only, however the word is composed.
    tables.exact_hit = Some(("é\u{2019}s", "found"));
    for typed in ["é's", "e\u{301}'s", "é\u{AD}'s"] {
        let answer = lemma_with_info(&tables, typed, false, Options::default());
        assert_eq!(answer.source, Source::Identity, "{typed}");
    }
}

#[test]
fn every_spelling_of_an_unknown_word_is_asked_once() {
    for (typed, asked) in [
        ("ọ\u{301}", 1),
        ("wör\u{AD}ter", 2),
        ("s\u{2011}a", 2),
        ("d\u{2019}", 4),
    ] {
        let tables = CountingTables::populated();
        let answer = lemma_with_info(&tables, typed, false, Options::default());
        assert_eq!(answer.source, Source::Identity);
        assert_eq!(tables.exact_calls.get(), asked, "{typed}");
    }
}

#[test]
fn token_span_reuses_its_normalised_key_in_the_common_chain() {
    let mut tables = CountingTables::populated();
    tables.exact_hit = Some(("café", "coffee"));
    let answer = token_span_answer(
        &tables,
        &NoUser,
        "cafe\u{301}",
        false,
        Options::default(),
        SpanConventions::default(),
        Casing::Root,
    );
    assert_eq!(answer.source, Source::Exact);
    assert_eq!(tables.entity_calls.get(), 1);
    assert_eq!(tables.exact_calls.get(), 1);
}

#[test]
fn common_empty_shortcut_preserves_entity_lookup() {
    let mut tables = CountingTables::populated();
    tables.common_empty = true;
    tables.entity_hit = Some(("Name", "Canonical"));
    let answer = lemma_with_info(&tables, "Name", false, Options::default().entity_lookup());
    assert_eq!(answer.lemma, "Canonical");
    assert_eq!(answer.source, Source::Entity);
    assert_eq!(tables.entity_calls.get(), 1);
    assert_eq!(tables.exact_calls.get(), 0);
}

#[test]
fn source_classification_distinguishes_unchanged_lemmas_from_fallbacks() {
    for source in [
        Source::Entity,
        Source::EntityLower,
        Source::Exact,
        Source::Lower,
        Source::ExactLower,
        Source::External,
        Source::ExternalLower,
        Source::User,
        Source::UserLower,
        Source::Context,
    ] {
        assert!(source.is_known(), "{source:?}");
        assert!(source.is_lemmatized(), "{source:?}");
    }
    for source in [Source::Rule, Source::Composed, Source::Phrase] {
        assert!(!source.is_known(), "{source:?}");
        assert!(source.is_lemmatized(), "{source:?}");
    }
    for source in [Source::Identity, Source::Protected] {
        assert!(!source.is_known(), "{source:?}");
        assert!(!source.is_lemmatized(), "{source:?}");
    }
}

#[test]
fn source_abi_codes_and_names_are_exhaustive() {
    let names = [
        "entity",
        "entity_lower",
        "exact",
        "lower",
        "exact_lower",
        "external",
        "external_lower",
        "rule",
        "identity",
        "protected",
        "composed",
        "phrase",
        "user",
        "user_lower",
        "context",
    ];

    assert_eq!(Source::ALL.len(), names.len());
    for (code, (source, name)) in Source::ALL.into_iter().zip(names).enumerate() {
        assert_eq!(usize::from(source.code()), code);
        assert_eq!(Source::from_code(source.code()), Some(source));
        assert_eq!(source.name(), name);
    }
    assert_eq!(Source::from_code(15), None);
    assert_eq!(Source::from_code(u8::MAX), None);
}

#[test]
fn common_empty_shortcut_preserves_lowercased_entity_lookup() {
    let mut tables = CountingTables::populated();
    tables.common_empty = true;
    tables.entity_lower_hit = Some(("name", "Canonical"));
    let options = Options {
        use_entities_lower: true,
        ..Options::default()
    };
    let answer = lemma_with_info(&tables, "NAME", false, options);
    assert_eq!(answer.lemma, "Canonical");
    assert_eq!(answer.source, Source::EntityLower);
    assert_eq!(tables.entity_lower_calls.get(), 1);
    assert_eq!(tables.exact_calls.get(), 0);
}

#[test]
fn empty_tables_return_before_any_probe() {
    let mut tables = CountingTables::populated();
    tables.empty = true;
    tables.common_empty = true;
    let token = "cafe\u{301}";
    for (options, source) in [
        (Options::default(), Source::Identity),
        (Options::default().entity_lookup(), Source::Identity),
        (
            Options {
                protected: true,
                ..Options::default()
            },
            Source::Protected,
        ),
    ] {
        let answer = lemma_with_info(&tables, token, false, options);
        assert_eq!(answer.source, source);
        assert!(matches!(answer.lemma, Cow::Borrowed(found) if std::ptr::eq(found, token)));
    }
    assert_eq!(tables.entity_calls.get(), 0);
    assert_eq!(tables.entity_lower_calls.get(), 0);
    assert_eq!(tables.exact_calls.get(), 0);
}

#[test]
fn empty_base_keeps_a_populated_user_layer() {
    let mut tables = CountingTables::populated();
    tables.empty = true;
    tables.common_empty = true;
    let user = User::overriding(None);
    let answer = lemma_with_layer(&tables, &user, "word", false, Options::default());
    assert_eq!(answer.lemma, "override");
    assert_eq!(answer.source, Source::User);
    assert_eq!(user.empty_calls.get(), 1);
    assert_eq!(tables.exact_calls.get(), 0);
}

#[test]
fn a_base_exact_hit_answers_at_once_unless_a_lowercase_override_could_win() {
    let mut tables = CountingTables::populated();
    tables.exact_hit = Some(("WORD", "base"));
    let user = User::overriding(None);
    assert_eq!(
        lemmas(
            &tables,
            &user,
            &["WORD", "word", "unknown"],
            rows(Options::default())
        ),
        ["base", "override", "unknown"]
    );
    assert_eq!(user.lower_calls.get(), 0);
    assert_eq!(tables.exact_calls.get(), 2);

    let user = User::overriding(Some(("word", "lowercase override")));
    assert_eq!(
        lemmas(&tables, &user, &["WORD"], rows(Options::default())),
        ["lowercase override"]
    );
}

#[test]
fn surface_case_transfer_preserves_lemma_spacing_without_a_pattern_vector() {
    assert_eq!(
        inherit_surface_case("OLD Town", Cow::Borrowed("old  town"), Casing::Root),
        "OLD  Town"
    );
    assert_eq!(
        inherit_surface_case("New York", Cow::Borrowed("old"), Casing::Root),
        "Old"
    );
}

/// One word known to every table; the bits of the number say which rows exist,
/// and the lemma of a row is its bit.
struct Rows(u32);

impl Rows {
    fn row(&self, bit: u32, held: &str, key: &str) -> Option<Cow<'static, str>> {
        (self.0 & bit != 0 && held == key).then(|| Cow::Owned(bit.to_string()))
    }
}

impl Tables for Rows {
    fn entities(&self, key: &str) -> Option<Cow<'_, str>> {
        self.row(0x1, "Café", key)
    }

    fn entities_lower(&self, key: &str) -> Option<Cow<'_, str>> {
        self.row(0x2, "café", key)
    }

    fn exact(&self, key: &str) -> Option<Cow<'_, str>> {
        self.row(0x4, "Café", key)
            .or_else(|| self.row(0x8, "café", key))
    }

    fn lower(&self, key: &str) -> Option<Cow<'_, str>> {
        self.row(0x10, "café", key)
    }

    fn external(&self, key: &str) -> Option<Cow<'_, str>> {
        self.row(0x20, "Café", key)
            .or_else(|| self.row(0x40, "café", key))
    }

    fn external_block<'a, const N: usize>(
        &'a self,
        keys: &[&str],
    ) -> Option<[Option<Cow<'a, str>>; N]> {
        Some(together(keys, |key| self.external(key)))
    }

    fn rule(&self, _bucket: u8, _suffix: &str) -> Option<(Rule, Cow<'_, str>)> {
        let rule = Rule {
            cut: 0,
            add: 0,
            case: CaseAction::Keep,
        };
        (self.0 & 0x80 != 0).then_some((rule, Cow::Borrowed("+")))
    }

    fn is_empty(&self) -> bool {
        self.0.trailing_zeros() >= 8
    }

    fn common_is_empty(&self) -> bool {
        self.0 & 0xFC == 0
    }

    fn max_suffix(&self) -> usize {
        1
    }
}

impl UserTables for Rows {
    const ENABLED: bool = true;

    fn exact(&self, key: &str) -> Option<Cow<'_, str>> {
        self.row(0x100, "Café", key)
    }

    fn lower(&self, key: &str) -> Option<Cow<'_, str>> {
        self.row(0x200, "café", key)
    }

    fn is_empty(&self) -> bool {
        self.0 & 0x300 == 0
    }

    fn lower_is_empty(&self) -> bool {
        self.0 & 0x200 == 0
    }
}

#[test]
fn no_shortcut_changes_the_order_of_the_tables() {
    // An odd step meets every setting of any few bits together.
    for bits in (0..0x8_0000_u32).step_by(97) {
        let tables = Rows(bits);
        let set = |bit: u32| bits & bit != 0;
        let options = Options {
            use_entities: set(0x400),
            use_entities_lower: set(0x800),
            use_user: set(0x1000),
            use_exact: set(0x2000),
            use_lower: set(0x4000),
            use_exact_lower: set(0x8000),
            use_external: set(0x1_0000),
            use_external_lower: set(0x2_0000),
            use_rules: set(0x4_0000),
            protected: false,
        };
        // Whether a word is spelled like the keys "Café" and "café", as it
        // stands and in lowercase, and whether a rule may change it.
        for (token, title, plain, lowered, letters) in [
            ("Café", true, false, "café", true),
            ("Cafe\u{301}", true, false, "café", true),
            ("café", false, true, "café", true),
            ("CAFÉ", false, false, "café", true),
            ("שלום", false, false, "שלום", true),
            ("42", false, false, "42", false),
        ] {
            let folded = lowered == "café";
            let entity = [
                (options.use_entities && title, 0x1),
                (options.use_entities_lower && folded, 0x2),
            ];
            let user = [
                (options.use_user && title, 0x100),
                (options.use_user && folded, 0x200),
            ];
            let common = [
                (options.use_exact && title, 0x4),
                (options.use_exact && plain, 0x8),
                (options.use_lower && folded, 0x10),
                (options.use_exact_lower && folded, 0x8),
                (options.use_external && title, 0x20),
                (options.use_external && plain, 0x40),
                (options.use_external_lower && folded, 0x40),
            ];
            let first = |stages: &[&[(bool, u32)]]| {
                let mut asked = stages.concat().into_iter();
                asked.find_map(|(asked, bit)| (asked && set(bit)).then(|| bit.to_string()))
            };
            let rest = if options.use_rules && set(0x80) && letters {
                format!("{lowered}+")
            } else {
                token.to_owned()
            };

            let expected = first(&[&entity, &user, &common]).unwrap_or_else(|| rest.clone());
            let answer = lemma_with_layer(&tables, &tables, token, false, options);
            assert_eq!(answer.lemma, expected, "{bits:#x} {token:?}");
            let batch = lemmas(&tables, &tables, &[token], rows(options));
            assert_eq!(batch, [expected], "{bits:#x}");

            let expected = first(&[&entity, &common]).unwrap_or(rest);
            let batch = lemmas(&tables, &NoUser, &[token], rows(options));
            assert_eq!(batch, [expected], "{bits:#x} without a user");

            // A span always asks for its entity, after the user.
            let named = [(title, 0x1), entity[1]];
            let expected = first(&[&user, &named, &common]).unwrap_or_else(|| token.to_owned());
            let options = Options {
                use_rules: false,
                ..options
            };
            let answer = span_lemma_with_layer(&tables, &tables, token, &[], None, false, options);
            assert_eq!(answer.lemma, expected, "{bits:#x} {token:?} as a span");
        }
        // Together, where some are known and others are asked for in the next table.
        let tokens = ["42", "Café", "CAFÉ", "café", "שלום", "Cafe\u{301}", "café"];
        let alone = tokens.map(|token| lemma_with_layer(&tables, &tables, token, false, options));
        let batch = lemmas(&tables, &tables, &tokens, rows(options));
        assert_eq!(
            batch,
            alone.map(|answer| answer.lemma),
            "{bits:#x} together"
        );
    }
}

#[test]
fn surface_case_transfer_gives_each_part_of_a_double_name_its_own_case() {
    for (span, lemma, expected) in [
        ("Epstein-Barr", "epstein-barr", "Epstein-Barr"),
        ("Epstein\u{2011}Barr", "epstein-barr", "Epstein-Barr"),
        ("UV-licht", "uv-licht", "UV-licht"),
        ("Rostov-na-Donu", "rostov-na-donu", "Rostov-na-Donu"),
        ("Jean-Luc", "jeanluc", "Jeanluc"),
    ] {
        assert_eq!(
            inherit_surface_case(span, Cow::Borrowed(lemma), Casing::Root),
            expected
        );
    }
}

#[test]
fn beyond_the_edge_of_a_sentence_is_the_edge_again() {
    let [start, end] = [SENTENCE_START, SENTENCE_END];
    assert_eq!(nearest(Some(start), Some("b")), [start, start, "b", ""]);
    assert_eq!(nearest(Some("a"), Some(end)), ["", "a", end, end]);
    assert_eq!(nearest(None, None), [""; 4]);
}
