//! The probe for the words of a batch.
//!
//! Most words of a text have been asked for before: one look at the
//! [recent](crate::recent) ones answers them. The others are looked up a block
//! at a time, so that their waits for memory overlap.

use std::borrow::Cow;

use super::{
    Answer, Options, Source, Tables, UserTables, ambiguous, beside, lemma_after_exact,
    lemma_with_layer, nothing_else_answers, question, raw_probes, recase_surface, replaced,
};
use crate::format::{around, words_around};
use crate::lexicon::BLOCK;
use crate::neighbours::{Beside, Neighbours, Question};
use crate::normalization::Casing;
use crate::recent::{EVERY, Held, Key, Known, PLAIN, Recent, UNASKED};

/// A batch and what decides on its answers.
pub struct Batch<'t, 'a, T: ?Sized, U: ?Sized, R> {
    pub tables: &'a T,
    pub user: &'a U,
    /// The words that the owner of both sets of tables, and of no others, has answered
    /// last: the lemmas kept there are their texts.
    pub recent: Option<&'a Recent>,
    pub tokens: &'t [&'a str],
    /// Whether the neighbours choose between the lemmas of an ambiguous word.
    pub beside: bool,
    /// The casing where `token_case = surface`.
    pub surface: Option<Casing>,
    /// The sentence start and the options of each token.
    pub row: R,
}

/// A block for the few unknown words of a short sentence: to prepare and to walk a whole
/// [`BLOCK`] takes longer than to look them up.
const FEW: usize = 8;

/// An ambiguous word: its row, its number, and whether the corpus table gave its
/// answer.
type Choice = (usize, u32, bool);

/// What is noted of a batch beside the lemmas.
#[derive(Default)]
struct Notes {
    /// The ambiguous words, `count` of them, the rest is free. No room for any where the
    /// neighbours choose nothing.
    choices: Vec<Choice>,
    count: usize,
    /// Each token as its neighbours know it, zero while none has asked.
    beside: Vec<Beside>,
    /// The source of each lemma, for a caller who wants to know.
    sources: Vec<Source>,
}

impl Notes {
    /// Takes down where a lemma comes from, see [`Known`], and the row if its word is
    /// ambiguous: that in any case, as nothing foretells which words are.
    #[inline]
    fn note(&mut self, index: usize, places: u8, form: u32) {
        if let Some(source) = self.sources.get_mut(index) {
            *source = Known::source(places);
        }
        if let Some(free) = self.choices.get_mut(self.count) {
            *free = (index, form, places == EVERY);
        }
        self.count = self.count.wrapping_add(usize::from(form < UNASKED));
    }
}

/// Keeps the lemma of a token for its places, see [`Known`], if it has any.
#[expect(
    clippy::ptr_arg,
    reason = "a borrowed lemma has its text in the tables, an owned one nowhere"
)]
#[inline]
fn keep<'a>(
    recent: &mut Held<'a>,
    word: Key,
    (places, form): (u8, u32),
    token: &str,
    lemma: &Cow<'a, str>,
) {
    if places << 4 == 0 {
        return;
    }
    let known = Known {
        places,
        form,
        beside: Beside::default(),
    };
    let lemma = Some(lemma).filter(|lemma| **lemma != token);
    // SAFETY: a lemma that is not the token, and not made here, is a text of the tables,
    // whose owner has these words, see `Batch::recent`.
    unsafe { recent.keep(word, lemma, known) };
}

impl<'a, T, U, R> Batch<'_, 'a, T, U, R>
where
    T: Tables + ?Sized,
    U: UserTables + ?Sized,
    R: Fn(usize) -> (bool, Options),
{
    pub fn lemmas(&self) -> Vec<Cow<'a, str>> {
        if self.tables.is_empty() && self.user.is_empty() {
            return self.tokens.iter().copied().map(Cow::Borrowed).collect();
        }
        if let &[token] = self.tokens {
            return vec![self.answer(token).lemma];
        }
        self.ask(&mut Notes::default())
    }

    /// The lemmas and where each comes from.
    pub fn answers(&self) -> Vec<Answer<'a>> {
        let mut notes = Notes {
            sources: vec![Source::Exact; self.tokens.len()],
            ..Notes::default()
        };
        let lemmas = self.ask(&mut notes).into_iter().zip(notes.sources);
        lemmas
            .map(|(lemma, source)| Answer { lemma, source })
            .collect()
    }

    /// What the neighbours know, if they choose here.
    fn model(&self) -> Option<&'a Neighbours> {
        self.tables.neighbours().filter(|_| self.beside)
    }

    fn ask(&self, notes: &mut Notes) -> Vec<Cow<'a, str>> {
        let tokens = self.tokens.iter().copied();
        let model = self.model();
        if model.is_some() {
            notes.choices = vec![Choice::default(); self.tokens.len()];
        }
        let mut recent = self
            .recent
            .and_then(|recent| recent.hold(self.tokens.len()));
        let early = recent
            .as_mut()
            .is_none_or(|recent| recent.are_early(self.tokens.len()));
        // The corpus table comes before the recent words.
        let direct = self.user.is_empty() && self.tables.are_light() && (model.is_none() || early);
        let mut lemmas: Vec<_>;
        if direct {
            let mut others = Vec::new();
            let from_exact = |(index, token): (usize, &'a str)| {
                let options = (self.row)(index).1;
                if self.probes(options).1
                    && !options.protected
                    && let Some(found) = self.tables.exact(token)
                {
                    let form = model.and_then(|model| {
                        let key = Neighbours::form_key(token);
                        self.expect_tag(key);
                        model.form(key)
                    });
                    if let Some(form) = form {
                        notes.note(index, EVERY, form);
                    }
                    return found;
                }
                others.push(index);
                Cow::Borrowed(token)
            };
            lemmas = tokens.enumerate().map(from_exact).collect();
            let others = others.into_iter();
            self.recall(others, true, recent.as_mut(), &mut lemmas, notes);
        } else {
            lemmas = tokens.map(Cow::Borrowed).collect();
            let rows = 0..self.tokens.len();
            if model.is_some_and(|model| model.edges().is_some()) {
                notes.beside = vec![Beside::default(); self.tokens.len()];
            }
            self.recall(rows, false, recent.as_mut(), &mut lemmas, notes);
        }
        // Few of the neighbours are kept while the table answers itself.
        self.choose(notes, recent.as_mut().filter(|_| !direct), &mut lemmas);
        drop(recent);
        lemmas
    }

    /// The answer to a token by itself, whose row is the first. The tables that see it as it
    /// stands are asked before the recent words: a look there costs less than their lock.
    pub fn answer(&self, token: &'a str) -> Answer<'a> {
        let options = (self.row)(0).1;
        let answer = |lemma, source| Answer { lemma, source };
        if options.protected {
            return answer(Cow::Borrowed(token), Source::Protected);
        }
        let (user_exact, exact) = self.probes(options);
        if user_exact && let Some(lemma) = self.user.exact(token) {
            return answer(lemma, Source::User);
        }
        if exact && let Some(lemma) = self.tables.exact(token) {
            return answer(lemma, Source::Exact);
        }
        if nothing_else_answers(self.tables, options, self.is_user_empty(options)) {
            return answer(Cow::Borrowed(token), Source::Identity);
        }
        let place = self.place(0);
        let key = Key::of(token).filter(|_| place != 0);
        let mut recent = key.and_then(|key| Some((self.recent?.hold(1)?, key)));
        if let Some((recent, key)) = &mut recent
            && let Some((lemma, known)) = recent.get(*key)
            && known.places & place != 0
        {
            let lemma = lemma.unwrap_or(Cow::Borrowed(token));
            return answer(lemma, Known::source(known.places));
        }
        let answer = self.after_exact(0, token, None);
        if let Some((recent, key)) = &mut recent {
            // Nobody has looked here whether the neighbours decide on the word.
            let places = Known::at(answer.source, place);
            keep(recent, *key, (places, UNASKED), token, &answer.lemma);
        }
        answer
    }

    /// Answers the tokens of some rows, which stand for their own lemmas so far,
    /// from the recent words or by looking them up. `missed`: the corpus table does
    /// not hold them as they stand.
    fn recall(
        &self,
        rows: impl Iterator<Item = usize>,
        missed: bool,
        mut recent: Option<&mut Held<'a>>,
        lemmas: &mut [Cow<'a, str>],
        notes: &mut Notes,
    ) {
        let mut unknown = Vec::new();
        for index in rows {
            let (Some(token), Some(lemma)) = (self.tokens.get(index), lemmas.get_mut(index)) else {
                continue;
            };
            let options = (self.row)(index).1;
            if options.protected {
                notes.note(index, Known::at(Source::Protected, 0), PLAIN);
                continue;
            }
            let ((user_exact, exact), place) = (self.probes(options), self.place(index));
            let key = Key::of(token);
            if (exact || place != 0)
                && let Some(recent) = &mut recent
                && let Some((found, known)) = key.and_then(|key| recent.get(key))
                && (known.places & place != 0 || exact && known.places == EVERY)
                && known.form != UNASKED
            {
                if let Some(found) = found {
                    *lemma = found;
                }
                if let Some(beside) = notes.beside.get_mut(index) {
                    *beside = known.beside;
                }
                notes.note(index, known.places, known.form);
                continue;
            }
            if user_exact && let Some(found) = self.user.exact(token) {
                *lemma = found;
                let places = Known::at(Source::User, place);
                if let (Some(recent), Some(key)) = (&mut recent, key) {
                    keep(recent, key, (places, PLAIN), token, lemma);
                }
                notes.note(index, places, PLAIN);
                continue;
            }
            if unknown.is_empty() {
                unknown.reserve_exact(BLOCK);
            }
            unknown.push((index, key));
            if unknown.len() == BLOCK {
                self.look_up::<BLOCK>(&unknown, missed, recent.as_deref_mut(), lemmas, notes);
                unknown.clear();
            }
        }
        if unknown.len() > FEW {
            self.look_up::<BLOCK>(&unknown, missed, recent, lemmas, notes);
        } else if !unknown.is_empty() {
            self.look_up::<FEW>(&unknown, missed, recent, lemmas, notes);
        }
    }

    /// The answer for a token that the corpus table does not hold as it stands, with what
    /// the outside dictionary has for it, if that is known already.
    fn after_exact(
        &self,
        index: usize,
        token: &'a str,
        external: Option<&mut Option<Cow<'a, str>>>,
    ) -> Answer<'a> {
        let (sentence_initial, options) = (self.row)(index);
        let mut answer = lemma_after_exact(
            self.tables,
            self.user,
            token,
            sentence_initial,
            options,
            self.is_user_empty(options),
            external,
        );
        if let Some(casing) = self.surface {
            recase_surface(&mut answer, token, sentence_initial, casing);
        }
        answer
    }

    fn is_user_empty(&self, options: Options) -> bool {
        !U::ENABLED || !options.use_user || self.user.is_empty()
    }

    /// The tables that see the token as it stands, see [`raw_probes`].
    #[inline]
    fn probes(&self, options: Options) -> (bool, bool) {
        raw_probes(self.user, options, self.is_user_empty(options))
    }

    /// Whether the user's entries come before what the corpus table says, if there are any:
    /// only then does the answer hold for everybody who asks that table first.
    fn is_whole(&self, options: Options) -> bool {
        options.use_user || self.user.is_empty()
    }

    /// All that an answer depends on beside the token, as one of the lower four bits;
    /// zero when unusual options have a say in it. The corpus table answers everywhere.
    #[inline]
    fn place(&self, index: usize) -> u8 {
        let (sentence_initial, options) = (self.row)(index);
        let usual = Options {
            use_user: options.use_user,
            ..Options::default()
        };
        if !self.is_whole(options) || options != usual {
            return 0;
        }
        1 << (u8::from(sentence_initial) | u8::from(self.surface.is_some()) << 1)
    }

    /// Brings the usual tag of a new word near: most are beside an ambiguous one.
    #[inline]
    fn expect_tag(&self, key: u64) {
        if let Some(tags) = self.tables.usual_tags().filter(|_| self.beside) {
            tags.expect(key);
        }
    }

    /// Looks up to `N` tokens up that neither the user nor the recent words answer.
    #[inline(never)]
    fn look_up<const N: usize>(
        &self,
        rows: &[(usize, Option<Key>)],
        missed: bool,
        mut recent: Option<&mut Held<'a>>,
        lemmas: &mut [Cow<'a, str>],
        notes: &mut Notes,
    ) {
        let tables = self.tables;
        let model = tables.neighbours();
        let (mut texts, mut keys) = ([""; N], [0; N]);
        for (((index, _), text), key) in rows.iter().zip(&mut texts).zip(&mut keys) {
            *text = self.tokens.get(*index).copied().unwrap_or_default();
            if let Some(model) = model {
                *key = Neighbours::form_key(text);
                model.expect_form(*key);
                self.expect_tag(*key);
            }
        }
        let texts = texts.get(..rows.len()).unwrap_or_default();
        let sees_token = |index| self.probes((self.row)(index).1).1;
        let found = if !missed && rows.iter().any(|&(index, _)| sees_token(index)) {
            tables.exact_block::<N>(texts)
        } else {
            [const { None }; N]
        };
        let (mut others, mut count) = ([""; N], 0_usize);
        for (text, _) in texts
            .iter()
            .zip(&found)
            .filter(|(_, found)| found.is_none())
        {
            if let Some(place) = others.get_mut(count) {
                *place = text;
            }
            count = count.saturating_add(1);
        }
        let others = others.get(..count).unwrap_or_default();
        let mut external = if others.is_empty() {
            None
        } else {
            tables.expect_lower::<N>(others);
            tables.external_block::<N>(others)
        };
        let mut external = external.iter_mut().flatten();
        for (((&(index, word), token), key), found) in rows.iter().zip(texts).zip(keys).zip(found) {
            let external = found.is_none().then(|| external.next()).flatten();
            let Some(lemma) = lemmas.get_mut(index) else {
                continue;
            };
            let options = (self.row)(index).1;
            let form;
            let places;
            if sees_token(index)
                && let Some(found) = found
            {
                *lemma = found;
                form = model.and_then(|model| model.form(key));
                places = EVERY;
            } else if nothing_else_answers(tables, options, self.is_user_empty(options)) {
                notes.note(index, Known::at(Source::Identity, 0), PLAIN);
                continue;
            } else {
                let answer = self.after_exact(index, token, external);
                // Another spelling of the token may still be in the corpus table.
                form = model
                    .filter(|_| matches!(answer.source, Source::Exact | Source::ExactLower))
                    .and_then(|model| ambiguous(tables, model, token, key));
                places = Known::at(answer.source, self.place(index));
                *lemma = answer.lemma;
            }
            let form = form.unwrap_or(PLAIN);
            if let (Some(recent), Some(word)) = (&mut recent, word)
                && self.is_whole(options)
            {
                keep(recent, word, (places, form), token, lemma);
            }
            notes.note(index, places, form);
        }
    }

    /// Puts the lemmas that the neighbours choose in place of the usual ones.
    fn choose(
        &self,
        notes: &mut Notes,
        mut recent: Option<&mut Held<'a>>,
        lemmas: &mut [Cow<'a, str>],
    ) {
        let Some(model) = self.model() else {
            return;
        };
        let Notes {
            choices,
            count,
            beside,
            sources,
        } = notes;
        if *count > 0 && model.edges().is_some() {
            beside.resize(self.tokens.len(), Beside::default());
        }
        for choices in choices.get(..*count).unwrap_or_default().chunks(BLOCK) {
            let mut questions = [None; BLOCK];
            for (question, &(index, form, _)) in questions.iter_mut().zip(choices) {
                *question = self.question(model, index, form, beside, recent.as_deref_mut());
                if let Some(question) = question {
                    model.expect_votes(form, question);
                }
            }
            for (question, &(index, form, held)) in questions.iter().zip(choices) {
                let Some(lemma) = question.as_ref().and_then(|asked| model.lemma(form, asked))
                else {
                    continue;
                };
                let source = self.replace(index, held, lemma, lemmas);
                if let Some(place) = sources.get_mut(index) {
                    *place = source;
                }
            }
        }
    }

    /// What the ambiguous word in a row asks the words around it.
    #[inline]
    fn question(
        &self,
        model: &Neighbours,
        index: usize,
        form: u32,
        beside: &mut [Beside],
        mut recent: Option<&mut Held<'a>>,
    ) -> Option<Question> {
        let opens = |index| (self.row)(index).0;
        let Some([start, end]) = model.edges() else {
            let words = words_around(self.tokens, index, opens);
            return question(self.tables, model, form, words);
        };
        let places = around(self.tokens.len(), index, opens);
        let mut found = [start, start, end, end];
        for (found, place) in found.iter_mut().zip(places) {
            if let Some(at) = place
                && let Some(known) = beside.get_mut(at)
            {
                if *known == Beside::default() {
                    *known = self.beside(at, recent.as_deref_mut());
                }
                *found = *known;
            }
        }
        model.question(found)
    }

    /// The token in a row as its neighbours know it, which the recent words then tell.
    #[inline(never)]
    fn beside(&self, index: usize, recent: Option<&mut Held<'a>>) -> Beside {
        let token = self.tokens.get(index).copied().unwrap_or_default();
        let known = beside(self.tables, token, Neighbours::form_key(token));
        if let (Some(recent), Some(word)) = (recent, Key::of(token)) {
            recent.tell(word, known);
        }
        known
    }

    #[cold]
    fn replace(
        &self,
        index: usize,
        held: bool,
        lemma: &'a str,
        lemmas: &mut [Cow<'a, str>],
    ) -> Source {
        let (Some(token), Some(place)) = (self.tokens.get(index), lemmas.get_mut(index)) else {
            return Source::Identity;
        };
        if held {
            *place = Cow::Borrowed(lemma);
            return Source::Context;
        }
        let (sentence_initial, options) = (self.row)(index);
        let mut answer = lemma_with_layer(self.tables, self.user, token, sentence_initial, options);
        if let Some(casing) = self.surface {
            recase_surface(&mut answer, token, sentence_initial, casing);
        }
        let answer = replaced(answer, lemma, token, sentence_initial, self.surface);
        *place = answer.lemma;
        answer.source
    }
}
