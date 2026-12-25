# udlex

**English** · [Русский](https://github.com/gulldan/udlex/blob/main/README.ru.md) · [简体中文](https://github.com/gulldan/udlex/blob/main/README.zh-CN.md)

udlex is a dictionary lemmatizer. It looks up each token in compiled tables
learned from Universal Dependencies treebanks and open dictionaries; most packages
also guess unknown words by their letters. The core is Rust; the package adds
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
Rust 1.101 or newer.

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
| 103 | official test split | 92.35 | 58.41 |
| 109 | two-fold estimate (no separate test data) | 82.31 | 57.54 |
| 12 | no gold lemmas: unmeasured | — | — |

Against other lemmatizers on identical test words (from
[`benchmarks/generated/numbers.tex`](https://github.com/gulldan/udlex/blob/main/benchmarks/generated/numbers.tex)).
Each row averages over the languages both systems cover, after dropping
languages whose model saw our test sentences, so rows are not comparable with
each other.

| System | Languages | System, % | udlex, % |
| --- | ---: | ---: | ---: |
| Stanza | 65 | 95.32 | 95.79 |
| UDPipe 2 | 77 | 94.48 | 95.45 |
| Trankit | 46 | 91.32 | 96.19 |
| UDPipe 1 | 44 | 91.36 | 97.02 |
| simplemma | 33 | 90.75 | 96.88 |
| spaCy sm | 17 | 89.55 | 97.04 |
| spaCy lg | 17 | 90.63 | 97.04 |
| spaCy trf | 7 | 93.98 | 98.22 |
| LemmaGen3 | 16 | 82.27 | 97.58 |
| CoreNLP | 1 | 96.37 | 98.47 |

udlex is ahead of every system on average, also of the neural ones that see the
whole sentence. It beats Stanza by 0.5 points and on 42 of 65 languages. UDPipe 2
is level with it on the median language and better on 41 of 77; the average is 1.0
points in favour of udlex because of a few languages, Uzbek above all, and 0.3
without Uzbek and Zaar. udlex is furthest behind both on Korean, by 5 points. The
packages learn from the training and the development texts.

## Speed and memory

These figures are of udlex 1.0.0 with its packages. udlex 1.1.0 pays for its
accuracy with time: from Python, a text that it has not seen takes 2.3 times as
long as with 1.0.1, and one that it has just seen 1.2 times, because it keeps its
last guesses (geometric means over 212 languages, batches of 256 words). udlex
1.1.1 needs 0.91 and 0.96 of the time of 1.1.0 (39 languages). With the
dictionaries of both loaded beforehand, a word takes udlex 1.1.1 0.42 µs on the
first pass over a text and 0.10 µs on later ones, simplemma 0.75 µs and 0.16 µs
(37 shared languages). LemmaGen3 is faster on a new text and slower on a repeated
one: 0.22 µs and 0.20 µs, against 0.47 µs and 0.11 µs of udlex on its 17
languages. The times of 1.1.1 were taken beside other jobs on the machine.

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
- **Little context.** For a form with several possible lemmas (English *left*:
  *leave* or *left*) `lemmatize` looks at two words on each side at most, and
  `lemma` at none. With `upos=`, the part of speech that you pass decides;
  `context=False` gives a form the same lemma everywhere.
- **Unknown words** are guessed by their letters, as the words of the treebank and
  of the dictionaries teach it, if the package has learned to. 13 of the 224
  packages have not, and return an unknown word unchanged. `use_rules=False`
  (`--lookup-only` on the command line) turns guessing off.
- **Accuracy varies by language**, from near 100 % to under 50 %; check the
  [language table](https://github.com/gulldan/udlex/blob/main/docs/languages.md)
  before relying on a language. For the 109 languages without separate test
  data the accuracy is a two-fold estimate, mostly on small treebanks, and 12
  languages have no gold lemmas at all.
- **A few dictionaries are large.** Half of the downloads are under 0.4 MB, but
  Finnish is 392 MB and takes 1,005 MB on disk; Russian takes 275 MB, Polish
  202 MB and Serbian 155 MB. Opening a dictionary reads all of it. This memory is file cache:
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
  the [v1.1.1 release](https://github.com/gulldan/udlex/releases/tag/v1.1.1)
  has it prebuilt for Linux and macOS (`udlex-native-1.1.1-*.tar.gz`); see the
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
