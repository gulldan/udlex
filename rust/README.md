# udlex for Rust

[![crates.io](https://img.shields.io/crates/v/udlex-rs)](https://crates.io/crates/udlex-rs) [![docs.rs](https://img.shields.io/docsrs/udlex-rs)](https://docs.rs/udlex-rs) [![CI](https://github.com/gulldan/udlex/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/gulldan/udlex/actions/workflows/ci.yml?query=branch%3Amain) [![License: MIT](https://img.shields.io/badge/license-MIT-blue)](https://github.com/gulldan/udlex/blob/main/LICENSE)

**The Rust core of [udlex](https://github.com/gulldan/udlex), a fast lemmatizer for
224 languages.** It turns each word of a tokenized text into its dictionary form:
`mice were running` becomes `mouse be run`. Use it to match inflected words in search
or to count them in a corpus. It runs locally on a CPU and gives the same answer for
the same input.

## Install

```sh
cargo add udlex-rs
```

Each language is a separate download from the
[v1.2.1 release](https://github.com/gulldan/udlex/releases/tag/v1.2.1). Unpack it where
your program runs; several languages can share one `bundle` directory:

```sh
curl -fLO https://github.com/gulldan/udlex/releases/download/v1.2.1/udlex-dict-eng-nc-1.2.1-bundle.tar.gz
tar -xzf udlex-dict-eng-nc-1.2.1-bundle.tar.gz
```

**The English dictionary is for non-commercial use only**; many others allow
commercial use, see below. The crate needs Rust 1.101 or later.

## Use

```rust,no_run
fn main() -> Result<(), udlex_rs::Error> {
    let lexicon = udlex_rs::load("bundle", "eng")?;
    let lemmas = lexicon.lemmatize(&["The", "mice", "were", "running"]);
    println!("{}", lemmas.join(" ")); // the mouse be run
    Ok(())
}
```

- Split the text into words first: udlex takes a list of words.
- Load a dictionary once and share it between threads.
- For a search index, call `lemma(word, false)`, which looks at no neighbours, so that a
  word always gets the same lemma.
- For many sentences, call `lemmatize_many`.
- For the published speed, set `lto = true` and `codegen-units = 1` in the release
  profile of your program.

[API on docs.rs](https://docs.rs/udlex-rs) ·
[Example that reads sentences from a file](https://github.com/gulldan/udlex/blob/main/rust/examples/sentences.rs)

## Languages and licenses

The code is under the MIT license. Each dictionary has the license of its sources: 185
are CC BY-SA and allow commercial use, among them German, Spanish, French, Russian,
Chinese and Japanese; 39 are CC BY-NC-SA, for non-commercial use only, among them
English, Italian and Polish. Their file names contain `-nc`.

[All languages](https://github.com/gulldan/udlex/blob/main/docs/languages.md) with
license, accuracy and download size ·
[Accuracy](https://github.com/gulldan/udlex#accuracy) and
[speed](https://github.com/gulldan/udlex#speed) next to ten other lemmatizers

## Python, Go and C

The [main page](https://github.com/gulldan/udlex) lists the packages for Python, Go and
C. All carry the same version number and read the same dictionaries.
