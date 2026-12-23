//! Symbolic inputs shared by the Kani proofs. Run them with `cargo kani`.

/// Any text of at most `CHARS` characters, each at most `BYTES / CHARS` bytes.
pub fn text<const CHARS: usize, const BYTES: usize>(buffer: &mut [u8; BYTES]) -> &str {
    let mut len = 0;
    for _ in 0..CHARS {
        if kani::any() {
            let character: char = kani::any();
            kani::assume(character.len_utf8() * CHARS <= BYTES);
            len += character.encode_utf8(&mut buffer[len..]).len();
        }
    }
    // SAFETY: only whole characters were written, one after another.
    unsafe { std::str::from_utf8_unchecked(&buffer[..len]) }
}

/// Any byte string of at most `N` bytes.
pub fn bytes<const N: usize>(buffer: &[u8; N]) -> &[u8] {
    &buffer[..kani::any_where(|len| *len <= N)]
}

/// Any file of `N` bytes, borrowed for good so no copy of it is modelled.
pub fn file<const N: usize>() -> &'static mut [u8; N] {
    Box::leak(Box::new(kani::any()))
}

/// The error of a failed check; `from_utf8` itself is what the proofs replace.
#[allow(invalid_from_utf8, reason = "the failure is the point")]
pub fn not_text() -> std::str::Utf8Error {
    std::str::from_utf8_mut(&mut [0xFF]).unwrap_err()
}

/// UTF-8 as Unicode's table 3-7 defines it: what `std` computes, without its
/// word-at-a-time path, which is what makes a proof over it costly.
pub fn utf8(bytes: &[u8]) -> Result<&str, std::str::Utf8Error> {
    let mut at = 0;
    while at < bytes.len() {
        let byte = |offset: usize| bytes.get(at + offset).copied().unwrap_or(0);
        let follows = |offset: usize| byte(offset) & 0xC0 == 0x80;
        at += match (byte(0), byte(1)) {
            (0..=0x7F, _) => 1,
            (0xC2..=0xDF, 0x80..=0xBF) => 2,
            (0xE0, 0xA0..=0xBF)
            | (0xE1..=0xEC | 0xEE | 0xEF, 0x80..=0xBF)
            | (0xED, 0x80..=0x9F)
                if follows(2) =>
            {
                3
            }
            (0xF0, 0x90..=0xBF) | (0xF1..=0xF3, 0x80..=0xBF) | (0xF4, 0x80..=0x8F)
                if follows(2) && follows(3) =>
            {
                4
            }
            _ => return Err(not_text()),
        };
    }
    // SAFETY: the loop above accepted every character.
    Ok(unsafe { std::str::from_utf8_unchecked(bytes) })
}

#[kani::proof]
#[kani::unwind(6)]
fn std_validates_utf8_as_unicode_defines_it() {
    let buffer: [u8; 5] = kani::any();
    let bytes = bytes(&buffer);
    assert_eq!(utf8(bytes).is_ok(), std::str::from_utf8(bytes).is_ok());
}

/// Error texts are not what is proved, and formatting them is costly.
pub fn no_format(_: std::fmt::Arguments<'_>) -> String {
    String::new()
}
