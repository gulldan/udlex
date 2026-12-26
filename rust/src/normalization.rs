//! Canonical Unicode and language-aware casing shared by training and lookup.
//!
//! On-disk keys are NFC; normalising at every ingress makes equivalent
//! spellings address the same entry, without allocating for normal text.

use std::borrow::Cow;

use icu_casemap::CaseMapper;
use icu_casemap::options::TitlecaseOptions;
use icu_locale_core::{LanguageIdentifier, langid};
use icu_properties::props::Script;
use icu_properties::script::ScriptWithExtensions;
use unicode_normalization::char::{canonical_combining_class, compose, decompose_canonical};
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

#[cfg(kani)]
mod proofs;

const SCRIPT_PROFILE_WORDS: usize = 4;
const SCRIPT_PROFILE_BITS: usize = u64::BITS as usize;

/// Strong Unicode scripts in one surface or lemma, without heap allocation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ScriptProfile {
    words: [u64; SCRIPT_PROFILE_WORDS],
    unsupported: bool,
}

impl ScriptProfile {
    fn insert(&mut self, script: Script) {
        // Deprecated in icu_properties 2.3 without a replacement (icu4x#6067);
        // the numeric UScriptCode is still what indexes the profile bits.
        #[allow(deprecated)]
        let value = usize::from(script.to_icu4c_value());
        let Some(word) = self.words.get_mut(value / SCRIPT_PROFILE_BITS) else {
            self.unsupported = true;
            return;
        };
        *word |= 1_u64 << (value % SCRIPT_PROFILE_BITS);
    }

    fn has_strong_script(self) -> bool {
        self.words.iter().any(|word| *word != 0)
    }
}

fn compatible_script(script: Script, iso639_3: &str) -> Script {
    if iso639_3 == "jpn" && matches!(script, Script::Han | Script::Hiragana | Script::Katakana) {
        Script::Han
    } else {
        script
    }
}

fn script_profile(value: &str, iso639_3: &str) -> ScriptProfile {
    let mut profile = ScriptProfile::default();
    if value.is_ascii() {
        if value.bytes().any(|byte| byte.is_ascii_alphabetic()) {
            profile.insert(Script::Latin);
        }
        return profile;
    }
    let scripts = ScriptWithExtensions::new();
    for character in value.chars() {
        let script = scripts.get_script_val(character);
        if matches!(script, Script::Common | Script::Inherited) {
            continue;
        }
        if script == Script::Unknown {
            profile.unsupported = true;
            continue;
        }
        profile.insert(compatible_script(script, iso639_3));
    }
    profile
}

/// Whether a changing form-to-lemma pair preserves its Unicode script set.
///
/// Identity rows are always safe. Punctuation and inherited marks do not
/// manufacture a script, while non-identity pairs made only of such code
/// points fail closed. The builder and the user-dictionary writer call this
/// one implementation against the same pinned ICU data.
#[must_use]
pub fn scripts_compatible(form: &str, lemma: &str, iso639_3: &str) -> bool {
    if form == lemma {
        return true;
    }
    let form_profile = script_profile(form, iso639_3);
    let lemma_profile = script_profile(lemma, iso639_3);
    !form_profile.unsupported
        && !lemma_profile.unsupported
        && form_profile.has_strong_script()
        && form_profile == lemma_profile
}

/// The case mapping a language uses for dictionary keys and generated lemmas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Casing {
    /// Unicode's default, locale-independent mapping.
    #[default]
    Root,
    /// Turkish casing.
    Turkish,
    /// Azerbaijani casing.
    Azerbaijani,
    /// Lithuanian dotted-I context.
    Lithuanian,
    /// Greek contextual case mapping.
    Greek,
    /// Armenian ligature tailoring.
    Armenian,
    /// Dutch IJ title casing.
    Dutch,
    /// Persian letters, for which Arabic keyboards have look-alikes.
    Persian,
    /// Romanian letters, which older fonts write with a cedilla.
    Romanian,
}

impl Casing {
    /// Selects the casing from an ISO 639-3 language code.
    #[must_use]
    pub fn for_language(iso639_3: &str) -> Self {
        match iso639_3 {
            "tur" | "ota" => Self::Turkish,
            "aze" | "azb" => Self::Azerbaijani,
            "lit" => Self::Lithuanian,
            "ell" | "grc" => Self::Greek,
            "hye" | "hyw" => Self::Armenian,
            "nld" => Self::Dutch,
            "brh" | "ckb" | "kas" | "pes" | "urd" => Self::Persian,
            "ron" => Self::Romanian,
            _ => Self::Root,
        }
    }

    /// ICU locale identifier for this mapping.
    const fn language(self) -> LanguageIdentifier {
        match self {
            Self::Root | Self::Persian | Self::Romanian => langid!("und"),
            Self::Turkish => langid!("tr"),
            Self::Azerbaijani => langid!("az"),
            Self::Lithuanian => langid!("lt"),
            Self::Greek => langid!("el"),
            Self::Armenian => langid!("hy"),
            Self::Dutch => langid!("nl"),
        }
    }

    /// The letter of the language that a look-alike is typed for.
    pub const fn own_letter(self, letter: char) -> char {
        match (self, letter) {
            (Self::Persian, '\u{643}') => '\u{6A9}',
            (Self::Persian, '\u{64A}') => '\u{6CC}',
            (Self::Romanian, '\u{15E}') => '\u{218}',
            (Self::Romanian, '\u{15F}') => '\u{219}',
            (Self::Romanian, '\u{162}') => '\u{21A}',
            (Self::Romanian, '\u{163}') => '\u{21B}',
            _ => letter,
        }
    }

    /// Lowercases a string under this mapping.
    #[must_use]
    pub fn lowercase(self, text: &str) -> Cow<'_, str> {
        // Only the Turkic `I` makes ASCII lowercasing locale-dependent.
        if text.is_ascii() && !matches!(self, Self::Turkish | Self::Azerbaijani) {
            return if text.bytes().any(|byte| byte.is_ascii_uppercase()) {
                Cow::Owned(text.to_ascii_lowercase())
            } else {
                Cow::Borrowed(text)
            };
        }
        if !has_lowercase_mapping(text) {
            return Cow::Borrowed(text);
        }
        let mapper = CaseMapper::new();
        // Letters change one by one, unless the language or the end of the word
        // has a say.
        if matches!(
            self,
            Self::Root | Self::Dutch | Self::Armenian | Self::Persian | Self::Romanian
        ) && !text.contains(['Σ', 'İ'])
        {
            let letters = text.chars().map(|letter| mapper.simple_lowercase(letter));
            return Cow::Owned(into_nfc(letters.collect()));
        }
        match mapper.lowercase_to_string(text, &self.language()) {
            Cow::Borrowed(value) => Cow::Borrowed(value),
            Cow::Owned(value) => Cow::Owned(into_nfc(value)),
        }
    }

    /// Applies title casing to a lowercase candidate.
    #[must_use]
    pub fn title(self, text: &str) -> String {
        let mapper = CaseMapper::new();
        let mut rest = text.chars();
        let first = rest.next().unwrap_or_default();
        let capital = mapper.simple_titlecase(first);
        let tailored = match self {
            Self::Root | Self::Lithuanian | Self::Armenian | Self::Persian | Self::Romanian => {
                false
            }
            Self::Turkish | Self::Azerbaijani => first == 'i',
            Self::Dutch => text.starts_with("ij"),
            Self::Greek => true,
        };
        // Most words change in their first character only.
        if capital != first
            && !tailored
            && !has_lowercase_mapping(text)
            && none_flagged(text.as_bytes(), &COMPOSING, |_| false)
        {
            let mut title = String::with_capacity(text.len());
            title.push(capital);
            title.push_str(rest.as_str());
            return title;
        }
        let title = mapper
            .titlecase_segment_with_only_case_data_to_string(
                text,
                &self.language(),
                TitlecaseOptions::default(),
            )
            .into_owned();
        into_nfc(title)
    }

    /// Applies uppercase casing to a lowercase candidate.
    #[must_use]
    pub fn uppercase(self, text: &str) -> String {
        let mapped = CaseMapper::new()
            .uppercase_to_string(text, &self.language())
            .into_owned();
        into_nfc(mapped)
    }
}

/// Whether no character starts with two bytes in `blocks` or is one of `ascii`.
///
/// Conservative: flagged text falls through to the exact check.
// The crate's hottest loop. It moves on by branches, which the processor
// predicts: a step worked out from the first byte would make every character
// wait for the one before it.
fn none_flagged(bytes: &[u8], blocks: &[u64; 51], ascii: impl Fn(u8) -> bool) -> bool {
    let mut rest = bytes.iter();
    while let Some(&byte) = rest.next() {
        if byte < 0x80 {
            if ascii(byte) {
                return false;
            }
            continue;
        }
        let (Some(&next), Some(&row)) = (
            rest.next(),
            blocks.get(usize::from(byte.wrapping_sub(0xC2))),
        ) else {
            return false;
        };
        if row & (1_u64 << (next & 0x3F)) != 0 {
            return false;
        }
        if byte >= 0xE0 && (rest.next().is_none() || byte >= 0xF0 && rest.next().is_none()) {
            return false;
        }
    }
    true
}

/// Second bytes that can start a composable character, per lead byte
/// `0xC2..=0xF4`: bit `n` stands for the continuation byte `0x80 | n`.
/// `byte_tables_match_unicode` checks every table here against Unicode data.
const COMPOSING: [u64; 51] = [
    0x0000_0000_0000_0000, // 0xC2
    0x0000_0000_0000_0000, // 0xC3
    0x0000_0000_0000_0000, // 0xC4
    0x0000_0000_0000_0000, // 0xC5
    0x0000_0000_0000_0000, // 0xC6
    0x0000_0000_0000_0000, // 0xC7
    0x0000_0000_0000_0000, // 0xC8
    0x0000_0000_0000_0000, // 0xC9
    0x0000_0000_0000_0000, // 0xCA
    0x0000_0000_0000_0000, // 0xCB
    0xffff_ffff_ffff_ffff, // 0xCC
    0x4010_ffff_ffff_7fff, // 0xCD
    0x0000_0000_0000_0080, // 0xCE
    0x0000_0000_0000_0000, // 0xCF
    0x0000_0000_0000_0000, // 0xD0
    0x0000_0000_0000_0000, // 0xD1
    0x0000_0000_0000_00f8, // 0xD2
    0x0000_0000_0000_0000, // 0xD3
    0x0000_0000_0000_0000, // 0xD4
    0x0000_0000_0000_0000, // 0xD5
    0xbfff_ffff_fffe_0000, // 0xD6
    0x0000_0000_0000_03b6, // 0xD7
    0x0000_0000_07ff_0000, // 0xD8
    0x0001_0000_ffff_f800, // 0xD9
    0x0000_0000_0000_0000, // 0xDA
    0x0000_3d9f_9fc0_0000, // 0xDB
    0xffff_0000_0002_0000, // 0xDC
    0x0000_0000_0000_07ff, // 0xDD
    0x0000_0000_0000_0000, // 0xDE
    0x200f_f800_0000_0000, // 0xDF
    0xffbf_ffff_0000_0000, // 0xE0
    0xe089_ff14_9000_20e5, // 0xE1
    0x00a8_0800_0000_1019, // 0xE2
    0x0000_0000_0000_0005, // 0xE3
    0x0000_0000_0000_0000, // 0xE4
    0x0000_0000_0000_0000, // 0xE5
    0x0000_0000_0000_0000, // 0xE6
    0x0000_0000_0000_0000, // 0xE7
    0x0000_0000_0000_0000, // 0xE8
    0x0000_0000_0000_0000, // 0xE9
    0x0000_8cf9_0e00_0000, // 0xEA
    0x0000_0000_0000_0000, // 0xEB
    0x0000_0000_0000_0000, // 0xEC
    0x0000_0000_0000_0000, // 0xED
    0x0000_0000_0000_0000, // 0xEE
    0x0100_3ff0_0000_0000, // 0xEF
    0x0000_8000_6843_0000, // 0xF0
    0x0000_0000_0000_0000, // 0xF1
    0x0000_0000_0000_0000, // 0xF2
    0x0000_0000_0000_0000, // 0xF3
    0x0000_0000_0000_0000, // 0xF4
];

/// [`COMPOSING`] with the characters of [`varies_in_spelling`].
const SPECIAL: [u64; 51] = {
    let mut blocks = COMPOSING;
    blocks[0] |= 1 << (0xAD & 0x3F);
    blocks[0xCA - 0xC2] |= 1 << (0xBB & 0x3F) | 1 << (0xBC & 0x3F);
    blocks[0xD8 - 0xC2] |= 1 << (0x9C & 0x3F);
    blocks[0xE2 - 0xC2] |= 1 << (0x80 & 0x3F) | 1 << (0x81 & 0x3F);
    blocks[0xEF - 0xC2] |= 1 << (0xBB & 0x3F);
    blocks
};

/// [`SPECIAL`] with the characters of [`CASE_MAPPED`].
#[expect(
    clippy::indexing_slicing,
    reason = "outside the table it does not compile"
)]
const SPECIAL_OR_CASE_MAPPED: [u64; 51] = {
    let mut blocks = SPECIAL;
    let mut row = 0;
    while row < blocks.len() {
        blocks[row] |= CASE_MAPPED[row];
        row += 1;
    }
    blocks
};

/// Second bytes of the characters lowercasing changes, laid out like
/// [`COMPOSING`].
const CASE_MAPPED: [u64; 51] = [
    0x0000_0000_0000_0000, // 0xC2
    0x0000_0000_7f7f_ffff, // 0xC3
    0xaa55_5555_5555_5555, // 0xC4
    0x2b55_5555_5555_54aa, // 0xC5
    0x11ae_d2d5_b1db_ced6, // 0xC6
    0x55d6_5555_4aaa_adb0, // 0xC7
    0x6c05_5555_5555_5555, // 0xC8
    0x0000_0000_0000_557a, // 0xC9
    0x0000_0000_0000_0000, // 0xCA
    0x0000_0000_0000_0000, // 0xCB
    0x0000_0000_0000_0000, // 0xCC
    0x8045_0000_0000_0000, // 0xCD
    0x0000_0ffb_fffe_d740, // 0xCE
    0xe690_5555_5500_8000, // 0xCF
    0x0000_ffff_ffff_ffff, // 0xD0
    0x5555_5555_0000_0000, // 0xD1
    0x5555_5555_5555_5401, // 0xD2
    0x5555_5555_5555_2aab, // 0xD3
    0xfffe_5555_5555_5555, // 0xD4
    0x0000_0000_007f_ffff, // 0xD5
    0x0000_0000_0000_0000, // 0xD6
    0x0000_0000_0000_0000, // 0xD7
    0x0000_0000_0000_0000, // 0xD8
    0x0000_0000_0000_0000, // 0xD9
    0x0000_0000_0000_0000, // 0xDA
    0x0000_0000_0000_0000, // 0xDB
    0x0000_0000_0000_0000, // 0xDC
    0x0000_0000_0000_0000, // 0xDD
    0x0000_0000_0000_0000, // 0xDE
    0x0000_0000_0000_0000, // 0xDF
    0x0000_0000_0000_0000, // 0xE0
    0xff04_0000_0000_c00c, // 0xE1
    0x000f_0000_000c_0070, // 0xE2
    0x0000_0000_0000_0000, // 0xE3
    0x0000_0000_0000_0000, // 0xE4
    0x0000_0000_0000_0000, // 0xE5
    0x0000_0000_0000_0000, // 0xE6
    0x0000_0000_0000_0000, // 0xE7
    0x0000_0000_0000_0000, // 0xE8
    0x0000_0000_0000_0000, // 0xE9
    0x0000_2000_f600_0000, // 0xEA
    0x0000_0000_0000_0000, // 0xEB
    0x0000_0000_0000_0000, // 0xEC
    0x0000_0000_0000_0000, // 0xED
    0x0000_0000_0000_0000, // 0xEE
    0x1000_0000_0000_0000, // 0xEF
    0x0000_0000_6043_0000, // 0xF0
    0x0000_0000_0000_0000, // 0xF1
    0x0000_0000_0000_0000, // 0xF2
    0x0000_0000_0000_0000, // 0xF3
    0x0000_0000_0000_0000, // 0xF4
];

/// Second bytes of the marks and of the characters that decompose, laid out like
/// [`COMPOSING`].
const MARKED: [u64; 51] = [
    0x0000_0000_0000_0000, // 0xC2
    0xbe7e_ffbf_3e7e_ffbf, // 0xC3
    0x7ef1_ff3f_fffc_ffff, // 0xC4
    0x7fff_ff3f_fff3_f1f8, // 0xC5
    0x0001_8003_0000_0000, // 0xC6
    0xff31_ffcf_dfff_e000, // 0xC7
    0x000f_ffc0_cfff_ffff, // 0xC8
    0x0000_0000_0000_0000, // 0xC9
    0x0000_0000_0000_0000, // 0xCA
    0x0000_0000_0000_0000, // 0xCB
    0xffff_ffff_ffff_ffff, // 0xCC
    0x4010_ffff_ffff_ffff, // 0xCD
    0x0001_fc00_0001_d7e0, // 0xCE
    0x0000_0000_0018_7c00, // 0xCF
    0x0200_0000_0200_708b, // 0xD0
    0x00c0_0000_708b_0000, // 0xD1
    0x0000_0000_0000_03f8, // 0xD2
    0x033f_fcfc_fccf_0006, // 0xD3
    0x0000_0000_0000_0000, // 0xD4
    0x0000_0000_0000_0000, // 0xD5
    0xbfff_ffff_fffe_0000, // 0xD6
    0x0000_0000_0000_03b6, // 0xD7
    0x0000_007c_07ff_0000, // 0xD8
    0x0001_0000_ffff_f800, // 0xD9
    0x0000_0000_0000_0000, // 0xDA
    0x0000_3d9f_9fc8_0005, // 0xDB
    0xffff_0000_0002_0000, // 0xDC
    0x0000_0000_0000_07ff, // 0xDD
    0x0001_ffc0_0000_0000, // 0xDE
    0x200f_f800_0000_0000, // 0xDF
    0xffff_ffff_0000_0000, // 0xE0
    0xff89_ff15_f000_2007, // 0xE1
    0x00a8_0800_0000_1fd9, // 0xE2
    0x0000_0000_0000_000f, // 0xE3
    0x0000_0000_0000_0000, // 0xE4
    0x0000_0000_0000_0000, // 0xE5
    0x0000_0000_0000_0000, // 0xE6
    0x0000_0000_0000_0000, // 0xE7
    0x0000_0000_0000_0000, // 0xE8
    0x0000_0000_0000_0000, // 0xE9
    0xffff_8ffd_0e00_0000, // 0xEA
    0xffff_ffff_ffff_ffff, // 0xEB
    0xffff_ffff_ffff_ffff, // 0xEC
    0x0000_0000_7fff_ffff, // 0xED
    0x0000_0000_0000_0000, // 0xEE
    0x0100_3ff0_0000_0000, // 0xEF
    0x0000_8000_784b_0000, // 0xF0
    0x0000_0000_0000_0000, // 0xF1
    0x0000_0000_0000_0000, // 0xF2
    0x0000_0001_0000_0000, // 0xF3
    0x0000_0000_0000_0000, // 0xF4
];

/// Whether no character is a mark or holds one; `false` leaves the answer open.
pub fn is_unmarked(text: &str) -> bool {
    none_flagged(text.as_bytes(), &MARKED, |_| false)
}

/// Returns NFC, borrowing an already-normalised string.
///
/// A string is NFC as soon as every character is a starter (combining class
/// zero) that `NFC_QC` marks `Yes` — the quick check's accepting path.
#[must_use]
pub fn nfc(text: &str) -> Cow<'_, str> {
    if never_joins(text) || is_surely_nfc(text) {
        return Cow::Borrowed(text);
    }
    let normalised: String = text.nfc().collect();
    if normalised == text {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(normalised)
    }
}

/// The quick check, taken one step further where it answers `Maybe`: such a
/// character composes with the letter before it, if with anything. The words
/// of many Indic languages are full of them. `false` leaves the answer open.
fn is_surely_nfc(text: &str) -> bool {
    let last_part = |character| {
        let mut last = character;
        decompose_canonical(character, |part| last = part);
        last
    };
    let mut letter = None;
    let mut previous = 0;
    for character in text.chars() {
        let class = canonical_combining_class(character);
        if class != 0 && class < previous {
            return false;
        }
        match is_nfc_quick(std::iter::once(character)) {
            IsNormalized::Yes => {}
            IsNormalized::No => return false,
            IsNormalized::Maybe => {
                if letter.is_some_and(|letter| {
                    compose(letter, character).is_some()
                        || last_part(character) != character
                        // The mark would move in front of one inside the letter.
                        || (class != 0 && class < canonical_combining_class(last_part(letter)))
                }) {
                    return false;
                }
            }
        }
        if class == 0 {
            letter = Some(character);
        }
        previous = class;
    }
    true
}

/// Whether the same word is often typed with another character here: the
/// typographic apostrophes and hyphens, and the characters nobody sees. The
/// plain `'` does not count: Turkish text is full of it, and asking for each
/// such word again would take 70 % more time there.
pub const fn varies_in_spelling(character: char) -> bool {
    matches!(
        character,
        '\u{AD}'
            | '\u{2BB}'
            | '\u{2BC}'
            | '\u{61C}'
            | '\u{200B}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{2010}'
            | '\u{2011}'
            | '\u{2018}'
            | '\u{2019}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Whether the word is surely NFC and [spelled one way](varies_in_spelling) in
/// letters of its language.
#[inline]
pub fn is_plain(text: &str, casing: Casing) -> bool {
    none_flagged(text.as_bytes(), &SPECIAL, |_| false) && !has_own_letters(text, casing)
}

/// Whether the word is [plain](is_plain) and lowercasing leaves it as it is.
#[inline]
pub fn is_plain_lowercase(text: &str, casing: Casing) -> bool {
    none_flagged(text.as_bytes(), &SPECIAL_OR_CASE_MAPPED, |byte| {
        byte.is_ascii_uppercase()
    }) && !has_own_letters(text, casing)
}

/// Whether the language writes another letter for one of these.
fn has_own_letters(text: &str, casing: Casing) -> bool {
    matches!(casing, Casing::Persian | Casing::Romanian)
        && text.contains(|letter| casing.own_letter(letter) != letter)
}

/// Normalises an owned string, retaining its allocation when it is already NFC.
pub fn into_nfc(value: String) -> String {
    match nfc(&value) {
        Cow::Borrowed(_) => value,
        Cow::Owned(normalized) => normalized,
    }
}

/// Whether no character can compose or reorder with one before it; `false` leaves the
/// answer open.
pub fn never_joins(text: &str) -> bool {
    none_flagged(text.as_bytes(), &COMPOSING, |_| false)
}

/// Whether NFC text can compose or reorder with the NFC text before it. Its
/// first character alone decides, and none below U+0300 can.
pub fn joins_backwards(text: &str) -> bool {
    text.chars().next().is_some_and(|first| {
        let first_bytes = text.as_bytes().get(..first.len_utf8()).unwrap_or_default();
        !none_flagged(first_bytes, &COMPOSING, |_| false)
            && (canonical_combining_class(first) != 0
                || is_nfc_quick(std::iter::once(first)) != IsNormalized::Yes)
    })
}

/// Latin letters and the Cyrillic ones that look the same.
const LATIN: &str = "aceijopsxyhABCEHIJKMOPSTXYH";
const CYRILLIC: &str = "асеіјорѕхуһАВСЕНІЈКМОРЅТХУҺ";

/// Another spelling of an NFC word that tables may hold: without the marks NFC
/// leaves beside a Greek, Cyrillic, Armenian or Hebrew letter (stress, titlo,
/// cantillation), in one script where Latin and Cyrillic are mixed (`сiтуацыя`
/// with a Latin `i`), with the one accent a Greek word has outside a sentence,
/// with the `у` that Belarusian writes as `ў` after a vowel, and with `â` inside
/// a word for the `î` of Romanian before 1993.
pub fn respelled(word: &str, casing: Casing) -> Option<String> {
    // Elsewhere such a mark makes another word: a tone in Yoruba, a vowel in Syriac.
    let strips = word.contains(|character: char| {
        matches!(character, '\u{370}'..='\u{5FF}' | '\u{1F00}'..='\u{1FFF}' | '\u{A640}'..='\u{A69F}')
    });
    let circumflex = casing == Casing::Romanian && word.contains(['Î', 'î']);
    if !strips && !circumflex {
        return None;
    }
    let beside = |character: char| strips && canonical_combining_class(character) >= 200;
    let accent = |part: char| matches!(part, '\u{300}' | '\u{301}' | '\u{342}');
    let (mut latin, mut cyrillic) = (0_usize, 0_usize);
    let (mut accented, mut greek) = (false, false);
    let mut other = circumflex || word.starts_with(['ў', 'Ў']);
    for character in word.chars() {
        match character {
            'A'..='Z' | 'a'..='z' => latin = latin.saturating_add(1),
            '\u{400}'..='\u{482}' | '\u{48A}'..='\u{52F}' => cyrillic = cyrillic.saturating_add(1),
            '\u{370}'..='\u{3FF}' | '\u{1F00}'..='\u{1FFF}' => {
                decompose_canonical(character, |part| {
                    greek |= part == '\u{300}' || accented && accent(part);
                    accented |= accent(part);
                });
            }
            '\u{300}'.. => other |= beside(character),
            _ => {}
        }
    }
    let mixed = latin > 0 && cyrillic > 0;
    if !mixed && !greek && !other {
        return None;
    }
    let last = word.chars().count().saturating_sub(1);
    let mut spelling: String = word
        .chars()
        .enumerate()
        .filter(|&(_, character)| !beside(character))
        .map(|(at, character)| match character {
            'ў' if at == 0 => 'у',
            'Ў' if at == 0 => 'У',
            'î' if circumflex && (1..last).contains(&at) => 'â',
            'Î' if circumflex && (1..last).contains(&at) => 'Â',
            _ => character,
        })
        .collect();
    if mixed {
        let to_latin = latin > cyrillic;
        let (from, to) = if to_latin {
            (CYRILLIC, LATIN)
        } else {
            (LATIN, CYRILLIC)
        };
        let in_one_script = |character: char| {
            if character.is_ascii() == to_latin {
                return character;
            }
            let mut pairs = from.chars().zip(to.chars());
            pairs
                .find(|&(other, _)| other == character)
                .map_or(character, |(_, same)| same)
        };
        spelling = spelling.chars().map(in_one_script).collect();
    }
    if greek {
        accented = false;
        spelling = spelling
            .nfd()
            .filter(|&part| !accent(part) || !std::mem::replace(&mut accented, true))
            // A grave stands for an acute before another word.
            .map(|character| match character {
                '\u{300}' => '\u{301}',
                _ => character,
            })
            .collect();
    }
    let spelling = into_nfc(spelling);
    (spelling != word).then_some(spelling)
}

/// Whether lowercasing can change a string, including Unicode titlecase.
pub fn has_lowercase_mapping(text: &str) -> bool {
    if none_flagged(text.as_bytes(), &CASE_MAPPED, |byte| {
        byte.is_ascii_uppercase()
    }) {
        return false;
    }
    text.chars().any(changes_when_lowercased)
}

/// Asks the mapper itself, whose Unicode data can be newer than Rust's.
#[inline]
pub fn changes_when_lowercased(character: char) -> bool {
    match character {
        '\0'..='\x7F' => character.is_ascii_uppercase(),
        // Georgian text, which shares a row of `CASE_MAPPED` with old capitals.
        '\u{10D0}'..='\u{10FF}' => false,
        _ => CaseMapper::new().simple_lowercase(character) != character,
    }
}

#[cfg(test)]
mod tests {
    use icu_properties::CodePointSetData;
    use icu_properties::props::ChangesWhenLowercased;

    use super::*;

    #[test]
    fn ascii_script_profiles_match_icu() {
        let scripts = ScriptWithExtensions::new();
        for byte in 0..=0x7F_u8 {
            let character = char::from(byte);
            let script = scripts.get_script_val(character);
            let mut expected = ScriptProfile::default();
            if script == Script::Latin {
                expected.insert(script);
            } else {
                assert_eq!(script, Script::Common, "{character:?}");
            }
            for language in ["und", "eng", "jpn"] {
                for text in [character.to_string(), format!("0_{character}.9")] {
                    assert_eq!(script_profile(&text, language), expected, "{text:?}");
                }
            }
        }
        let mut latin = ScriptProfile::default();
        latin.insert(Script::Latin);
        assert_eq!(script_profile("012_AbZ.z9", "eng"), latin);
        assert_eq!(script_profile("", "eng"), ScriptProfile::default());
    }

    #[test]
    fn mixed_script_profiles_preserve_compatibility_checks() {
        for (form, lemma, language, expected) in [
            ("cafe\u{301}", "café", "fra", true),
            ("A\u{430}", "aa", "eng", false),
            ("A\u{430}", "a\u{430}", "eng", true),
            ("A漢かな", "a漢カナ", "jpn", true),
            ("A漢かな", "a漢カナ", "und", false),
            ("漢かな", "a漢カナ", "jpn", false),
            ("123", "45", "eng", false),
            ("123", "123", "eng", true),
            ("A\u{0378}", "a\u{0378}", "eng", false),
            ("", "x", "ara", false),
            ("كَتَبُوا!", "كَتَب", "ara", true),
            ("għoxorَيْ", "عشر", "ara", false),
            ("食べた", "食べる", "jpn", true),
            ("カタカナ", "かたかな", "jpn", true),
            ("カタカナ", "かたかな", "eng", false),
        ] {
            assert_eq!(
                scripts_compatible(form, lemma, language),
                expected,
                "{form:?} → {lemma:?} ({language})"
            );
        }
    }

    /// Rebuilds both byte tables over the whole code space from Unicode data.
    #[test]
    fn byte_tables_match_unicode() {
        let changes = CodePointSetData::new::<ChangesWhenLowercased>();
        let mut tables = [[0_u64; 51]; 3];
        for character in '\0'..=char::MAX {
            let composing = unicode_normalization::char::canonical_combining_class(character) != 0
                || !matches!(is_nfc_quick(std::iter::once(character)), IsNormalized::Yes);
            let case_mapped = changes_when_lowercased(character);
            let mut marked = unicode_normalization::char::is_combining_mark(character);
            decompose_canonical(character, |part| marked |= part != character);
            assert_eq!(case_mapped, changes.contains(character), "{character:?}");
            let mut buffer = [0; 4];
            let &[lead, next, ..] = character.encode_utf8(&mut buffer).as_bytes() else {
                // The ASCII half of the case table is `A..=Z`, spelled in the scan.
                assert_eq!(
                    (composing, case_mapped, marked),
                    (false, character.is_ascii_uppercase(), false)
                );
                continue;
            };
            for (table, flagged) in tables.iter_mut().zip([composing, case_mapped, marked]) {
                if let Some(row) = table.get_mut(usize::from(lead - 0xC2)) {
                    *row |= u64::from(flagged) << (next & 0x3F);
                }
            }
        }
        assert_eq!(tables, [COMPOSING, CASE_MAPPED, MARKED]);
    }

    #[test]
    fn a_plain_character_is_nfc_spelled_one_way_and_known_to_be_lowercase() {
        for character in (0..=0x0010_FFFF).filter_map(char::from_u32) {
            let text = character.to_string();
            let varies = varies_in_spelling(character);
            for casing in [Casing::Root, Casing::Persian, Casing::Romanian] {
                let varies = varies || casing.own_letter(character) != character;
                assert!(
                    !is_plain(&text, casing) || (!varies && nfc(&text) == text),
                    "{text}"
                );
                let kept = is_plain(&text, casing) && casing.lowercase(&text) == text;
                assert!(!is_plain_lowercase(&text, casing) || kept, "{text}");
            }
        }
    }

    #[test]
    fn lowercases_letters_added_after_the_toolchains_unicode_version() {
        assert_eq!(Casing::Root.lowercase("\u{A7DD}"), "\u{0277}");
    }

    /// ICU is the oracle for the ASCII shortcut in [`Casing::lowercase`].
    #[test]
    fn the_ascii_shortcut_answers_exactly_what_icu_would() {
        let mapper = CaseMapper::new();
        for casing in [
            Casing::Root,
            Casing::Turkish,
            Casing::Azerbaijani,
            Casing::Lithuanian,
            Casing::Greek,
            Casing::Armenian,
            Casing::Dutch,
        ] {
            for first in 0..=0x7F_u8 {
                for second in 0..=0x7F_u8 {
                    let text: String = [char::from(first), char::from(second)].iter().collect();
                    assert_eq!(
                        casing.lowercase(&text),
                        mapper.lowercase_to_string(&text, &casing.language()),
                        "{casing:?} {text:?}"
                    );
                }
            }
            for text in ["", "Dazu", "E-Mail", "ISBN", "McDonald's", "x"] {
                assert_eq!(
                    casing.lowercase(text),
                    mapper.lowercase_to_string(text, &casing.language()),
                    "{casing:?} {text:?}"
                );
            }
        }
    }

    /// The cheap answer must never contradict the exact one.
    #[test]
    fn byte_tables_never_contradict_the_exact_check() {
        for text in [
            "",
            "plain",
            "PLAIN",
            "café",
            "cafe\u{301}",
            "Привет",
            "привет",
            "Ёлка",
            "е\u{308}лка",
            "Ελληνικά",
            "ΟΔΟΣ",
            "ανο\u{387}",
            "\u{387}",
            "ırmak",
            "İstanbul",
            "한국어",
            "ハンカク",
            "Ａ",
            "日A",
            "中文",
            "\u{1E69}",
            "s\u{323}\u{307}",
            "ǅungla",
        ] {
            assert_eq!(nfc(text), text.chars().nfc().collect::<String>());
            assert_eq!(
                has_lowercase_mapping(text),
                text.chars()
                    .any(|character| character.to_lowercase().ne(std::iter::once(character))),
                "{text:?}"
            );
        }
    }

    /// The answer of a rule is normalised only if its addition joins backwards.
    #[test]
    fn what_does_not_join_backwards_leaves_every_stem_as_it_is() {
        for first in ('\u{80}'..'\u{20000}').map(String::from) {
            for stem in ["e", "x\u{301}", "\u{1100}", "\u{9C7}"] {
                let joined = format!("{stem}{first}");
                assert!(
                    joins_backwards(&first) || unicode_normalization::is_nfc(&joined),
                    "{joined:?}"
                );
            }
        }
    }

    #[test]
    fn nfc_borrows_normal_text_and_composes_equivalents() {
        assert!(matches!(nfc("café"), Cow::Borrowed(_)));
        assert!(matches!(nfc("a\u{331}"), Cow::Borrowed(_)));
        assert!(matches!(nfc("cafe\u{301}"), Cow::Owned(_)));
        assert_eq!(nfc("cafe\u{301}"), "café");
    }

    /// Two characters decide: one that composes, comes apart or is a mark, and
    /// one that the quick check leaves open.
    #[test]
    fn nfc_is_exact_where_the_quick_check_is_open() {
        let mut open = Vec::new();
        let mut before = std::collections::BTreeSet::new();
        // Two Hangul syllables stand for the other 11,170.
        for character in ('\0'..='\u{AC01}').chain('\u{D7A4}'..=char::MAX) {
            if is_nfc_quick(std::iter::once(character)) == IsNormalized::Maybe {
                open.push(character);
            }
            let mut parts = Vec::new();
            decompose_canonical(character, |part| parts.push(part));
            if parts.len() > 1 || canonical_combining_class(character) != 0 {
                before.insert(character);
                before.extend(parts);
            }
        }
        for first in before {
            // A mark needs a letter to stand on.
            let base = if canonical_combining_class(first) == 0 {
                ""
            } else {
                "x"
            };
            for last in &open {
                let text = format!("{base}{first}{last}");
                let expected: String = text.nfc().collect();
                let normalised = nfc(&text);
                assert_eq!(normalised, expected, "{}", text.escape_unicode());
                assert_eq!(
                    matches!(normalised, Cow::Borrowed(_)),
                    expected == text,
                    "{}",
                    text.escape_unicode()
                );
            }
        }
    }

    #[test]
    fn owned_nfc_keeps_normalised_storage_and_composes_decomposed_text() {
        for text in ["", "café", "a\u{331}", "ёлка"] {
            let owned = text.to_owned();
            let allocation = owned.as_ptr();
            let normalized = into_nfc(owned);
            assert_eq!(normalized, text);
            assert_eq!(normalized.as_ptr(), allocation);
        }
        for (text, expected) in [
            ("cafe\u{301}", "café"),
            ("е\u{308}лка", "ёлка"),
            ("A\u{30a}", "Å"),
        ] {
            assert_eq!(into_nfc(text.to_owned()), expected);
        }
    }

    #[test]
    fn owned_casing_matches_normalised_icu_across_locales() {
        let mapper = CaseMapper::new();
        for (casing, text) in [
            (Casing::Root, "CAFÉ"),
            (Casing::Root, "CAFE\u{301}"),
            (Casing::Root, "ЁЛКА"),
            (Casing::Turkish, "I\u{307}STANBUL"),
            (Casing::Azerbaijani, "İZMİR"),
            (Casing::Lithuanian, "I\u{301}"),
            (Casing::Greek, "ΟΔΟΣ"),
            (Casing::Armenian, "ԵՒ"),
            (Casing::Dutch, "IJKDIJK"),
        ] {
            let language = casing.language();
            assert_eq!(
                casing.lowercase(text),
                nfc(&mapper.lowercase_to_string(text, &language)),
                "lowercase: {casing:?} {text:?}"
            );
            assert_eq!(
                casing.title(text),
                nfc(&mapper.titlecase_segment_with_only_case_data_to_string(
                    text,
                    &language,
                    TitlecaseOptions::default(),
                )),
                "title: {casing:?} {text:?}"
            );
            assert_eq!(
                casing.uppercase(text),
                nfc(&mapper.uppercase_to_string(text, &language)),
                "uppercase: {casing:?} {text:?}"
            );
        }
    }

    #[test]
    fn turkic_i_mapping_is_language_aware() {
        assert_eq!(Casing::Turkish.lowercase("İSTANBUL"), "istanbul");
        assert_eq!(Casing::Turkish.lowercase("IRMAK"), "ırmak");
        assert_eq!(Casing::Turkish.title("istanbul"), "İstanbul");
        assert_eq!(Casing::Turkish.uppercase("izmir"), "İZMİR");
    }

    /// The shortcuts of `lowercase` and `title` against the general mapper, for
    /// every letter that changes, in all surroundings that can matter.
    #[test]
    fn case_mapping_letter_by_letter_is_the_same() {
        let mapper = CaseMapper::new();
        for letter in '\0'..=char::MAX {
            if mapper.simple_lowercase(letter) == letter
                && mapper.simple_titlecase(letter) == letter
            {
                continue;
            }
            for (before, after) in [
                ("", ""),
                ("", "jk"),
                ("", "σς"),
                ("", "ßǅ"),
                ("", "\u{301}"),
                ("", "\u{307}"),
                ("é", "É"),
                ("Σ", "Σ"),
            ] {
                let text = nfc(&format!("{before}{letter}{after}")).into_owned();
                for casing in [
                    Casing::Root,
                    Casing::Turkish,
                    Casing::Azerbaijani,
                    Casing::Lithuanian,
                    Casing::Greek,
                    Casing::Armenian,
                    Casing::Dutch,
                ] {
                    assert_eq!(
                        casing.lowercase(&text),
                        nfc(&mapper.lowercase_to_string(&text, &casing.language())),
                        "{casing:?} {text:?}"
                    );
                    assert_eq!(
                        casing.title(&text),
                        nfc(&mapper.titlecase_segment_with_only_case_data_to_string(
                            &text,
                            &casing.language(),
                            TitlecaseOptions::default(),
                        )),
                        "{casing:?} {text:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn titlecase_letters_are_seen_as_case_mapped() {
        assert_eq!(Casing::Root.lowercase("ǅungla"), "ǆungla");
        assert_eq!(Casing::Root.title("ǆungla"), "ǅungla");
        assert_eq!(Casing::Root.title("ßeta"), "Sseta");
        assert_eq!(Casing::Dutch.title("ijkdijk"), "IJkdijk");
    }

    #[test]
    fn locale_mappings_remain_nfc() {
        let lowered = Casing::Lithuanian.lowercase("I\u{301}");
        assert!(unicode_normalization::is_nfc(&lowered));
    }
}
