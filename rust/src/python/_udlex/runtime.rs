use std::borrow::Cow;
use std::ffi::CStr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use pyo3::exceptions::{PyDeprecationWarning, PyTypeError};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedStr;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyList, PySequence, PyString};

use crate::lexicon::{self, RuntimeLexicon};
use crate::probe::{Answer, Options};

#[path = "runtime/config.rs"]
mod config;

use super::support::{Layout, Texts, Tokens, interpreter_id, string, text_of, to_py};
use config::RuntimeConfig;

/// One lemma together with the stage that produced it.
#[pyclass(module = "udlex", frozen)]
#[derive(Debug)]
pub struct LemmaInfo {
    /// Produced lemma text.
    #[pyo3(get)]
    lemma: Py<PyString>,
    source: crate::Source,
}

impl LemmaInfo {
    /// Keeps a plain string. One of a subclass may hold this answer in turn,
    /// a cycle that the garbage collector cannot see from here.
    fn new(lemma: Bound<'_, PyString>, source: crate::Source) -> PyResult<Self> {
        let lemma = if lemma.is_exact_instance_of::<PyString>() {
            lemma
        } else {
            PyString::new(lemma.py(), lemma.to_str()?)
        };
        let lemma = lemma.unbind();
        Ok(Self { lemma, source })
    }
}

#[pymethods]
impl LemmaInfo {
    /// The typed final stage. The members are cached for the interpreter that
    /// asks first; another one in the process has an enum of its own.
    #[getter]
    fn source(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        static MEMBERS: PyOnceLock<(i64, Vec<Py<PyAny>>)> = PyOnceLock::new();
        let member = |source: crate::Source| {
            let class = py.import("udlex._provenance")?.getattr("Source")?;
            class.call1((source.name(),)).map(Bound::unbind)
        };
        let interpreter = interpreter_id(py);
        let (owner, members) = MEMBERS.get_or_try_init(py, || {
            let members = crate::Source::ALL.into_iter().map(member);
            Ok::<_, PyErr>((interpreter, members.collect::<PyResult<_>>()?))
        })?;
        if *owner != interpreter {
            return member(self.source);
        }
        members
            .get(usize::from(self.source.code()))
            .map(|member| member.clone_ref(py))
            .ok_or_else(|| pyo3::exceptions::PyRuntimeError::new_err("unknown source code"))
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "LemmaInfo(lemma={:?}, source=Source.{})",
            self.lemma.to_str(py)?,
            self.source.member_name()
        ))
    }
}

#[cfg(test)]
#[path = "runtime/tests.rs"]
mod tests;

/// Validates an optional per-token mask.
fn validate_mask<T>(name: &str, mask: Option<&[T]>, tokens: usize) -> PyResult<()> {
    if let Some(mask) = mask
        && mask.len() != tokens
    {
        return Err(pyo3::exceptions::PyValueError::new_err(format!(
            "{name} has {} items, expected {tokens}",
            mask.len()
        )));
    }
    Ok(())
}

/// Resolves one row's sentence boundary and effective lookup profile.
fn batch_call_options(
    configured: Options,
    index: usize,
    sentence_initial: Option<&[bool]>,
    protected: Option<&[bool]>,
    entities: Option<&[bool]>,
) -> (bool, Options) {
    let initial =
        sentence_initial.map_or(index == 0, |mask| mask.get(index).copied().unwrap_or(false));
    let protected = protected
        .and_then(|mask| mask.get(index))
        .copied()
        .unwrap_or(false);
    let entity = entities
        .and_then(|mask| mask.get(index))
        .copied()
        .unwrap_or(false);
    (initial, configured.for_call(protected, entity))
}

/// Per-row masks of one batch: sentence boundaries, protection, entity profile.
type Masks<'a> = (Option<&'a [bool]>, Option<&'a [bool]>, Option<&'a [bool]>);

/// Validates the shared batch contract.
fn validate_masks(
    tokens: usize,
    (sentence_initial, protected, entities): Masks<'_>,
) -> PyResult<()> {
    validate_mask("sentence_initial", sentence_initial, tokens)?;
    validate_mask("protected", protected, tokens)?;
    validate_mask("entities", entities, tokens)
}

/// A half-open token interval and its optional inter-token text.
type TokenSpan<'a> = (isize, Option<isize>, Option<&'a [PyBackedStr]>);

/// Warn once per deprecated name to keep warnings out of per-token loops.
fn deprecated(py: Python<'_>, warned: &AtomicBool, message: &CStr) -> PyResult<()> {
    if warned.load(Ordering::Relaxed) || warned.swap(true, Ordering::Relaxed) {
        return Ok(());
    }
    PyErr::warn(py, &py.get_type::<PyDeprecationWarning>(), message, 1)
}

/// Takes the tokens into a list of our own, where the lemmas will take their places,
/// and refuses the one mistake that would pass for a list.
fn tokens_of<'py>(tokens: &Bound<'py, PyAny>, method: &str) -> PyResult<Tokens<'py>> {
    if tokens.is_instance_of::<PyString>() {
        return Err(PyTypeError::new_err(format!(
            "{method}() takes a list of tokens, not a str: split the text into \
             tokens first, or call lemma() for one word"
        )));
    }
    if tokens.is_exact_instance_of::<PyList>() {
        return Tokens::of(tokens);
    }
    if let Ok(sequence) = tokens.cast::<PySequence>() {
        return Tokens::of(sequence.to_tuple()?.as_any());
    }
    // An array or a table column is not a `collections.abc.Sequence`. Its own
    // method takes the texts out several times faster than iteration.
    for method in ["tolist", "to_list"] {
        if let Some(texts) = tokens.getattr_opt(method)?
            && let Ok(list) = texts.call0()?.cast_into::<PyList>()
        {
            return Tokens::of(list.to_tuple().as_any());
        }
    }
    let tokens = PyList::new(tokens.py(), tokens.extract::<Vec<Bound<'_, PyAny>>>()?)?;
    Tokens::of(&tokens)
}

/// Shorter batches keep the interpreter: handing it over takes longer than their
/// lookup, and threads that do so at every call hold each other up.
const DETACH_FROM: usize = 128;

/// A longer batch is answered piece by piece: a token is read, looked up and
/// answered while the processor still has it in its cache.
const PIECE: usize = 1 << 14;

/// How long a thread that runs Python keeps the interpreter from one that asks for it.
const TURN: Duration = Duration::from_millis(5);

/// The pieces that a batch answers before it gives the interpreter away again.
#[derive(Default)]
struct Kept {
    pieces: usize,
    left: usize,
}

/// Runs a lookup of a batch, beside other threads when it is long. Beside a thread that
/// runs Python the batch waits a turn after every piece, so with each such wait
/// it keeps the interpreter for twice as many pieces.
fn look_up<T: Send>(
    py: Python<'_>,
    tokens: usize,
    kept: &mut Kept,
    lookup: impl FnOnce() -> T + Send,
) -> T {
    if tokens < DETACH_FROM || kept.left > 0 {
        kept.left = kept.left.saturating_sub(1);
        return lookup();
    }
    let (found, done) = py.detach(|| (lookup(), Instant::now()));
    kept.pieces = if done.elapsed() < TURN {
        0
    } else {
        kept.pieces.saturating_mul(2).clamp(1, 8)
    };
    kept.left = kept.pieces;
    found
}

/// Python strings of the lemmas that a table has answered last, four at each place
/// that the address of a text gives. The text never moves while the lexicon lives,
/// and a lemma that returns costs one look instead of a new string.
#[derive(Default)]
struct LemmaStrings {
    places: Vec<Place>,
    kept: usize,
}

/// The strings that share a line of the cache, the latest first. Each has the address
/// of its text and, in the lowest two bytes, the length.
#[derive(Default)]
#[repr(align(64))]
struct Place([Option<(u64, Py<PyString>)>; 4]);

/// How many places there are, at first and in a long text.
const PLACES: std::ops::RangeInclusive<usize> = 1 << 6..=1 << 12;

impl LemmaStrings {
    fn object<'py>(&mut self, py: Python<'py>, lemma: &str) -> Bound<'py, PyString> {
        let (address, length) = (lemma.as_ptr() as u64, lemma.len() as u64);
        if address >> 48 != 0 || length >> 16 != 0 {
            return string(py, lemma);
        }
        let text = address << 16 | length;
        if let Some(Place(strings)) = self.places.get(self.place(text))
            && let Some((_, object)) = strings.iter().flatten().find(|kept| kept.0 == text)
        {
            return object.bind(py).clone();
        }
        let object = string(py, lemma);
        if self.kept >= self.places.len() && self.places.len() < *PLACES.end() {
            let more = self.places.len().saturating_mul(4).max(*PLACES.start());
            let before = std::mem::take(&mut self.places);
            self.places.resize_with(more, Place::default);
            before
                .into_iter()
                .flat_map(|place| place.0)
                .flatten()
                .for_each(|kept| self.keep(kept));
        }
        self.kept = self.kept.saturating_add(1);
        self.keep((text, object.clone().unbind()));
        object
    }

    const fn place(&self, text: u64) -> usize {
        (text.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as usize
            & self.places.len().wrapping_sub(1)
    }

    fn keep(&mut self, kept: (u64, Py<PyString>)) {
        let place = self.place(kept.0);
        if let Some(Place(strings)) = self.places.get_mut(place) {
            strings.rotate_right(1);
            strings[0] = Some(kept);
        }
    }
}

impl std::fmt::Debug for LemmaStrings {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LemmaStrings")
            .finish_non_exhaustive()
    }
}

/// The kept strings, locked on first need so unchanged answers never take them.
/// Whoever finds them locked makes strings of its own: a finalizer that asks the
/// same lexicon must not wait for its caller.
type Strings<'a> = Option<MutexGuard<'a, LemmaStrings>>;

/// Whether answers share one cached string per lemma. Under a GIL the cache
/// is free; free-threaded, its lock and the shared refcounts serialise batches.
fn share_lemma_strings(py: Python<'_>) -> bool {
    static SHARE: PyOnceLock<bool> = PyOnceLock::new();
    *SHARE.get_or_init(py, || {
        // `sys._is_gil_enabled` is missing before 3.13, which has no t-build.
        let asked = || {
            let sys = py.import("sys")?;
            sys.getattr("_is_gil_enabled")?.call0()?.extract()
        };
        Layout::known(py).is_some() || asked().unwrap_or(true)
    })
}

/// Reconstructs a validated token interval, preserving explicit separators.
fn joined_span(parts: &[PyBackedStr], separators: Option<&[PyBackedStr]>) -> PyResult<String> {
    let gaps = parts.len().saturating_sub(1);
    validate_mask("separators", separators, gaps)?;
    let width: usize = parts
        .iter()
        .map(|part| part.len())
        .sum::<usize>()
        .saturating_add(separators.map_or(gaps, |separators| {
            separators.iter().map(|separator| separator.len()).sum()
        }));
    let mut surface = String::with_capacity(width);
    let mut gap_texts = separators.map(<[PyBackedStr]>::iter);
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            match gap_texts.as_mut().and_then(Iterator::next) {
                Some(separator) => surface.push_str(separator),
                None => surface.push(' '),
            }
        }
        surface.push_str(part);
    }
    crate::split_surface(&surface)
        .map_err(|error| pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
    Ok(surface)
}

/// The lemma alone, or together with the stage that produced it.
fn lemma_or_info(
    lemma: Bound<'_, PyString>,
    source: crate::Source,
    info: bool,
) -> PyResult<Bound<'_, PyAny>> {
    if !info {
        return Ok(lemma.into_any());
    }
    let py = lemma.py();
    Ok(Bound::new(py, LemmaInfo::new(lemma, source)?)?.into_any())
}

/// A compiled lexicon, loaded once and queried many times.
#[pyclass(module = "udlex", frozen)]
#[derive(Debug)]
pub struct Lexicon {
    inner: RuntimeLexicon,
    options: Options,
    /// Lowercase entity retry of the span path, which alone may follow the
    /// generation's measured policy.
    span_lower: bool,
    lemma_strings: Mutex<LemmaStrings>,
}

impl Lexicon {
    /// The Python string for an answer that differs from its token: a shared
    /// string for a table entry, a fresh one else.
    #[expect(clippy::ptr_arg, reason = "borrowed or owned decides whether the address is a key")]
    fn lemma_object<'a, 'py>(
        &'a self,
        py: Python<'py>,
        strings: &mut Strings<'a>,
        surface: &str,
        lemma: &Cow<'_, str>,
    ) -> Bound<'py, PyString> {
        // A borrowed answer is a table entry; a slice of the token is not
        // produced today and would be the one unstable address, so it is
        // decoded rather than keyed.
        let Cow::Borrowed(text) = lemma else {
            return string(py, lemma);
        };
        if !share_lemma_strings(py)
            || surface.as_bytes().as_ptr_range().contains(&text.as_ptr())
        {
            return string(py, text);
        }
        if strings.is_none() {
            *strings = self.lemma_strings.try_lock().ok();
        }
        let kept = strings.as_mut();
        kept.map_or_else(|| string(py, text), |strings| strings.object(py, text))
    }

    fn answer_object<'py>(
        &self,
        py: Python<'py>,
        object: &Bound<'py, PyString>,
        surface: &str,
        answer: &Answer<'_>,
        info: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let lemma = if answer.lemma == surface {
            object.clone()
        } else {
            self.lemma_object(py, &mut None, surface, &answer.lemma)
        };
        lemma_or_info(lemma, answer.source, info)
    }

    const fn span_options(&self, protected: bool) -> Options {
        let mut options = self.options;
        options.use_entities_lower = self.span_lower;
        options.protected |= protected;
        options
    }

    fn probe_text_span<'a>(
        &'a self,
        text: &'a str,
        sentence_initial: bool,
        protected: bool,
    ) -> PyResult<Answer<'a>> {
        let (tokens, gaps) = crate::split_surface(text)
            .map_err(|error| pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
        let options = self.span_options(protected);
        let separators = (!gaps.is_empty()).then_some(gaps.as_slice());
        Ok(self
            .inner
            .lemma_span_with_info(text, &tokens, separators, sentence_initial, options))
    }

    /// Extract only the interval so work scales with the mention's length.
    fn token_span<'py>(
        &self,
        py: Python<'py>,
        tokens: &Bound<'py, PyAny>,
        (start, end, separators): TokenSpan<'_>,
        sentence_initial: bool,
        protected: bool,
        info: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        if tokens.is_instance_of::<PyString>() {
            return Err(PyTypeError::new_err(
                "lemma_span_with_info() takes a list of tokens; use lemma_span(text)",
            ));
        }
        let sequence = tokens.cast::<PySequence>()?;
        let count = sequence.len()?;
        // A negative bound becomes one that no list reaches.
        let first = usize::try_from(start).unwrap_or(usize::MAX);
        let last = end.map_or(count, |end| usize::try_from(end).unwrap_or(usize::MAX));
        if first >= last || last > count {
            let end = end.map_or_else(|| count.to_string(), |end| end.to_string());
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "span [{start}, {end}) is empty or out of bounds for {count} tokens"
            )));
        }
        let tokens = (first..last)
            .map(|index| sequence.get_item(index)?.extract::<PyBackedStr>())
            .collect::<PyResult<Vec<_>>>()?;
        let surface = joined_span(&tokens, separators)?;
        let options = self.span_options(protected);
        let answer = if tokens.len() == 1 {
            self.inner
                .lemma_span_with_info(&surface, &[], None, sentence_initial, options)
        } else {
            let parts: Vec<&str> = tokens.iter().map(|token| &**token).collect();
            let gaps: Option<Vec<&str>> =
                separators.map(|gaps| gaps.iter().map(|gap| &**gap).collect());
            self.inner.lemma_span_with_info(
                &surface,
                &parts,
                gaps.as_deref(),
                sentence_initial,
                options,
            )
        };
        lemma_or_info(PyString::new(py, &answer.lemma), answer.source, info)
    }

    /// The rows whose lemma is another text than the token, and its string.
    fn changed<'a, 'py>(
        &'a self,
        py: Python<'py>,
        answers: impl Iterator<Item = (usize, (&'a str, &'a Cow<'a, str>))>,
    ) -> Vec<(usize, Bound<'py, PyString>)> {
        let mut strings = None;
        let mut changed = Vec::with_capacity(answers.size_hint().0 / 2);
        answers.for_each(|(row, (token, lemma))| {
            let same = (lemma.as_ptr(), lemma.len()) == (token.as_ptr(), token.len());
            if !same && lemma != token {
                changed.push((row, self.lemma_object(py, &mut strings, token, lemma)));
            }
        });
        changed
    }

    /// One `LemmaInfo` per token, holding the string that a list of lemmas would.
    fn info_list<'a, 'py>(
        &'a self,
        py: Python<'py>,
        tokens: &Tokens<'py>,
        answers: impl Iterator<Item = (&'a str, &'a Answer<'a>)>,
    ) -> PyResult<Bound<'py, PyList>> {
        let mut strings = None;
        let mut infos = Vec::with_capacity(tokens.len());
        for (object, (token, answer)) in tokens.iter().zip(answers) {
            let lemma = if answer.lemma == token {
                object.cast_into::<PyString>()?
            } else {
                self.lemma_object(py, &mut strings, token, &answer.lemma)
            };
            infos.push(LemmaInfo::new(lemma, answer.source)?);
        }
        drop(strings);
        PyList::new(py, infos)
    }

    /// Looks tokens up, borrowing table hits until Python strings are needed. The
    /// masks are those of the whole batch, where the tokens begin at row `first`.
    fn lemmas_of<'a>(
        &'a self,
        py: Python<'_>,
        tokens: &[&'a str],
        first: usize,
        (sentence_initial, protected, entities): Masks<'_>,
        beside: bool,
        kept: &mut Kept,
    ) -> Vec<Cow<'a, str>> {
        // Without a mask only the first row of the whole batch opens a sentence.
        let sentence_initial = sentence_initial.or_else(|| (first > 0).then_some(&[]));
        let [sentence_initial, protected, entities] = [sentence_initial, protected, entities]
            .map(|mask| mask.map(|mask| mask.get(first..).unwrap_or_default()));
        let row =
            |index| batch_call_options(self.options, index, sentence_initial, protected, entities);
        let usual = protected.is_none() && entities.is_none() && self.is_usual();
        look_up(py, tokens.len(), kept, || {
            if usual {
                // Options that the compiler knows cost the tokens nothing.
                let row = |index| (row(index).0, Options::default());
                return self.inner.lemmatize_with(tokens, beside, row);
            }
            self.inner.lemmatize_with(tokens, beside, row)
        })
    }

    /// Whether a token without a mask is looked up as by default. Where there is no
    /// user dictionary, it does not matter whether to ask one.
    fn is_usual(&self) -> bool {
        let options = self.options.for_call(false, false);
        let use_user = options.use_user || matches!(self.inner, RuntimeLexicon::Base(_));
        Options {
            use_user,
            ..options
        } == Options::default()
    }

    /// The same batch with the stage of every answer; each token is probed once.
    fn answers_of<'a>(
        &'a self,
        py: Python<'_>,
        tokens: &[&'a str],
        (sentence_initial, protected, entities): Masks<'_>,
        beside: bool,
        kept: &mut Kept,
    ) -> PyResult<Vec<Answer<'a>>> {
        validate_masks(tokens.len(), (sentence_initial, protected, entities))?;
        let row =
            |index| batch_call_options(self.options, index, sentence_initial, protected, entities);
        Ok(look_up(py, tokens.len(), kept, || {
            self.inner.answers_with(tokens, beside, row)
        }))
    }

    fn lemmatize_info<'py>(
        &self,
        py: Python<'py>,
        tokens: &Tokens<'py>,
        masks: Masks<'_>,
        beside: bool,
    ) -> PyResult<Bound<'py, PyList>> {
        let texts = Texts::of(py, std::iter::once((tokens, 0..tokens.len())))?;
        let texts = texts.all();
        let answers = self.answers_of(py, texts, masks, beside, &mut Kept::default())?;
        self.info_list(py, tokens, texts.iter().copied().zip(&answers))
    }

    /// One list of answers for each sentence, all looked up together.
    fn sentence_lists<'py>(
        &self,
        py: Python<'py>,
        mut sentences: Vec<Tokens<'py>>,
        info: bool,
        beside: bool,
        kept: &mut Kept,
    ) -> PyResult<Vec<Bound<'py, PyList>>> {
        // Reuse the single-sentence loop with explicit sentence boundaries.
        let rows = |sentence: &Tokens<'_>| 0..sentence.len();
        let texts = Texts::of(
            py,
            sentences.iter().map(|sentence| (sentence, rows(sentence))),
        )?;
        let starts = sentences.iter().flat_map(rows).map(|index| index == 0);
        let starts = starts.collect::<Vec<_>>();
        let texts = texts.all();
        let masks = (Some(starts.as_slice()), None, None);
        if info {
            let answers = self.answers_of(py, texts, masks, beside, kept)?;
            let mut answers = texts.iter().copied().zip(&answers);
            return sentences
                .iter()
                .map(|sentence| self.info_list(py, sentence, answers.by_ref()))
                .collect();
        }
        let lemmas = self.lemmas_of(py, texts, 0, masks, beside, kept);
        let changed = self.changed(py, texts.iter().copied().zip(&lemmas).enumerate());
        let (mut changed, mut first) = (changed.into_iter().peekable(), 0_usize);
        for sentence in &mut sentences {
            let end = first.saturating_add(sentence.len());
            while let Some((row, lemma)) = changed.next_if(|(row, _)| *row < end) {
                sentence.put(row.saturating_sub(first), lemma)?;
            }
            first = end;
        }
        Ok(sentences.into_iter().map(Tokens::give).collect())
    }

    /// Whether the neighbours have a say: by default where they learned to.
    fn beside(&self, context: Option<bool>) -> bool {
        context.unwrap_or_else(|| self.inner.base().has_neighbours())
    }

    /// Context stops at the sentence boundaries supplied by the mask.
    #[cold]
    #[inline(never)]
    fn lemmatize_context<'py>(
        &self,
        py: Python<'py>,
        mut tokens: Tokens<'py>,
        (sentence_initial, protected, entities): Masks<'_>,
        upos: Option<&[PyBackedStr]>,
        beside: bool,
        info: bool,
    ) -> PyResult<Bound<'py, PyList>> {
        let texts = Texts::of(py, std::iter::once((&tokens, 0..tokens.len())))?;
        let texts = texts.all();
        validate_mask("upos", upos, texts.len())?;
        validate_masks(texts.len(), (sentence_initial, protected, entities))?;
        let answers: Vec<Answer<'_>> = look_up(py, texts.len(), &mut Kept::default(), || {
            let opens =
                |index| batch_call_options(self.options, index, sentence_initial, None, None).0;
            texts
                .iter()
                .enumerate()
                .map(|(index, token)| {
                    let (initial, options) = batch_call_options(
                        self.options,
                        index,
                        sentence_initial,
                        protected,
                        entities,
                    );
                    let words = || crate::format::words_around(texts, index, opens);
                    let words = beside.then(words).unwrap_or_default();
                    let tag = upos.and_then(|tags| tags.get(index)).map(|tag| &**tag);
                    self.inner
                        .lemma_among(token, initial, options, tag, words)
                })
                .collect()
        });
        if info {
            return self.info_list(py, &tokens, texts.iter().copied().zip(&answers));
        }
        let lemmas = answers.iter().map(|answer| &answer.lemma);
        for (row, lemma) in self.changed(py, texts.iter().copied().zip(lemmas).enumerate()) {
            tokens.put(row, lemma)?;
        }
        Ok(tokens.give())
    }
}

#[pymethods]
impl Lexicon {
    /// Opens a compiled lexicon directory.
    ///
    /// Args:
    ///     `path`: Directory holding the compiled tables.
    ///     `use_external`: Consult the merged offline dictionary/analyser table.
    ///     `use_rules`: Guess from suffixes for unknown words. For marked
    ///         entities prefer the isolated `entity=True` call profile.
    #[new]
    #[pyo3(signature = (
        path, *,
        use_external = true,
        use_rules = true,
        use_exact = true,
        use_lower = true,
        use_exact_lower = true,
        use_external_lower = None,
        use_entities = false,
        use_entities_lower = None,
        user_bundle = None,
        use_user = true,
        protected = false,
        span_case = None,
        span_multiword = None,
        phrase_patterns = None,
        token_case = None
    ))]
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    fn new(
        py: Python<'_>,
        path: PathBuf,
        use_external: bool,
        use_rules: bool,
        use_exact: bool,
        use_lower: bool,
        use_exact_lower: bool,
        use_external_lower: Option<bool>,
        use_entities: bool,
        use_entities_lower: Option<bool>,
        user_bundle: Option<PathBuf>,
        use_user: bool,
        protected: bool,
        span_case: Option<&str>,
        span_multiword: Option<&str>,
        phrase_patterns: Option<Vec<(String, String)>>,
        token_case: Option<&str>,
    ) -> PyResult<Self> {
        let config = RuntimeConfig::new(
            use_external,
            use_rules,
            use_exact,
            use_lower,
            use_exact_lower,
            use_external_lower,
            use_entities,
            use_entities_lower,
            use_user,
            protected,
            span_case,
            span_multiword,
            phrase_patterns,
            token_case,
        );
        // Authenticate and validate the vocabulary with the interpreter released.
        let base = py
            .detach(|| lexicon::Lexicon::open(path))
            .map_err(|error| to_py(&error))?;
        config.configure(py, base, user_bundle)
    }

    /// Returns the lemma of one token, or its `LemmaInfo` with `info=True`.
    ///
    /// An unchanged token retains its Python object; other answers are copied.
    /// A scalar lookup keeps the interpreter; long batches release it.
    #[pyo3(signature = (
        token, *, sentence_initial = false, protected = false, entity = false, info = false
    ))]
    #[allow(clippy::fn_params_excessive_bools)]
    fn lemma<'py>(
        &self,
        py: Python<'py>,
        token: &Bound<'py, PyString>,
        sentence_initial: bool,
        protected: bool,
        entity: bool,
        info: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let mut buffer = Vec::new();
        let text = text_of(token, &mut buffer)?;
        let options = self.options.for_call(protected, entity);
        if info {
            let answer = self.inner.lemma_with_info(text, sentence_initial, options);
            return self.answer_object(py, token, text, &answer, info);
        }
        let lemma = self.inner.lemma_with(text, sentence_initial, options);
        if lemma == text {
            return Ok(token.clone().into_any());
        }
        Ok(self.lemma_object(py, &mut None, text, &lemma).into_any())
    }

    /// Deprecated spelling of `lemma(..., info=True)`.
    #[pyo3(signature = (token, *, sentence_initial = false, protected = false, entity = false))]
    fn lemma_with_info<'py>(
        &self,
        py: Python<'py>,
        token: &Bound<'py, PyString>,
        sentence_initial: bool,
        protected: bool,
        entity: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        static WARNED: AtomicBool = AtomicBool::new(false);
        deprecated(
            py,
            &WARNED,
            c"lemma_with_info() is deprecated; use lemma(..., info=True)",
        )?;
        self.lemma(py, token, sentence_initial, protected, entity, true)
    }

    /// Returns the canonical text of one entity mention.
    ///
    /// `mention` is a string or a token list narrowed by `[start, end)`.
    /// Strings retain their whitespace; token lists use `separators` when
    /// supplied, otherwise one space between tokens.
    ///
    /// A user override of the whole mention comes first, then the entity table,
    /// then token lookup for a single word or the measured multiword convention.
    /// `info=True` returns `LemmaInfo`.
    #[pyo3(signature = (
        mention, start = 0, end = None, *,
        separators = None, sentence_initial = false, protected = false, info = false
    ))]
    #[allow(clippy::needless_pass_by_value, clippy::too_many_arguments)]
    fn lemma_span<'py>(
        &self,
        py: Python<'py>,
        mention: &Bound<'py, PyAny>,
        start: isize,
        end: Option<isize>,
        separators: Option<Vec<PyBackedStr>>,
        sentence_initial: bool,
        protected: bool,
        info: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        if let Ok(text) = mention.cast::<PyString>() {
            if start != 0 || end.is_some() || separators.is_some() {
                return Err(PyTypeError::new_err(
                    "start, end and separators apply to a token list; a str mention \
                     is split on its own whitespace",
                ));
            }
            let surface = text.to_str()?;
            let answer = self.probe_text_span(surface, sentence_initial, protected)?;
            return self.answer_object(py, text, surface, &answer, info);
        }
        let span = (start, end, separators.as_deref());
        self.token_span(py, mention, span, sentence_initial, protected, info)
    }

    /// Deprecated spelling of `lemma_span(tokens, ..., info=True)`.
    #[pyo3(signature = (
        tokens, start = 0, end = None, *,
        separators = None, sentence_initial = false, protected = false
    ))]
    #[allow(clippy::needless_pass_by_value, clippy::too_many_arguments)]
    fn lemma_span_with_info<'py>(
        &self,
        py: Python<'py>,
        tokens: &Bound<'py, PyAny>,
        start: isize,
        end: Option<isize>,
        separators: Option<Vec<PyBackedStr>>,
        sentence_initial: bool,
        protected: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        static WARNED: AtomicBool = AtomicBool::new(false);
        deprecated(
            py,
            &WARNED,
            c"lemma_span_with_info() is deprecated; use lemma_span(..., info=True)",
        )?;
        let span = (start, end, separators.as_deref());
        self.token_span(py, tokens, span, sentence_initial, protected, true)
    }

    /// Deprecated spelling of `lemma_span(text)`.
    #[pyo3(signature = (text, *, sentence_initial = false, protected = false))]
    fn lemma_span_text<'py>(
        &self,
        py: Python<'py>,
        text: &Bound<'py, PyString>,
        sentence_initial: bool,
        protected: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        static WARNED: AtomicBool = AtomicBool::new(false);
        deprecated(
            py,
            &WARNED,
            c"lemma_span_text() is deprecated; use lemma_span(text)",
        )?;
        let surface = text.to_str()?;
        let answer = self.probe_text_span(surface, sentence_initial, protected)?;
        self.answer_object(py, text, surface, &answer, false)
    }

    /// Deprecated spelling of `lemma_span(text, info=True)`.
    #[pyo3(signature = (text, *, sentence_initial = false, protected = false))]
    fn lemma_span_text_with_info<'py>(
        &self,
        py: Python<'py>,
        text: &Bound<'py, PyString>,
        sentence_initial: bool,
        protected: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        static WARNED: AtomicBool = AtomicBool::new(false);
        deprecated(
            py,
            &WARNED,
            c"lemma_span_text_with_info() is deprecated; use lemma_span(text, info=True)",
        )?;
        let surface = text.to_str()?;
        let answer = self.probe_text_span(surface, sentence_initial, protected)?;
        self.answer_object(py, text, surface, &answer, true)
    }

    /// Whether a lookup table answers this form, suffix rules aside.
    #[pyo3(signature = (token, *, sentence_initial = false, protected = false, entity = false))]
    fn knows(
        &self,
        token: &str,
        sentence_initial: bool,
        protected: bool,
        entity: bool,
    ) -> bool {
        let options = self.options.for_call(protected, entity);
        self.inner.knows_with(token, sentence_initial, options)
    }

    /// Lemmatises a sentence, treating the first token as sentence-initial.
    ///
    /// Other threads run beside the lookup of a long batch. Unchanged lemmas
    /// reuse their Python strings. `info=True` returns one `LemmaInfo` per
    /// token.
    ///
    /// The neighbouring words choose between the lemmas of an ambiguous one where
    /// the lexicon has learned to; `context=False` gives each token the lemma it
    /// has by itself. `upos` supplies one tag per token.
    #[pyo3(signature = (
        tokens, *, sentence_initial = None, protected = None, entities = None, info = false,
        upos = None, context = None
    ))]
    #[allow(clippy::needless_pass_by_value, clippy::too_many_arguments)]
    fn lemmatize<'py>(
        &self,
        py: Python<'py>,
        tokens: &Bound<'py, PyAny>,
        sentence_initial: Option<Vec<bool>>,
        protected: Option<Vec<bool>>,
        entities: Option<Vec<bool>>,
        info: bool,
        upos: Option<Vec<PyBackedStr>>,
        context: Option<bool>,
    ) -> PyResult<Bound<'py, PyList>> {
        let mut tokens = tokens_of(tokens, "lemmatize")?;
        let beside = self.beside(context);
        let masks = (
            sentence_initial.as_deref(),
            protected.as_deref(),
            entities.as_deref(),
        );
        if upos.is_some() || context == Some(true) {
            return self.lemmatize_context(py, tokens, masks, upos.as_deref(), beside, info);
        }
        if info {
            self.lemmatize_info(py, &tokens, masks, beside)
        } else {
            validate_masks(tokens.len(), masks)?;
            let (mut kept, mut held) = (Kept::default(), Vec::new());
            for first in (0..tokens.len()).step_by(PIECE) {
                // Two neighbours of the first and of the last token come along.
                let start = first.saturating_sub(2);
                let end = tokens.len().min(first.saturating_add(PIECE));
                let rows = start..tokens.len().min(end.saturating_add(2));
                let texts = Texts::of(py, std::iter::once((&tokens, rows)))?;
                let words = texts.all();
                let found = self.lemmas_of(py, words, start, masks, beside, &mut kept);
                let answers = (start..end).zip(words.iter().copied().zip(&found));
                let mut changed = self.changed(py, answers.skip(first.saturating_sub(start)));
                // The next piece, if there is one, will ask for the last two tokens again.
                let last = end.saturating_sub(if end < tokens.len() { 2 } else { 0 });
                let last = changed.split_off(changed.partition_point(|(row, _)| *row < last));
                let before = std::mem::replace(&mut held, last);
                for (row, lemma) in before.into_iter().chain(changed) {
                    tokens.put(row, lemma)?;
                }
            }
            Ok(tokens.give())
        }
    }

    /// Lemmatises many sentences in one call, each opening its own sentence.
    ///
    /// Releases the interpreter during lookups of 128 tokens or more, some
    /// 16,000 at a time. Per-token masks are available through [`Self::lemmatize`].
    #[pyo3(signature = (sentences, *, info = false, context = None))]
    fn lemmatize_many<'py>(
        &self,
        py: Python<'py>,
        sentences: &Bound<'py, PyAny>,
        info: bool,
        context: Option<bool>,
    ) -> PyResult<Bound<'py, PyList>> {
        if sentences.is_instance_of::<PyString>() {
            return Err(PyTypeError::new_err(
                "lemmatize_many() takes a list of token lists, not a str",
            ));
        }
        let (mut lists, mut piece, mut tokens) = (Vec::new(), Vec::new(), 0_usize);
        let (mut kept, beside) = (Kept::default(), self.beside(context));
        for sentence in sentences.try_iter()? {
            let sentence = tokens_of(&sentence?, "lemmatize_many")?;
            tokens = tokens.saturating_add(sentence.len());
            piece.push(sentence);
            if tokens >= PIECE {
                lists.extend(self.sentence_lists(
                    py,
                    std::mem::take(&mut piece),
                    info,
                    beside,
                    &mut kept,
                )?);
                tokens = 0;
            }
        }
        lists.extend(self.sentence_lists(py, piece, info, beside, &mut kept)?);
        PyList::new(py, lists)
    }

    /// Deprecated spelling of `lemmatize(..., info=True)`.
    #[pyo3(signature = (tokens, *, sentence_initial = None, protected = None, entities = None))]
    #[allow(clippy::needless_pass_by_value)]
    fn lemmatize_with_info<'py>(
        &self,
        py: Python<'py>,
        tokens: &Bound<'py, PyAny>,
        sentence_initial: Option<Vec<bool>>,
        protected: Option<Vec<bool>>,
        entities: Option<Vec<bool>>,
    ) -> PyResult<Bound<'py, PyList>> {
        static WARNED: AtomicBool = AtomicBool::new(false);
        deprecated(
            py,
            &WARNED,
            c"lemmatize_with_info() is deprecated; use lemmatize(..., info=True)",
        )?;
        let tokens = tokens_of(tokens, "lemmatize_with_info")?;
        let masks = (
            sentence_initial.as_deref(),
            protected.as_deref(),
            entities.as_deref(),
        );
        self.lemmatize_info(py, &tokens, masks, self.beside(None))
    }

    /// Which parts of the learned lexicon this bundle ships.
    ///
    /// ``full`` has lookup tables and suffix rules, ``lookup`` has tables only,
    /// and ``identity`` has no common-word stages: ordinary tokens come back
    /// unchanged because that won on gold data. It may retain an isolated
    /// entity table for calls made with ``entity=True``.
    #[getter]
    fn variant(&self) -> &str {
        &self.inner.meta().variant
    }

    /// Which independent split chose that variant: ``"dev"``,
    /// form-disjoint ``"train-cv"``, or ``None``.
    #[getter]
    fn selected_on(&self) -> Option<&str> {
        self.inner.meta().selected_on.as_deref()
    }

    /// The lexicon identifier, normally a Universal Dependencies treebank code.
    #[getter]
    fn name(&self) -> &str {
        &self.inner.meta().name
    }

    /// Human-readable language name.
    #[getter]
    fn language(&self) -> &str {
        &self.inner.meta().language
    }

    /// ISO 639-3 code of the language.
    #[getter]
    fn iso639_3(&self) -> &str {
        &self.inner.meta().iso639_3
    }

    /// What the lexicon was learned from.
    #[getter]
    fn source(&self) -> &str {
        &self.inner.meta().source
    }

    /// How many annotated tokens went into it.
    #[getter]
    const fn training_tokens(&self) -> u64 {
        self.inner.meta().training_tokens
    }

    /// Immutable base generation resolved at open, if this is a generation root.
    #[getter]
    fn generation(&self) -> Option<&str> {
        self.inner.meta().generation.as_deref()
    }

    /// On-disk layout version declared by the base generation.
    #[getter]
    const fn format_version(&self) -> u32 {
        self.inner.meta().format_version
    }

    /// Composite accuracy, unknown for a non-empty user layer.
    #[getter]
    const fn accuracy(&self) -> Option<f64> {
        self.inner.composite_accuracy()
    }

    /// Composite baseline, unknown for a non-empty user layer.
    #[getter]
    const fn baseline(&self) -> Option<f64> {
        self.inner.composite_baseline()
    }

    /// Composite usefulness, unknown for a non-empty user layer.
    #[getter]
    fn is_useful(&self) -> Option<bool> {
        self.inner.composite_is_useful()
    }

    /// Held-out accuracy of the unchanged base generation.
    #[getter]
    const fn base_accuracy(&self) -> Option<f64> {
        self.inner.meta().accuracy
    }

    /// Copying baseline measured for the unchanged base generation.
    #[getter]
    const fn base_baseline(&self) -> Option<f64> {
        self.inner.meta().baseline
    }

    /// Usefulness verdict of the unchanged base generation.
    #[getter]
    fn base_is_useful(&self) -> Option<bool> {
        self.inner.base().is_useful()
    }

    /// Whether the loaded ISO has at least one active manual override.
    #[getter]
    const fn has_user_dictionary(&self) -> bool {
        self.inner.has_user_dictionary()
    }

    /// Active manual override count (zero for a base-only object).
    #[getter]
    const fn user_entries(&self) -> u64 {
        self.inner.user_entries()
    }

    /// Resolved immutable user generation, if a language layer was present.
    #[getter]
    fn user_generation(&self) -> Option<&str> {
        self.inner.user_generation()
    }

    /// A lexicon never changes: like a compiled `re` pattern it is its own copy.
    const fn __copy__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    const fn __deepcopy__(slf: Py<Self>, _memo: &Bound<'_, PyAny>) -> Py<Self> {
        slf
    }

    fn __repr__(&self) -> String {
        let meta = self.inner.meta();
        format!(
            "Lexicon(name='{}', language='{}', training_tokens={})",
            meta.name, meta.language, meta.training_tokens
        )
    }
}
/// Opens the lexicon a bundle holds for one language.
///
/// Args:
///     `bundle`: A bundle directory.
///     `language`: An ISO 639-3 code such as ``"rus"``, or the name of a lexicon you built.
///     `use_external`: Consult the merged offline dictionary/analyser table.
///     `use_rules`: Guess from suffixes for unknown words. For marked entities
///         prefer the isolated per-call entity profile.
#[pyfunction]
#[pyo3(signature = (
    bundle, language, *,
    use_external = true,
    use_rules = true,
    use_exact = true,
    use_lower = true,
    use_exact_lower = true,
    use_external_lower = None,
    use_entities = false,
    use_entities_lower = None,
    user_bundle = None,
    use_user = true,
    protected = false,
    span_case = None,
    span_multiword = None,
    phrase_patterns = None,
    token_case = None
))]
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
pub(super) fn load(
    py: Python<'_>,
    bundle: PathBuf,
    language: &str,
    use_external: bool,
    use_rules: bool,
    use_exact: bool,
    use_lower: bool,
    use_exact_lower: bool,
    use_external_lower: Option<bool>,
    use_entities: bool,
    use_entities_lower: Option<bool>,
    user_bundle: Option<PathBuf>,
    use_user: bool,
    protected: bool,
    span_case: Option<&str>,
    span_multiword: Option<&str>,
    phrase_patterns: Option<Vec<(String, String)>>,
    token_case: Option<&str>,
) -> PyResult<Lexicon> {
    let config = RuntimeConfig::new(
        use_external,
        use_rules,
        use_exact,
        use_lower,
        use_exact_lower,
        use_external_lower,
        use_entities,
        use_entities_lower,
        use_user,
        protected,
        span_case,
        span_multiword,
        phrase_patterns,
        token_case,
    );
    let base = py
        .detach(|| crate::lexicon::load(bundle, language))
        .map_err(|error| to_py(&error))?;
    config.configure(py, base, user_bundle)
}
