use std::path::PathBuf;

use pyo3::prelude::*;

use crate::format::TokenCase;
use crate::lexicon::{self, RuntimeLexicon};
use crate::probe::Options;

use super::super::support::{parse_span_case, parse_span_multiword, parse_token_case};
use super::super::user_dictionary::_user_dictionary_code;
use super::{Lexicon, to_py};

/// One atomic configuration for both Python loading entry points.
pub(super) struct RuntimeConfig<'a> {
    options: Options,
    /// An explicit choice applies to both paths; `None` keeps the token path
    /// closed and lets the span path follow the generation's measured policy.
    use_entities_lower: Option<bool>,
    span_case: Option<&'a str>,
    span_multiword: Option<&'a str>,
    phrase_patterns: Option<Vec<(String, String)>>,
    /// Token case override for the acceptance machinery; `None` follows the
    /// generation's measured convention.
    token_case: Option<&'a str>,
}

impl<'a> RuntimeConfig<'a> {
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    pub(super) const fn new(
        use_external: bool,
        use_rules: bool,
        use_exact: bool,
        use_lower: bool,
        use_exact_lower: bool,
        use_external_lower: Option<bool>,
        use_entities: bool,
        use_entities_lower: Option<bool>,
        use_user: bool,
        protected: bool,
        span_case: Option<&'a str>,
        span_multiword: Option<&'a str>,
        phrase_patterns: Option<Vec<(String, String)>>,
        token_case: Option<&'a str>,
    ) -> Self {
        Self {
            options: Options {
                use_entities,
                use_entities_lower: false,
                use_user,
                use_exact,
                use_lower,
                use_exact_lower,
                use_external,
                use_external_lower: match use_external_lower {
                    Some(value) => value,
                    None => use_external,
                },
                use_rules,
                protected,
            },
            use_entities_lower,
            span_case,
            span_multiword,
            phrase_patterns,
            token_case,
        }
    }

    pub(super) fn configure(
        self,
        py: Python<'_>,
        mut base: lexicon::Lexicon,
        user_bundle: Option<PathBuf>,
    ) -> PyResult<Lexicon> {
        let user = user_bundle
            .map(|root| {
                py.detach(|| {
                    let code = _user_dictionary_code(root.clone(), &base.meta().iso639_3);
                    crate::UserDictionary::open_from_bundle(root, code)
                })
                .map_err(|error| to_py(&error))
            })
            .transpose()?
            .flatten();
        let mut options = self.options;
        options.use_entities_lower = self.use_entities_lower.unwrap_or(false);
        if let Some(value) = self.token_case {
            base.set_surface_case(parse_token_case(value)? == TokenCase::Surface);
        }
        let span_lower = self
            .use_entities_lower
            .unwrap_or_else(|| base.span_options().use_entities_lower);
        let mut conventions = base.span_conventions();
        if let Some(value) = self.span_case {
            conventions.case_transfer = parse_span_case(value)?.transfers();
        }
        if let Some(value) = self.span_multiword {
            conventions.multiword = parse_span_multiword(value)?;
        }
        base.set_span_conventions(conventions);
        if let Some(mut rows) = self.phrase_patterns {
            #[allow(deprecated)]
            base.set_phrase_patterns(&mut rows)
                .map_err(|error| to_py(&error))?;
        }
        let inner = RuntimeLexicon::new(base, user).map_err(|error| to_py(&error))?;
        Ok(Lexicon {
            inner,
            options,
            span_lower,
            lemma_strings: std::sync::Mutex::default(),
        })
    }
}
