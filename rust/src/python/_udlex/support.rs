use std::mem::MaybeUninit;
use std::ops::Range;

use pyo3::exceptions::PyOSError;
use pyo3::ffi::{
    PyInterpreterState_Get, PyInterpreterState_GetID, PyObject, PyObject_GC_Track,
    PyObject_GC_UnTrack, PyUnicode_FromWideChar,
};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyList, PyString, PyType};

use crate::builder;
use crate::format::{SpanCase, SpanMultiword, TokenCase};
use crate::lexicon;

pub(super) fn parse_token_case(value: &str) -> PyResult<TokenCase> {
    TokenCase::parse(value).ok_or_else(|| {
        pyo3::exceptions::PyValueError::new_err(format!(
            "token_case must be \"keep\" or \"surface\", got {value:?}"
        ))
    })
}

pub(super) fn parse_span_case(value: &str) -> PyResult<SpanCase> {
    SpanCase::parse(value).ok_or_else(|| {
        pyo3::exceptions::PyValueError::new_err(format!(
            "span_case must be \"transfer\" or \"verbatim\", got {value:?}"
        ))
    })
}

pub(super) fn parse_span_multiword(value: &str) -> PyResult<SpanMultiword> {
    SpanMultiword::parse(value).ok_or_else(|| {
        pyo3::exceptions::PyValueError::new_err(format!(
            "span_multiword must be \"identity\", \"compose\" or \"head\", got {value:?}"
        ))
    })
}

/// The number of the interpreter that runs this call.
pub(super) fn interpreter_id(_py: Python<'_>) -> i64 {
    // SAFETY: the token proves that this thread is attached to an interpreter.
    unsafe { PyInterpreterState_GetID(PyInterpreterState_Get()) }
}

/// Turns a crate error into a Python `OSError`.
pub(super) fn to_py(error: &lexicon::Error) -> PyErr {
    PyOSError::new_err(error.to_string())
}

/// Turns a build error into a Python exception: bad input is `ValueError`,
/// everything else is I/O.
pub(super) fn build_error(error: &builder::Error) -> PyErr {
    match error {
        builder::Error::Io { .. } | builder::Error::Publish(_) => {
            PyOSError::new_err(error.to_string())
        }
        builder::Error::Json { .. }
        | builder::Error::Alignment { .. }
        | builder::Error::Encoding { .. }
        | builder::Error::ImportedRow { .. }
        | builder::Error::LineTooLong { .. }
        | builder::Error::Paradigm { .. }
        | builder::Error::InputIntegrity { .. } => {
            pyo3::exceptions::PyValueError::new_err(error.to_string())
        }
    }
}

/// Tokens in a list of our own, where the lemmas will take their places.
///
/// No Python code can find it: the garbage collector, which shows whatever it watches,
/// learns of it only when it is given away. So nobody takes a token out while the
/// interpreter runs other threads.
#[derive(Debug)]
pub(super) struct Tokens<'py>(Bound<'py, PyList>);

impl<'py> Tokens<'py> {
    /// Copies a list or a tuple.
    pub(super) fn of(tokens: &Bound<'py, PyAny>) -> PyResult<Self> {
        let list = PyList::empty(tokens.py());
        // SAFETY: the collector watches every list, and may be told not to.
        unsafe { PyObject_GC_UnTrack(list.as_ptr().cast()) };
        list.set_slice(0, 0, tokens)?;
        Ok(Self(list))
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = Bound<'py, PyAny>> {
        self.0.iter()
    }

    fn get(&self, row: usize) -> PyResult<Borrowed<'_, 'py, PyAny>> {
        let token = self.0.get_item(row)?;
        // SAFETY: the list holds the token, and only `put`, which nobody can call
        // meanwhile, takes one out.
        Ok(unsafe { Borrowed::from_ptr(self.0.py(), token.as_ptr()) })
    }

    #[expect(
        clippy::needless_pass_by_ref_mut,
        reason = "the text of the token must not be in use"
    )]
    pub(super) fn put(&mut self, row: usize, lemma: Bound<'py, PyString>) -> PyResult<()> {
        self.0.set_item(row, lemma)
    }

    pub(super) fn give(self) -> Bound<'py, PyList> {
        // SAFETY: the list is whole, and the collector does not watch it since `of`.
        unsafe { PyObject_GC_Track(self.0.as_ptr().cast()) };
        self.0
    }
}

/// Where a list keeps its items and a `str` its letters, in bytes from the start of
/// the object.
#[derive(Debug, Clone, Copy)]
pub(super) struct Layout {
    items: usize,
    length: usize,
    state: usize,
    ascii: usize,
    wide: usize,
}

/// The letters of a `str`, as they lie in it.
#[derive(Debug, Clone, Copy)]
enum Letters<'t> {
    Ascii(&'t str),
    One(&'t [u8]),
    Two(&'t [u16]),
    Four(&'t [u32]),
    /// Where only Python finds them, if it is a text at all.
    Elsewhere,
}

impl Layout {
    /// The layout in this interpreter. The stable ABI promises none, so it is known
    /// for the versions named here, once a string of every kind has been read by it.
    /// `None` leaves all other versions, and those without a GIL, to Python.
    pub(super) fn known(py: Python<'_>) -> Option<Self> {
        static KNOWN: PyOnceLock<Option<Layout>> = PyOnceLock::new();
        *KNOWN.get_or_init(py, || {
            // A build with this tests what all other versions get.
            if option_env!("UDLEX_STABLE_ABI_ONLY").is_some() {
                return None;
            }
            Self::find(py).ok().flatten()
        })
    }

    fn find(py: Python<'_>) -> PyResult<Option<Self>> {
        let size = |class: Bound<'_, PyType>| class.getattr("__basicsize__")?.extract::<usize>();
        let object = size(py.get_type::<PyAny>())?;
        let text = size(py.get_type::<PyString>())?;
        let name = py
            .import("sys")?
            .getattr("implementation")?
            .getattr("name")?;
        let version = py.version_info();
        let little = cfg!(all(target_pointer_width = "64", target_endian = "little"));
        // Without a GIL the header of an object has 32 bytes.
        let (ascii, wide) = match (version.major, version.minor, object, text) {
            _ if !little || !name.eq("cpython")? => return Ok(None),
            (3, 11, 16, 80) => (48, 72),
            (3, 12..=15, 16, 64) => (40, 56),
            _ => return Ok(None),
        };
        let layout = Self {
            items: 24,
            length: 16,
            state: 32,
            ascii,
            wide,
        };
        let samples = [
            "udlex",
            "\u{e9}t\u{e9}",
            "\u{436}\u{443}\u{43a}",
            "a\u{10348}",
        ];
        let tokens = Tokens::of(PyList::new(py, samples)?.as_any())?;
        let items = layout.items(&tokens).iter().copied();
        if !items.eq(tokens.iter().map(|token| token.as_ptr())) {
            return Ok(None);
        }
        let mut room = [MaybeUninit::uninit(); 64];
        let known = tokens.iter().zip(samples).all(|(token, text)| {
            let letters = layout.letters(token.as_borrowed());
            if let Letters::Ascii(letters) = letters {
                return letters == text;
            }
            let written = letters.encode(&mut room).and_then(|size| room.get(..size));
            // SAFETY: so many bytes are written.
            written.is_some_and(|room| {
                room.iter()
                    .map(|byte| unsafe { byte.assume_init() })
                    .eq(text.bytes())
            })
        });
        Ok(known.then_some(layout))
    }

    fn items<'t>(&self, tokens: &'t Tokens<'_>) -> &'t [*mut PyObject] {
        let list = tokens.0.as_ptr().cast::<*const *mut PyObject>();
        // SAFETY: `find` has read a list by this offset, and only `Tokens::put`, which
        // nobody can call meanwhile, changes the items of this one.
        unsafe {
            let items = list.byte_add(self.items).read();
            if items.is_null() {
                &[]
            } else {
                std::slice::from_raw_parts(items, tokens.len())
            }
        }
    }

    /// The letters of a `str`; those of a subclass are left to Python.
    #[inline]
    fn letters<'t>(&self, text: Borrowed<'t, '_, PyAny>) -> Letters<'t> {
        // Bits of the state: the letters lie in the object, they are ASCII. The three
        // before them have the bytes to a letter.
        const INSIDE: u32 = 1 << 5;
        const ASCII: u32 = 1 << 6;
        if !text.is_exact_instance_of::<PyString>() {
            return Letters::Elsewhere;
        }
        let text = text.as_ptr();
        // SAFETY: `find` has read strings by these offsets. Their letters never change
        // and live as long as the object.
        unsafe {
            let length = text.cast::<usize>().byte_add(self.length).read();
            let state = text.cast::<u32>().byte_add(self.state).read();
            if state & (INSIDE | ASCII) == INSIDE | ASCII {
                let letters = text.cast::<u8>().add(self.ascii);
                let letters = std::slice::from_raw_parts(letters, length);
                return Letters::Ascii(std::str::from_utf8_unchecked(letters));
            }
            let letters = text.byte_add(self.wide);
            match state & (INSIDE | 0b111 << 2) {
                0b10_0100 => Letters::One(std::slice::from_raw_parts(letters.cast(), length)),
                0b10_1000 => Letters::Two(std::slice::from_raw_parts(letters.cast(), length)),
                0b11_0000 => Letters::Four(std::slice::from_raw_parts(letters.cast(), length)),
                _ => Letters::Elsewhere,
            }
        }
    }
}

impl Letters<'_> {
    /// How many bytes [`Self::encode`] asks for.
    const fn room(self) -> usize {
        let letters = match self {
            Self::One(letters) => letters.len(),
            Self::Two(letters) => letters.len(),
            Self::Four(letters) => letters.len(),
            Self::Ascii(_) | Self::Elsewhere => return 0,
        };
        letters.saturating_mul(4).saturating_add(8)
    }

    /// Writes them in UTF-8 and counts the bytes. `None` leaves the text to Python, which
    /// also tells what is wrong with half of a surrogate pair.
    fn encode(self, room: &mut [MaybeUninit<u8>]) -> Option<usize> {
        match self {
            Self::One(letters) => encode(letters, room),
            Self::Two(letters) => encode_pairs(letters, room).or_else(|| encode(letters, room)),
            Self::Four(letters) => encode(letters, room),
            Self::Ascii(_) | Self::Elsewhere => None,
        }
    }
}

/// The texts of some tokens: ASCII where it lies in the `str`, others in UTF-8 in
/// buffers, which leaves no `str` with a copy of itself.
#[derive(Debug)]
pub(super) struct Texts<'t> {
    rows: Vec<&'t str>,
    /// Rows point into them.
    _buffers: Vec<Vec<u8>>,
}

impl<'t> Texts<'t> {
    /// The texts of some rows of each list.
    pub(super) fn of<'py: 't>(
        py: Python<'py>,
        lists: impl Iterator<Item = (&'t Tokens<'py>, Range<usize>)> + Clone,
    ) -> PyResult<Self> {
        /// More than nearly any token takes, and the tokens that share a buffer.
        const ROOM: usize = 64;
        const TOGETHER: usize = 1 << 14;
        let layout = Layout::known(py);
        let count = lists.clone().map(|(_, range)| range.len()).sum::<usize>();
        let (mut rows, mut buffer) = (Vec::with_capacity(count), Vec::new());
        let mut buffers = Vec::new();
        for (tokens, range) in lists {
            let Some(layout) = layout else {
                for row in range {
                    rows.push(tokens.get(row)?.extract::<&'t str>()?);
                }
                continue;
            };
            for &token in layout.items(tokens).get(range).unwrap_or_default() {
                // SAFETY: the list holds the token for as long as `tokens` is borrowed.
                let token: Borrowed<'t, 'py, PyAny> = unsafe { Borrowed::from_ptr(py, token) };
                let letters = layout.letters(token);
                if let Letters::Ascii(text) = letters {
                    rows.push(text);
                    continue;
                }
                if buffer.spare_capacity_mut().len() < letters.room() {
                    let left = count.saturating_sub(rows.len()).min(TOGETHER);
                    let room = left.saturating_mul(ROOM).max(letters.room());
                    buffers.push(std::mem::take(&mut buffer));
                    // What finds no memory for it finds no room, and is left to Python.
                    buffer.try_reserve_exact(room).ok();
                }
                rows.push(match letters.encode(buffer.spare_capacity_mut()) {
                    // SAFETY: a whole text is written there. It stays, as no buffer
                    // grows once it is written to, and goes only with the rows.
                    Some(size) => unsafe {
                        let text = buffer.as_ptr().add(buffer.len());
                        buffer.set_len(buffer.len().saturating_add(size));
                        std::str::from_utf8_unchecked(std::slice::from_raw_parts(text, size))
                    },
                    None => token.extract::<&'t str>()?,
                });
            }
        }
        buffers.push(buffer);
        Ok(Self {
            rows,
            _buffers: buffers,
        })
    }

    pub(super) fn all(&self) -> &[&str] {
        &self.rows
    }
}

/// The text of one token as [`Texts`] has it, in `buffer` if it is no ASCII.
pub(super) fn text_of<'t>(
    token: &'t Bound<'_, PyString>,
    buffer: &'t mut Vec<u8>,
) -> PyResult<&'t str> {
    let letters = Layout::known(token.py()).map_or(Letters::Elsewhere, |layout| {
        layout.letters(token.as_any().as_borrowed())
    });
    if let Letters::Ascii(text) = letters {
        return Ok(text);
    }
    // What finds no memory for it finds no room, and is left to Python.
    buffer.try_reserve(letters.room()).ok();
    let Some(size) = letters.encode(buffer.spare_capacity_mut()) else {
        return token.to_str();
    };
    // SAFETY: a whole text is written there.
    Ok(unsafe {
        buffer.set_len(size);
        std::str::from_utf8_unchecked(buffer)
    })
}

/// Writes letters in UTF-8 and counts the bytes, unless one of them is half of a
/// surrogate pair.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "a letter has 21 bits and at most four bytes"
)]
fn encode<T: Copy + Into<u32>>(letters: &[T], room: &mut [MaybeUninit<u8>]) -> Option<usize> {
    if room.len() / 4 < letters.len() {
        return None;
    }
    let (mut end, mut whole) = (0, true);
    for &letter in letters {
        let letter = letter.into();
        let later = |shift: u32| 0x80 | letter >> shift & 0x3F;
        let (bytes, size) = if letter < 0x800 {
            // Which of the two it is cannot be foreseen in Latin script: no branch.
            let (two, wide) = (
                0xC0 | letter >> 6 | later(0) << 8,
                u32::from(letter >= 0x80),
            );
            (
                letter ^ (letter ^ two) & wide.wrapping_neg(),
                1 + wide as usize,
            )
        } else if letter < 0x1_0000 {
            whole &= letter & 0xF800 != 0xD800;
            (0xE0 | letter >> 12 | later(6) << 8 | later(0) << 16, 3)
        } else {
            let two = 0xF0 | letter >> 18 | later(12) << 8;
            (two | later(6) << 16 | later(0) << 24, 4)
        };
        // SAFETY: there is room for four bytes to a letter.
        unsafe {
            let place = room.as_mut_ptr().add(end);
            place.cast::<[u8; 4]>().write(bytes.to_le_bytes());
        }
        end += size;
    }
    whole.then_some(end)
}

/// A one for each of four letters of two bytes.
const EACH: u64 = 0x0001_0001_0001_0001;

/// [`encode`] for letters that all take two bytes, four of them at a time.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "every place is one of the letters'"
)]
fn encode_pairs(letters: &[u16], room: &mut [MaybeUninit<u8>]) -> Option<usize> {
    let count = letters.len();
    let first = letters.first()?;
    if !(0x80..0x800).contains(first) || room.len() < 8 || room.len() / 2 < count {
        return None;
    }
    let mut others = 0;
    let mut write = |place: usize, four: u64| {
        // Zero in the highest five bits of a letter from 80 to 7FF.
        others |= four | (four.wrapping_add(EACH * 0x7F80) ^ (EACH * 0x8000));
        let (first, second) = ((four >> 6) & (EACH * 0x1F), (four & (EACH * 0x3F)) << 8);
        let bytes = (EACH * 0x80C0) | first | second;
        // SAFETY: there is room for two bytes to a letter, and for these eight.
        unsafe {
            let place = room.as_mut_ptr().add(2 * place);
            place.cast::<[u8; 8]>().write(bytes.to_le_bytes());
        }
    };
    if let Some(last) = count.checked_sub(4) {
        // SAFETY: four letters begin at every place up to the last.
        let four = |place| unsafe { letters.as_ptr().add(place).cast::<u64>().read_unaligned() };
        for place in (0..last).step_by(4) {
            write(place, four(place));
        }
        write(last, four(last));
    } else {
        let few = |few, &letter| few << 16 | u64::from(letter);
        write(0, letters.iter().rev().fold(EACH * 0x80, few));
    }
    (others & (EACH * 0xF800) == 0).then_some(2 * count)
}

/// Four letters of two bytes each.
#[allow(clippy::arithmetic_side_effects, reason = "every shift is below 64")]
fn four_pairs(bytes: [u8; 8]) -> Option<[u32; 4]> {
    let bytes = u64::from_le_bytes(bytes);
    let letters = (bytes & (EACH * 0x1F)) << 6 | bytes >> 8 & (EACH * 0x3F);
    (bytes & (EACH * 0xC0E0) == EACH * 0x80C0)
        .then(|| [0, 16, 32, 48].map(|shift| (letters >> shift & 0xFFFF) as u32))
}

/// A new `str`. The decoder of Python would make one for ASCII and then two wider
/// ones for a text that is not.
pub(super) fn string<'py>(py: Python<'py>, text: &str) -> Bound<'py, PyString> {
    const LONGEST: usize = 64;
    // Its `wchar_t` holds a whole letter everywhere but on Windows.
    if text.is_ascii() || text.len() > LONGEST || cfg!(windows) {
        return PyString::new(py, text);
    }
    let (mut letters, mut rest) = ([0; LONGEST], text);
    // Python reads four letters at once, and waits for them if they were written one by
    // one.
    for places in letters.as_chunks_mut::<4>().0 {
        if rest.is_empty() {
            break;
        }
        let bytes = rest.as_bytes().split_first_chunk();
        if let Some((bytes, after)) = bytes
            && let Some(four) = four_pairs(*bytes)
        {
            *places = four;
            // SAFETY: a letter ends where the four do.
            rest = unsafe { std::str::from_utf8_unchecked(after) };
        } else {
            let mut others = rest.chars();
            *places = [(); 4].map(|()| others.next().map_or(0, u32::from));
            rest = others.as_str();
        }
    }
    let count = text.chars().count();
    let Ok(count) = count.try_into() else {
        return PyString::new(py, text);
    };
    // SAFETY: that many letters are there, and the result is a new `str`.
    unsafe {
        Bound::from_owned_ptr(py, PyUnicode_FromWideChar(letters.as_ptr().cast(), count))
            .cast_into_unchecked()
    }
}
