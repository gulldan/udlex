//! Several whole sentences per probe, one list of answers per sentence.

use std::borrow::Cow;
use std::collections::VecDeque;

use super::{LayeredLexicon, Lexicon};
use crate::Options;

/// Check the target only between sentences, so even a very long sentence keeps
/// its neighbours. The same limit on rows bounds read-ahead for empty input.
const TARGET: usize = 512;

fn sentences<'a>(
    input: impl IntoIterator<Item = impl IntoIterator<Item = &'a str>>,
    lookup: impl Fn(&[&'a str], &[bool]) -> Vec<Cow<'a, str>>,
) -> impl Iterator<Item = Vec<Cow<'a, str>>> {
    let mut input = input.into_iter().fuse();
    let mut tokens = Vec::with_capacity(TARGET);
    let mut starts = Vec::with_capacity(TARGET);
    let mut lengths = VecDeque::new();
    let mut answers = Vec::new().into_iter();
    let mut single = None;
    std::iter::from_fn(move || {
        if lengths.is_empty() {
            if let Some(word) = single.take() {
                return Some(lookup(&[word], &[true]));
            }
            tokens.clear();
            starts.clear();
            for sentence in &mut input {
                let first = tokens.len();
                tokens.extend(sentence);
                let length = tokens.len().saturating_sub(first);
                // A one-word sentence takes the scalar path in Batch::lemmas.
                // A context model must not change it when sentences are grouped.
                if length == 1 {
                    if lengths.is_empty() {
                        return Some(lookup(&tokens, &[true]));
                    }
                    single = tokens.pop();
                    break;
                }
                lengths.push_back(length);
                if length != 0 {
                    starts.push(true);
                    starts.resize(tokens.len(), false);
                }
                if tokens.len() >= TARGET || lengths.len() >= TARGET {
                    break;
                }
            }
            lengths.front()?;
            answers = lookup(&tokens, &starts).into_iter();
        }
        let length = lengths.pop_front()?;
        Some(answers.by_ref().take(length).collect())
    })
}

impl Lexicon {
    /// Lemmatises a stream of tokenised sentences, yielding one list per sentence.
    ///
    /// Each list is the answer of [`Self::lemmatize`] for that sentence. Empty
    /// sentences give empty lists. The iterator looks ahead to group whole
    /// sentences, aiming for 512 tokens at a time. For a caller waiting for an
    /// immediate answer to one sentence, use [`Self::lemmatize`].
    ///
    /// ```no_run
    /// use udlex_rs::Lexicon;
    ///
    /// let lexicon = Lexicon::open("bundle/rus")?;
    /// let lines = "Из\tстали\nОни\tстали";
    /// let sentences = lines.lines().map(|line| line.split('\t'));
    /// for lemmas in lexicon.lemmatize_many(sentences) {
    ///     println!("{}", lemmas.join(" "));
    /// }
    /// # Ok::<(), udlex_rs::Error>(())
    /// ```
    pub fn lemmatize_many<'a>(
        &'a self,
        input: impl IntoIterator<Item = impl IntoIterator<Item = &'a str>>,
    ) -> impl Iterator<Item = Vec<Cow<'a, str>>> {
        sentences(input, |tokens, starts| {
            self.lemmatize_with(tokens, true, |index| {
                (
                    starts.get(index).copied().unwrap_or(false),
                    Options::default(),
                )
            })
        })
    }
}

impl LayeredLexicon {
    /// See [`Lexicon::lemmatize_many`]. The user dictionary takes precedence.
    pub fn lemmatize_many<'a>(
        &'a self,
        input: impl IntoIterator<Item = impl IntoIterator<Item = &'a str>>,
    ) -> impl Iterator<Item = Vec<Cow<'a, str>>> {
        sentences(input, |tokens, starts| {
            self.lemmatize_with(tokens, true, |index| {
                (
                    starts.get(index).copied().unwrap_or(false),
                    Options::default(),
                )
            })
        })
    }
}
