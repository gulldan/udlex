//! A base lexicon plus one independent manual override snapshot.

use std::borrow::Cow;

use super::{Error, Lexicon, Meta, Result};
use crate::probe::{self, Options};
use crate::recent::Recent;
use crate::{UserDictionary, UserDictionaryMeta};

/// Immutable composition of a trained base lexicon and a manual user layer.
pub struct LayeredLexicon {
    base: Lexicon,
    user: UserDictionary,
    /// The words that both have answered together. The base keeps those of its own.
    recent: Recent,
}

impl std::fmt::Debug for LayeredLexicon {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LayeredLexicon")
            .field("base", &self.base)
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

/// `ara` and `fas` are the broad names of `arb` and `pes`.
fn exact_code(iso639_3: &str) -> &str {
    match iso639_3 {
        "ara" => "arb",
        "fas" => "pes",
        code => code,
    }
}

impl LayeredLexicon {
    /// Combine two already authenticated snapshots of the same ISO language.
    ///
    /// # Errors
    ///
    /// Returns an error if the user layer's ISO differs from the base
    /// metadata. Neither object is modified.
    pub fn new(base: Lexicon, user: UserDictionary) -> Result<Self> {
        if exact_code(&base.meta().iso639_3) != exact_code(user.iso639_3()) {
            return Err(Error::Invalid {
                path: std::path::PathBuf::from("<layered-lexicon>"),
                message: format!(
                    "base ISO {:?} does not match user dictionary ISO {:?}",
                    base.meta().iso639_3,
                    user.iso639_3()
                ),
            });
        }
        let recent = Recent::default();
        Ok(Self { base, user, recent })
    }

    /// Trained base snapshot.
    #[must_use]
    pub const fn base(&self) -> &Lexicon {
        &self.base
    }

    /// Manual override snapshot.
    #[must_use]
    pub const fn user_dictionary(&self) -> &UserDictionary {
        &self.user
    }

    /// Base metadata; `variant`, `source`, and training fields describe only
    /// the trained artifact.
    #[must_use]
    pub const fn base_meta(&self) -> &Meta {
        self.base.meta()
    }

    /// User-generation metadata.
    #[must_use]
    pub const fn user_meta(&self) -> &UserDictionaryMeta {
        self.user.meta()
    }

    /// Composite quality is unknown without a separate gold evaluation.
    /// An authenticated empty generation cannot change an answer and therefore
    /// retains the base verdict.
    #[must_use]
    pub fn is_useful(&self) -> Option<bool> {
        if self.user.is_empty() {
            self.base.is_useful()
        } else {
            None
        }
    }

    /// Base-only quality verdict retained under an explicit name.
    #[must_use]
    pub fn base_is_useful(&self) -> Option<bool> {
        self.base.is_useful()
    }

    /// See [`Lexicon::ensure_entities`].
    ///
    /// # Errors
    ///
    /// Never.
    pub const fn ensure_entities(&self) -> Result<()> {
        self.base.ensure_entities()
    }

    /// Always true; see [`Lexicon::ensure_entities`].
    #[must_use]
    pub const fn entities_ready(&self) -> bool {
        self.base.entities_ready()
    }

    /// Effective span conventions inherited from the base generation.
    #[must_use]
    pub const fn span_conventions(&self) -> probe::SpanConventions {
        self.base.span_conventions()
    }

    /// Override span conventions on this detached layered object.
    ///
    /// The user dictionary has no phrase namespace of its own, so the
    /// conventions remain a property of the base lexicon.
    pub const fn set_span_conventions(&mut self, conventions: probe::SpanConventions) {
        self.base.set_span_conventions(conventions);
    }

    /// Lemmatize one token under the default layered profile.
    #[must_use]
    pub fn lemma<'a>(&'a self, token: &'a str, sentence_initial: bool) -> Cow<'a, str> {
        self.lemma_with(token, sentence_initial, Options::default())
    }

    /// Lemmatize one token with explicit probe options.
    #[must_use]
    pub fn lemma_with<'a>(
        &'a self,
        token: &'a str,
        sentence_initial: bool,
        options: Options,
    ) -> Cow<'a, str> {
        self.lemma_with_info(token, sentence_initial, options).lemma
    }

    /// Lemmatize one token and retain exact provenance.
    #[must_use]
    pub fn lemma_with_info<'a>(
        &'a self,
        token: &'a str,
        sentence_initial: bool,
        options: Options,
    ) -> probe::Answer<'a> {
        self.batch(&[], false, |_| (sentence_initial, options))
            .answer(token)
    }

    /// See [`Lexicon::lemma_in_context`]; a user-layer answer is never overridden.
    #[must_use]
    pub fn lemma_in_context<'a>(
        &'a self,
        token: &'a str,
        sentence_initial: bool,
        options: Options,
        upos: Option<&str>,
        previous: Option<&str>,
        next: Option<&str>,
    ) -> probe::Answer<'a> {
        let words = probe::nearest(previous, next);
        self.lemma_among(token, sentence_initial, options, upos, words)
    }

    /// See [`Lexicon::lemma_among`].
    fn lemma_among<'a>(
        &'a self,
        token: &'a str,
        sentence_initial: bool,
        options: Options,
        upos: Option<&str>,
        words: [&str; 4],
    ) -> probe::Answer<'a> {
        let answer = self.lemma_with_info(token, sentence_initial, options);
        self.base
            .answer_among(answer, token, sentence_initial, upos, words)
    }

    /// Canonicalize an already-delimited span and retain provenance.
    #[must_use]
    pub fn lemma_span_with_info<'a>(
        &'a self,
        span: &'a str,
        tokens: &[&str],
        separators: Option<&[&str]>,
        sentence_initial: bool,
        options: Options,
    ) -> probe::Answer<'a> {
        probe::span_lemma_with_user(
            &self.base,
            &self.user,
            span,
            tokens,
            separators,
            sentence_initial,
            options,
        )
    }

    /// Canonicalize a whole-string span.
    ///
    /// # Errors
    ///
    /// Returns [`crate::SurfaceError`] for an empty, whitespace-only, or
    /// untrimmed surface.
    pub fn lemma_span_text_with_info<'a>(
        &'a self,
        text: &'a str,
        sentence_initial: bool,
        options: Options,
    ) -> std::result::Result<probe::Answer<'a>, crate::SurfaceError> {
        let (tokens, gaps) = crate::split_surface(text)?;
        let separators = (!gaps.is_empty()).then_some(gaps.as_slice());
        Ok(self.lemma_span_with_info(text, &tokens, separators, sentence_initial, options))
    }

    /// Whether an enabled stored table, including an identity override,
    /// answers this token.
    #[must_use]
    pub fn knows(&self, token: &str) -> bool {
        self.knows_with(token, false, Options::default())
    }

    /// Coverage query with explicit options and suffix rules disabled.
    #[must_use]
    pub fn knows_with(&self, token: &str, sentence_initial: bool, mut options: Options) -> bool {
        options.use_rules = false;
        probe::answered_with_user(&self.base, &self.user, token, sentence_initial, options)
    }

    /// See [`Lexicon::lemmatize`]; the neighbours override no user entry.
    #[must_use]
    pub fn lemmatize<'a>(&'a self, tokens: &[&'a str]) -> Vec<Cow<'a, str>> {
        self.lemmatize_with(tokens, true, |index| (index == 0, Options::default()))
    }

    /// See [`Lexicon::lemmatize_with`].
    #[inline]
    pub(crate) fn lemmatize_with<'a>(
        &'a self,
        tokens: &[&'a str],
        beside: bool,
        row: impl Fn(usize) -> (bool, Options),
    ) -> Vec<Cow<'a, str>> {
        self.batch(tokens, beside, row).lemmas()
    }

    #[inline]
    fn batch<'t, 'a, R>(
        &'a self,
        tokens: &'t [&'a str],
        beside: bool,
        row: R,
    ) -> probe::Batch<'t, 'a, Lexicon, UserDictionary, R> {
        let (tables, user, surface) = (&self.base, &self.user, self.base.recasing());
        probe::Batch {
            tables,
            user,
            recent: Some(&self.recent),
            tokens,
            beside,
            surface,
            row,
        }
    }

    /// Lemmatize one sentence with provenance and one probe per token.
    #[must_use]
    pub fn lemmatize_with_info<'a>(&'a self, tokens: &[&'a str]) -> Vec<probe::Answer<'a>> {
        let row = |index| (index == 0, Options::default());
        self.batch(tokens, true, row).answers()
    }
}

/// A base lexicon, or one with a user layer attached: what a binding holds.
///
/// Matched once per scalar call and once outside each batch, so the base
/// [`Lexicon`] hot loop stays monomorphized and pays no user-layer miss.
#[derive(Debug)]
pub enum RuntimeLexicon {
    /// No user layer was supplied.
    Base(Box<Lexicon>),
    /// A user layer sits in front of the base.
    Layered(Box<LayeredLexicon>),
}

impl RuntimeLexicon {
    /// Open `base`, attaching `user` when one was supplied.
    ///
    /// # Errors
    ///
    /// Returns an error if the user layer belongs to another language.
    pub fn new(base: Lexicon, user: Option<UserDictionary>) -> Result<Self> {
        Ok(match user {
            Some(user) => Self::Layered(Box::new(LayeredLexicon::new(base, user)?)),
            None => Self::Base(Box::new(base)),
        })
    }

    /// Trained base snapshot.
    #[must_use]
    pub const fn base(&self) -> &Lexicon {
        match self {
            Self::Base(base) => base,
            Self::Layered(layered) => layered.base(),
        }
    }

    /// Base metadata.
    #[must_use]
    pub const fn meta(&self) -> &Meta {
        self.base().meta()
    }

    /// See [`Lexicon::span_options`].
    #[must_use]
    pub fn span_options(&self) -> Options {
        self.base().span_options()
    }

    /// Span conventions currently in force.
    #[must_use]
    pub const fn span_conventions(&self) -> probe::SpanConventions {
        match self {
            Self::Base(base) => base.span_conventions(),
            Self::Layered(layered) => layered.span_conventions(),
        }
    }

    /// Override the measured span conventions; for the acceptance machinery.
    pub const fn set_span_conventions(&mut self, conventions: probe::SpanConventions) {
        match self {
            Self::Base(base) => base.set_span_conventions(conventions),
            Self::Layered(layered) => layered.set_span_conventions(conventions),
        }
    }

    /// See [`Lexicon::ensure_entities`].
    ///
    /// # Errors
    ///
    /// Never.
    pub const fn ensure_entities(&self) -> Result<()> {
        self.base().ensure_entities()
    }

    /// Always true; see [`Lexicon::ensure_entities`].
    #[must_use]
    pub const fn entities_ready(&self) -> bool {
        self.base().entities_ready()
    }

    /// See [`Lexicon::lemma_with`].
    #[must_use]
    pub fn lemma_with<'a>(
        &'a self,
        token: &'a str,
        sentence_initial: bool,
        options: Options,
    ) -> Cow<'a, str> {
        match self {
            Self::Base(base) => base.lemma_with(token, sentence_initial, options),
            Self::Layered(layered) => layered.lemma_with(token, sentence_initial, options),
        }
    }

    /// See [`Lexicon::lemmatize_with`].
    #[cfg(feature = "python")]
    pub(crate) fn lemmatize_with<'a>(
        &'a self,
        tokens: &[&'a str],
        beside: bool,
        row: impl Fn(usize) -> (bool, Options),
    ) -> Vec<Cow<'a, str>> {
        match self {
            Self::Base(base) => base.lemmatize_with(tokens, beside, row),
            Self::Layered(layered) => layered.lemmatize_with(tokens, beside, row),
        }
    }

    /// [`Self::lemmatize_with`] with the stage of every answer.
    #[cfg(feature = "python")]
    pub(crate) fn answers_with<'a>(
        &'a self,
        tokens: &[&'a str],
        beside: bool,
        row: impl Fn(usize) -> (bool, Options),
    ) -> Vec<probe::Answer<'a>> {
        match self {
            Self::Base(base) => base.batch(tokens, beside, row).answers(),
            Self::Layered(layered) => layered.batch(tokens, beside, row).answers(),
        }
    }

    /// See [`Lexicon::lemma_with_info`].
    #[must_use]
    pub fn lemma_with_info<'a>(
        &'a self,
        token: &'a str,
        sentence_initial: bool,
        options: Options,
    ) -> probe::Answer<'a> {
        match self {
            Self::Base(base) => base.lemma_with_info(token, sentence_initial, options),
            Self::Layered(layered) => layered.lemma_with_info(token, sentence_initial, options),
        }
    }

    /// See [`Lexicon::lemma_in_context`].
    #[must_use]
    pub fn lemma_in_context<'a>(
        &'a self,
        token: &'a str,
        sentence_initial: bool,
        options: Options,
        upos: Option<&str>,
        previous: Option<&str>,
        next: Option<&str>,
    ) -> probe::Answer<'a> {
        let words = probe::nearest(previous, next);
        self.lemma_among(token, sentence_initial, options, upos, words)
    }

    /// [`Self::lemma_in_context`] with two words on each side, as
    /// [`words_around`](crate::format::words_around) gives them; four empty words
    /// leave the neighbours out.
    #[must_use]
    pub fn lemma_among<'a>(
        &'a self,
        token: &'a str,
        sentence_initial: bool,
        options: Options,
        upos: Option<&str>,
        words: [&str; 4],
    ) -> probe::Answer<'a> {
        match self {
            Self::Base(base) => base.lemma_among(token, sentence_initial, options, upos, words),
            Self::Layered(layered) => {
                layered.lemma_among(token, sentence_initial, options, upos, words)
            }
        }
    }

    /// See [`Lexicon::lemma_span_with_info`].
    #[must_use]
    pub fn lemma_span_with_info<'a>(
        &'a self,
        span: &'a str,
        tokens: &[&str],
        separators: Option<&[&str]>,
        sentence_initial: bool,
        options: Options,
    ) -> probe::Answer<'a> {
        match self {
            Self::Base(base) => {
                base.lemma_span_with_info(span, tokens, separators, sentence_initial, options)
            }
            Self::Layered(layered) => {
                layered.lemma_span_with_info(span, tokens, separators, sentence_initial, options)
            }
        }
    }

    /// See [`Lexicon::knows_with`].
    #[must_use]
    pub fn knows_with(&self, token: &str, sentence_initial: bool, options: Options) -> bool {
        match self {
            Self::Base(base) => base.knows_with(token, sentence_initial, options),
            Self::Layered(layered) => layered.knows_with(token, sentence_initial, options),
        }
    }

    /// Whether a non-empty user layer is attached.
    #[must_use]
    pub const fn has_user_dictionary(&self) -> bool {
        matches!(self, Self::Layered(layered) if !layered.user_dictionary().is_empty())
    }

    /// Active manual override count.
    #[must_use]
    pub const fn user_entries(&self) -> u64 {
        match self {
            Self::Base(_) => 0,
            Self::Layered(layered) => layered.user_dictionary().len(),
        }
    }

    /// Resolved user generation, if a layer is attached.
    #[must_use]
    pub fn user_generation(&self) -> Option<&str> {
        match self {
            Self::Base(_) => None,
            Self::Layered(layered) => Some(layered.user_dictionary().generation()),
        }
    }

    /// Held-out accuracy, unknown once a non-empty user layer changes answers.
    #[must_use]
    pub const fn composite_accuracy(&self) -> Option<f64> {
        if self.has_user_dictionary() {
            None
        } else {
            self.meta().accuracy
        }
    }

    /// Copying baseline, unknown under a non-empty user layer.
    #[must_use]
    pub const fn composite_baseline(&self) -> Option<f64> {
        if self.has_user_dictionary() {
            None
        } else {
            self.meta().baseline
        }
    }

    /// Usefulness verdict, unknown under a non-empty user layer.
    #[must_use]
    pub fn composite_is_useful(&self) -> Option<bool> {
        match self {
            Self::Base(base) => base.is_useful(),
            Self::Layered(layered) => layered.is_useful(),
        }
    }
}
