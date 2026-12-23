# udlex

**English** · [Русский](https://github.com/gulldan/udlex/blob/main/README.ru.md) · [简体中文](https://github.com/gulldan/udlex/blob/main/README.zh-CN.md)

udlex is a dictionary lemmatizer. It looks up each token in compiled tables
learned from Universal Dependencies treebanks and open dictionaries; most packages
also guess unknown words from suffix rules. The core is Rust; the package adds
Python bindings and a command line, and the same core builds as a C library.
There is no neural network: nothing to run on a GPU, and the answers are
deterministic.

## Install

With [uv](https://docs.astral.sh/uv/), add the engine and a dictionary to your
project:

```sh
uv add udlex
uv add "udlex-dict-eng-nc @ https://github.com/gulldan/udlex/releases/download/v1.1.0/udlex_dict_eng_nc-1.1.0-py3-none-any.whl"
uv run udlex lemma eng mice were running
```

Python 3.11 or newer. Wheels are built for Linux with glibc 2.28 or later
(x86_64, aarch64), macOS (arm64, x86_64) and Windows (x86_64). On other
platforms, among them older Linux and Alpine, uv builds from source and needs
Rust 1.89 or newer.

The engine is on PyPI; the dictionaries are not. Each language is a separate
wheel attached to the [v1.1.0 release](https://github.com/gulldan/udlex/releases/tag/v1.1.0),
and `uv add` with the wheel URL records it in `uv.lock` like any dependency.
`uv run udlex install --dry-run fin rus` prints the URLs for any languages.
`udlex install <iso> ...` installs them into the current environment with
`uv pip` (pip when uv is missing); inside a uv project it prints the `uv add`
command to run, because `uv sync` removes packages the lock does not list.

Wheels are named `udlex_dict_<iso>-1.1.0-py3-none-any.whl`, with `_nc` after
the code for [non-commercial](#licenses) packages such as English. They install
into the `udlex_bundle` namespace, where `udlex.load` and the command line find
them. Every package is also published as `udlex-dict-<iso>-1.1.0-bundle.tar.gz`
(`-nc` likewise), which unpacks into `bundle/<iso>`. Unpack several into the same
place; udlex reads `./bundle` when no dictionary wheel is installed, or the
directory in `UDLEX_BUNDLE`, or one you pass as `udlex.load(directory, iso)`.

## Use

```py
import udlex

lexicon = udlex.load("eng")  # load once per process; safe to share across threads
print(lexicon.lemmatize(["The", "mice", "were", "running"]))
```

The input is a list of tokens: udlex has no tokenizer. Languages are named by
ISO 639-3 code. From the shell:

```sh
uv run udlex lemma eng mice were running
uv run udlex languages
```

### Try it without downloading anything

This builds a two-word dictionary from a `form<TAB>lemma` table and runs it.
Save it as `quickstart.py` and run `uv run quickstart.py`.

```python
from pathlib import Path

import udlex

bundle = Path("example-bundle")
bundle.mkdir(exist_ok=True)
words = bundle / "lemmas.tsv"
words.write_text("cats\tcat\nmice\tmouse\n", encoding="utf-8")

udlex.build_lexicon(
    str(bundle / "eng"),
    train=None,
    dev=None,
    test=None,
    paradigms=[("example", str(words), False, False)],
    name="eng",
    language="English",
    iso639_3="eng",
)
lexicon = udlex.load(bundle, "eng")
print(lexicon.lemmatize(["cats", "mice", "unknown"]))
# ['cat', 'mouse', 'unknown']
```

```sh
uv run udlex --bundle example-bundle lemma -q eng cats mice
```

## Documentation

- [Quick start](https://github.com/gulldan/udlex/blob/main/docs/quickstart.md)
- [API: Python, command line, C](https://github.com/gulldan/udlex/blob/main/docs/api.md)
- [Languages and accuracy](https://github.com/gulldan/udlex/blob/main/docs/languages.md)
- [User dictionary: your own overrides](https://github.com/gulldan/udlex/blob/main/docs/user-dictionary.md)
- [Building dictionaries](https://github.com/gulldan/udlex/blob/main/docs/building-dictionaries.md)

## Languages

The v1.1.0 release has dictionaries for 224 languages, one package per
language. The [language table](https://github.com/gulldan/udlex/blob/main/docs/languages.md)
lists each package with its license, how it was scored and its accuracy.

## Accuracy

Exact lemma match on the gold tokens of Universal Dependencies 2.19
([`evaluation.json`](https://github.com/gulldan/udlex/blob/main/dictionaries/catalog/evaluation.json)).
*Copy* returns every token unchanged.

| Languages | Scored on | udlex, macro % | Copy, % |
| --- | --- | ---: | ---: |
| 103 | official test split | 91.32 | 58.41 |
| 109 | two-fold estimate (no separate test data) | 80.43 | 57.54 |
| 12 | no gold lemmas: unmeasured | — | — |

Against other lemmatizers on identical test words (from
[`benchmarks/generated/numbers.tex`](https://github.com/gulldan/udlex/blob/main/benchmarks/generated/numbers.tex)).
Each row averages over the languages both systems cover, after dropping
languages whose model saw our test sentences, so rows are not comparable with
each other.

| System | Languages | System, % | udlex, % |
| --- | ---: | ---: | ---: |
| Stanza | 65 | 95.32 | 94.72 |
| UDPipe 2 | 77 | 94.48 | 94.28 |
| Trankit | 46 | 91.32 | 95.25 |
| UDPipe 1 | 44 | 91.36 | 95.93 |
| simplemma | 33 | 90.75 | 95.90 |
| spaCy sm | 17 | 89.55 | 96.21 |
| spaCy lg | 17 | 90.63 | 96.21 |
| spaCy trf | 7 | 93.98 | 97.80 |
| LemmaGen3 | 16 | 82.27 | 96.80 |
| CoreNLP | 1 | 96.37 | 98.26 |

Stanza is more accurate than udlex by 0.6 points and UDPipe 2 by 0.2: they are
neural models that see the whole sentence and its part-of-speech tags. udlex is
ahead of the other systems on average.

## Speed and memory

These figures are of udlex 1.0.0 with its packages. Against 1.0.1 with those
packages, udlex 1.1.0 with the new ones takes 0.80 of the time from Python for
batches of 256 words and 1.09 for one word at a time (geometric means over 212
languages); the packages look more up than before.

All systems were timed on one AMD Ryzen 9 7950X (16 cores) with an RTX 4090,
on the pre-tokenized UD 2.19 test sentences of every language each system
supports. Rates are medians over languages. *udlex faster* is the geometric
mean, over the languages a system was timed on, of how many times faster udlex
is on one core, called from Rust and from Python. *Parallel* is the better of 16
processes and 16 threads, or one GPU for neural systems. *Memory* is the resident
set of a process on one core that has loaded the model and the test text: that
system's median, then udlex's from Rust and from Python on the same languages.

| System | Languages | Words/s, one core | udlex faster, × (Rust / Python) | Words/s, parallel | Memory, MB (system / Rust / Python) |
| --- | ---: | ---: | ---: | ---: | ---: |
| **udlex, Rust** | 169 | 54.4M | — | 759M | 6 |
| **udlex, Python** | 169 | 18.0M | — | 142M | 29 |
| simplemma | 37 | 6.6M | 5.4 / 2.2 | 57.8M | 81 / 32 / 55 |
| LemmaGen3 | 17 | 3.5M | 9.5 / 3.9 | 32.5M | 35 / 59 / 82 |
| CoreNLP | 1 | 27k | 1,965 / 696 | 336k | 251 / 25 / 47 |
| spaCy sm | 20 | 27k | 1,422 / 586 | 218k | 699 / 41 / 64 |
| spaCy lg | 20 | 25k | 1,568 / 646 | 165k | 1,516 / 41 / 64 |
| UDPipe 1 | 50 | 15k | 2,177 / 910 | 151k | 125 / 26 / 49 |
| Stanza | 90 | 4.5k | 8,160 / 3,447 | 16k (GPU) | 1,016 / 10 / 34 |
| spaCy trf | 8 | 278 | 143,271 / 55,319 | 20k (GPU) | 1,239 / 41 / 64 |
| Trankit | 53 | 74 | 433,457 / 186,480 | 3.9k (GPU) | 2,938 / 27 / 50 |

Called from Rust, udlex handles 6.2 to 120 million words per second on one core,
depending on the language. 16 of the 169 timed packages only copy their input:
they reach 858 million, and without them the median is 45.9 million. simplemma,
the fastest other system, is faster only on Georgian: by 1 % than udlex from
Rust and by 30 % than udlex from Python. The Python binding gains 1.46 times on
16 threads and 8.9 times on 16 processes. UDPipe 2 was not timed. Numbers depend
on the CPU and on the token mix of the test texts. The values come from
[`numbers.tex`](https://github.com/gulldan/udlex/blob/main/benchmarks/generated/numbers.tex);
the receipts are in
[`benchmarks/evidence/speed`](https://github.com/gulldan/udlex/tree/main/benchmarks/evidence/speed).

## Limitations

- **Tokens in, lemmas out.** There is no tokenizer, sentence splitter or
  tagger. Split the text first.
- **No context by default.** Each token gets one lemma, whatever the sentence.
  A form with several possible lemmas (English *saw*: *see* or *saw*) always
  gets the same one. This is the main gap to Stanza and UDPipe 2. With
  `context=True`, `lemmatize` settles part of these forms by the previous and
  the next word; with `upos=`, by the part of speech you pass.
- **Unknown words** are guessed from suffix rules learned from the treebank, if
  the package has rules: `udlex languages` then shows the mode `full` or `rules`.
  21 of the 224 packages have none, Arabic and Chinese among them, and return an
  unknown word unchanged. A guess is weaker than a neural model;
  `use_rules=False` (`--lookup-only` on the command line) turns guessing off.
- **Accuracy varies by language**, from near 100 % to under 50 %; check the
  [language table](https://github.com/gulldan/udlex/blob/main/docs/languages.md)
  before relying on a language. For the 109 languages without separate test
  data the accuracy is a two-fold estimate, mostly on small treebanks, and 12
  languages have no gold lemmas at all.
- **A few dictionaries are large.** Half of the downloads are under 0.23 MB, but
  Finnish is 373 MB and takes 956 MB on disk; Russian takes 245 MB, Polish 181 MB
  and Serbian 141 MB. Opening a dictionary reads all of it. This memory is file cache:
  processes share it, and when the system runs short it takes the cache back and
  lookups get slower. The language table lists the size of every download.
- **Partly exploratory scores.** For languages without an official dev split,
  the dev stand-in was introduced after the first test evaluation.
- **No machine-labelled lemmas.** The released dictionaries contain no lemmas
  labelled by a language model; each package lists its sources in
  `SOURCES.json`.
- **Non-commercial treebanks.** 39 packages, among them English, Czech,
  Arabic and Italian, learned from a treebank under a non-commercial license
  and may only be used non-commercially.

## Other interfaces

- **Rust**: `cargo add udlex-rs`, open an unpacked `-bundle.tar.gz` with
  `let lexicon = udlex_rs::load("bundle", "eng")?;` and call
  `lexicon.lemma("mice", false)`; see [docs.rs](https://docs.rs/udlex-rs).
- **C library**: `cargo build --locked --release --manifest-path rust/Cargo.toml -p udlex-capi`
  builds `libudlex_capi` with the header
  [`rust/capi/include/udlex.h`](https://github.com/gulldan/udlex/blob/main/rust/capi/include/udlex.h);
  the [v1.1.0 release](https://github.com/gulldan/udlex/releases/tag/v1.1.0)
  has it prebuilt for Linux and macOS (`udlex-native-1.1.0-*.tar.gz`); see the
  [C API](https://github.com/gulldan/udlex/blob/main/docs/api.md#c-api).
- **Go**: [gulldan/udlex-go](https://github.com/gulldan/udlex-go).

## Licenses

The code is [MIT](https://github.com/gulldan/udlex/blob/main/LICENSE).

Each dictionary package has its own license, which follows from its sources:
in v1.1.0, 185 packages are CC BY-SA (184 version 4.0, 1 version 3.0) and 39 are
CC BY-NC-SA 4.0. Packages whose name ends in `-nc` are for
non-commercial use only. Inside a package every table keeps the license of its
source, and `SOURCES.json` lists each source with its URL, version, author and
license, as spaCy's `meta.json` does. If you ship a dictionary, keep its
`NOTICE` and `SOURCES.json` and follow its license. All sources and package
licenses are listed in
[DICTIONARY_LICENSES.md](https://github.com/gulldan/udlex/blob/main/DICTIONARY_LICENSES.md).

## Citation

See [CITATION.cff](https://github.com/gulldan/udlex/blob/main/CITATION.cff).
Contributions: [CONTRIBUTING.md](https://github.com/gulldan/udlex/blob/main/CONTRIBUTING.md).
