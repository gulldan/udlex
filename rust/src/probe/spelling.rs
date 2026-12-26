//! Words that may need NFC, or that text spells another way than the tables:
//! with a different apostrophe, a typographic hyphen, an invisible character, a
//! look-alike letter.

use std::borrow::Cow;

use super::prepared::{Prepared, continue_with};
use super::{Answer, Options, Source, Tables, UserTables, View, raw_probes};
use crate::normalization::{self, Casing, is_plain, nfc, varies_in_spelling};

/// Apostrophes as dictionaries store them; typed text mixes them freely.
const APOSTROPHES: [char; 4] = ['\'', '\u{2019}', '\u{2BC}', '\u{2BB}'];

fn is_apostrophe(character: char) -> bool {
    character == '\u{2018}' || APOSTROPHES.contains(&character)
}

/// Characters nobody sees, so nobody means them. The pipeline strips the same.
const INVISIBLE: [char; 16] = [
    '\u{AD}', '\u{61C}', '\u{200B}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}',
    '\u{202D}', '\u{202E}', '\u{2060}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{FEFF}',
];

/// The word with one kind of apostrophe, plain hyphens and its own letters.
fn respell(word: &str, apostrophe: char, casing: Casing) -> String {
    word.chars()
        .map(|character| match character {
            '\u{2010}' | '\u{2011}' => '-',
            other if is_apostrophe(other) => apostrophe,
            other => casing.own_letter(other),
        })
        .collect()
}

/// How far an answer is from a corpus or curated entry.
const fn distance(source: Source) -> u8 {
    match source {
        Source::External | Source::ExternalLower => 1,
        Source::Rule => 2,
        Source::Identity => 3,
        _ => 0,
    }
}

#[inline(never)]
pub(super) fn lemma<'a, T: Tables + ?Sized, U: UserTables + ?Sized>(
    tables: &'a T,
    user: &'a U,
    token: &'a str,
    sentence_initial: bool,
    options: Options,
    user_empty: bool,
) -> Answer<'a> {
    let tables = View::of(tables);
    let casing = tables.casing();
    let (user_exact, exact) = raw_probes(user, options, user_empty);
    nearest(&nfc(token), casing, options, |word, options| {
        if options.use_entities
            && let Some(lemma) = tables.entities(word)
        {
            return Answer {
                lemma,
                source: Source::Entity,
            };
        }
        // The same bytes have already missed.
        let unchanged = word == token;
        let prepared = Prepared {
            normalised: word,
            casing,
            base_common_empty: tables.common_is_empty(),
            user_empty,
            exact_already_missed: exact && unchanged,
            user_exact_already_missed: user_exact && unchanged,
            respelled: false,
        };
        continue_with(
            tables,
            token,
            sentence_initial,
            options,
            &prepared,
            user,
            None,
        )
    })
}

/// The answer to an NFC word, or that to another spelling of it when an earlier
/// stage gives it.
pub(super) fn nearest<'a>(
    normalised: &str,
    casing: Casing,
    options: Options,
    ask: impl Fn(&str, Options) -> Answer<'a>,
) -> Answer<'a> {
    let varies = |letter| varies_in_spelling(letter) || casing.own_letter(letter) != letter;
    if !normalised.contains(varies) || !normalised.contains(char::is_alphabetic) {
        return ask(normalised, options);
    }
    let visible = normalised.replace(INVISIBLE, "");
    let typed = visible.chars().find(|&character| is_apostrophe(character));
    // `ʼ` and `ʻ` are letters, about which a rule learned for `'` says nothing.
    let takes_rules = !matches!(typed, Some('\u{2BC}' | '\u{2BB}'));
    // Without an apostrophe there is one other spelling, and a plain `'` stays one.
    let kinds = if matches!(typed, None | Some('\'')) {
        1
    } else {
        APOSTROPHES.len()
    };
    let mut answer = ask(&visible, options);
    if visible != normalised {
        // A dictionary may hold the word as typed.
        let held = ask(
            normalised,
            Options {
                use_rules: false,
                ..options
            },
        );
        if distance(held.source) <= distance(answer.source) {
            answer = held;
        }
    }
    for apostrophe in APOSTROPHES.into_iter().take(kinds) {
        if distance(answer.source) == 0 {
            break;
        }
        let spelling = respell(&visible, apostrophe, casing);
        if spelling == visible {
            continue;
        }
        let mut found = ask(&spelling, options);
        if distance(found.source) >= distance(answer.source)
            || (found.source == Source::Rule && !takes_rules)
        {
            continue;
        }
        // The treebank spells its lemmas like its text, other dictionaries do not.
        if distance(found.source) == 1
            && let Some(typed) = typed
        {
            let lemma = found
                .lemma
                .replace(is_apostrophe, typed.encode_utf8(&mut [0; 4]));
            found.lemma = Cow::Owned(lemma);
        }
        answer = found;
    }
    answer
}

/// An NFC word in the spelling of the treebank, or as typed when it has none.
pub(super) fn stored<'w, T: Tables + ?Sized>(tables: &T, word: Cow<'w, str>) -> Cow<'w, str> {
    let casing = tables.casing();
    let held = |word: &str| tables.exact(word).is_some() || tables.lower(word).is_some();
    if is_plain(&word, casing) || held(&word) {
        return word;
    }
    let visible = word.replace(INVISIBLE, "");
    let respelled = APOSTROPHES.map(|apostrophe| respell(&visible, apostrophe, casing));
    std::iter::once(visible)
        .chain(respelled)
        .chain(normalization::respelled(&word, casing))
        .find(|spelling| held(spelling))
        .map_or(word, Cow::Owned)
}
