//! Continuation shared by token and span probes after key preparation.

use std::borrow::Cow;

use super::{Answer, Options, Source, Tables, UserTables, guess, lowercased};
use crate::guesser::Guesser;
use crate::normalization::{self, Casing};

/// NFC state that a caller has already computed or ruled out.
// Independent skipped probes, not one state.
#[allow(clippy::struct_excessive_bools)]
pub(super) struct Prepared<'key> {
    pub(super) normalised: &'key str,
    pub(super) casing: Casing,
    pub(super) base_common_empty: bool,
    pub(super) user_empty: bool,
    pub(super) exact_already_missed: bool,
    pub(super) user_exact_already_missed: bool,
    /// `normalised` is [another spelling](normalization::respelled) of the token.
    pub(super) respelled: bool,
}

/// Continues after NFC and the exact-case entity probe. `external` is what the outside
/// dictionary has for `normalised`, if that is known already.
#[inline]
#[allow(clippy::too_many_lines)]
pub(super) fn continue_with<'a, T: Tables + ?Sized, U: UserTables + ?Sized>(
    tables: &'a T,
    token: &'a str,
    sentence_initial: bool,
    options: Options,
    prepared: &Prepared<'_>,
    user: &'a U,
    external: Option<&mut Option<Cow<'a, str>>>,
) -> Answer<'a> {
    if prepared.base_common_empty && prepared.user_empty && !options.use_entities_lower {
        return identity(token);
    }

    // Skip lowercasing when no enabled stage reads it (the entity profile).
    let wants_lower = options.use_entities_lower
        || (U::ENABLED && options.use_user && !prepared.user_empty)
        || options.use_lower
        || options.use_exact_lower
        || options.use_external_lower
        || options.use_rules;
    let owned_lowered;
    let (lowered, changed_case) = if wants_lower {
        owned_lowered = prepared.casing.lowercase(prepared.normalised);
        (&*owned_lowered, owned_lowered != prepared.normalised)
    } else {
        // Every branch below that reads either one is disabled.
        (prepared.normalised, false)
    };
    if options.use_entities_lower
        && let Some(found) = tables.entities_lower(lowered)
    {
        return Answer {
            lemma: found,
            source: Source::EntityLower,
        };
    }
    if U::ENABLED
        && options.use_user
        && !prepared.user_empty
        && !prepared.user_exact_already_missed
        && let Some(found) = user.exact(prepared.normalised)
    {
        return Answer {
            lemma: found,
            source: Source::User,
        };
    }
    if U::ENABLED
        && options.use_user
        && !user.lower_is_empty()
        && let Some(found) = user.lower(lowered)
    {
        return Answer {
            lemma: found,
            source: Source::UserLower,
        };
    }
    if options.use_exact
        && !prepared.base_common_empty
        && !prepared.exact_already_missed
        && let Some(found) = tables.exact(prepared.normalised)
    {
        return Answer {
            lemma: found,
            source: Source::Exact,
        };
    }
    if prepared.base_common_empty {
        return identity(token);
    }
    if options.use_lower
        && let Some(found) = tables.lower(lowered)
    {
        return Answer {
            // The corpus has this lowercase word in capitals only, as a name or at
            // the start of a sentence, so its lemma need not be one.
            lemma: if changed_case {
                found
            } else {
                lowercased(found, prepared.casing)
            },
            source: Source::Lower,
        };
    }
    if options.use_exact_lower
        && (!options.use_exact || changed_case)
        && let Some(found) = tables.exact(lowered)
    {
        return Answer {
            lemma: found,
            source: Source::ExactLower,
        };
    }
    if options.use_external
        && let Some(found) =
            external.map_or_else(|| tables.external(prepared.normalised), Option::take)
    {
        return Answer {
            lemma: found,
            source: Source::External,
        };
    }
    if options.use_external_lower
        && (!options.use_external || changed_case)
        && let Some(found) = tables.external(lowered)
    {
        if options.use_rules
            && let Some(guesser) = tables.guesser()
        {
            return capitalised(guesser, prepared, lowered, sentence_initial, found);
        }
        return Answer {
            lemma: found,
            source: Source::ExternalLower,
        };
    }
    if !prepared.respelled
        && !prepared.normalised.is_ascii()
        && let Some(answer) = respelled(tables, token, options, prepared, user)
    {
        return answer;
    }
    if options.use_rules
        && let Some(guessed) = guess(
            tables,
            prepared.normalised,
            lowered,
            sentence_initial,
            options,
        )
    {
        return Answer {
            lemma: Cow::Owned(guessed),
            source: Source::Rule,
        };
    }
    identity(token)
}

/// The dictionaries know the word in lowercase only: its capitals may make it
/// another one.
#[cold]
#[inline(never)]
fn capitalised<'a>(
    guesser: &Guesser,
    prepared: &Prepared<'_>,
    lowered: &str,
    sentence_initial: bool,
    found: Cow<'a, str>,
) -> Answer<'a> {
    let better = guesser.guess(prepared.normalised, lowered, sentence_initial, Some(&found));
    better.map_or(
        Answer {
            lemma: found,
            source: Source::ExternalLower,
        },
        |lemma| Answer {
            lemma: Cow::Owned(lemma),
            source: Source::Rule,
        },
    )
}

/// What the tables hold for an unknown word in another spelling.
#[cold]
#[inline(never)]
fn respelled<'a, T: Tables + ?Sized, U: UserTables + ?Sized>(
    tables: &'a T,
    token: &'a str,
    mut options: Options,
    prepared: &Prepared<'_>,
    user: &'a U,
) -> Option<Answer<'a>> {
    let spelling = normalization::respelled(prepared.normalised, prepared.casing)?;
    if options.use_entities
        && let Some(lemma) = tables.entities(&spelling)
    {
        return Some(Answer {
            lemma,
            source: Source::Entity,
        });
    }
    options.use_rules = false;
    let prepared = Prepared {
        normalised: &spelling,
        exact_already_missed: false,
        user_exact_already_missed: false,
        respelled: true,
        ..*prepared
    };
    let answer = continue_with(tables, token, false, options, &prepared, user, None);
    (answer.source != Source::Identity).then_some(answer)
}

const fn identity(token: &str) -> Answer<'_> {
    Answer {
        lemma: Cow::Borrowed(token),
        source: Source::Identity,
    }
}
