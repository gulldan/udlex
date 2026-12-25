//! The running text from which the words beside an ambiguous one are learned.

use indexmap::IndexSet;

use crate::format::around;
use crate::neighbours::{Around, Beside};
use crate::normalization::{Casing, nfc};
use crate::probe::context_word;
use crate::usual_tags::Tag;

/// A token as those beside it know it.
#[derive(Debug, Clone, Copy)]
pub struct Word {
    /// The [context word](context_word).
    pub text: u32,
    pub tag: Tag,
    opens: bool,
}

/// A token that has a lemma.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub form: u32,
    pub lemma: u32,
    pub upos: Option<u32>,
    /// Which of the [words](Text::words) it is.
    at: u32,
}

/// Sentences with their strings interned: the corpus repeats them, and a token of a
/// treebank of millions takes 28 bytes.
#[derive(Debug, Default)]
pub struct Text {
    casing: Casing,
    strings: IndexSet<String>,
    words: Vec<Word>,
    rows: Vec<Row>,
}

impl Text {
    pub fn new(casing: Casing) -> Self {
        Self {
            casing,
            ..Self::default()
        }
    }

    fn intern(&mut self, text: &str) -> Option<u32> {
        let index = match self.strings.get_index_of(text) {
            Some(index) => index,
            None => self.strings.insert_full(text.to_owned()).0,
        };
        u32::try_from(index).ok()
    }

    /// Adds a sentence: the form, the lemma and the UPOS tag of each token.
    pub fn add<'a>(
        &mut self,
        sentence: impl Iterator<Item = (&'a str, Option<&'a str>, Option<&'a str>)>,
    ) {
        for (index, (form, lemma, upos)) in sentence.enumerate() {
            let at = u32::try_from(self.words.len());
            let text = self.intern(&context_word(form, self.casing));
            let (Ok(at), Some(text)) = (at, text) else {
                return;
            };
            self.words.push(Word {
                text,
                tag: upos.map_or(Tag::OTHER, Tag::named),
                opens: index == 0,
            });
            let upos = upos.and_then(|tag| self.intern(tag));
            if let Some(lemma) = lemma
                && let Some(form) = self.intern(&nfc(form))
                && let Some(lemma) = self.intern(&nfc(lemma))
            {
                self.rows.push(Row {
                    form,
                    lemma,
                    upos,
                    at,
                });
            }
        }
    }

    /// The tokens that have a lemma.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// All tokens.
    pub fn words(&self) -> &[Word] {
        &self.words
    }

    /// The part of speech of a token.
    pub fn tag(&self, row: &Row) -> Tag {
        let word = self.words.get(row.at as usize);
        word.map_or(Tag::OTHER, |word| word.tag)
    }

    pub fn string(&self, id: u32) -> Option<&str> {
        self.strings.get_index(id as usize).map(String::as_str)
    }

    /// The context word of a token.
    pub fn word(&self, at: usize) -> Option<&str> {
        self.string(self.words.get(at)?.text)
    }

    /// The words around a token as `known` gives them, and the edges of the sentence
    /// where there are none. `None` for the only word of a sentence.
    pub fn around(
        &self,
        row: &Row,
        [start, end]: [Beside; 2],
        known: impl Fn(usize) -> Option<Beside>,
    ) -> Option<Around> {
        let opens = |at: usize| self.words.get(at).is_some_and(|word| word.opens);
        let places = around(self.words.len(), row.at as usize, opens);
        let [_, previous, next, _] = places;
        previous.or(next)?;
        let mut found = [start, start, end, end];
        for (found, place) in found.iter_mut().zip(places) {
            if let Some(at) = place {
                *found = known(at)?;
            }
        }
        Some(found)
    }
}
