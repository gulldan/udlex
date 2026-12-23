use pyo3::exceptions::PyOSError;
use pyo3::ffi::{PyInterpreterState_Get, PyInterpreterState_GetID};
use pyo3::prelude::*;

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
