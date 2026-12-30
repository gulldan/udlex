**English** · [Русский](https://github.com/gulldan/udlex/blob/main/README.ru.md) · [简体中文](https://github.com/gulldan/udlex/blob/main/README.zh-CN.md)

# udlex

**Turn words into dictionary forms on a CPU.** Give udlex the tokens
`mice were running` and the English dictionary returns `mouse be run`. Use it to
match inflected words in a search index or count occurrences of the same word
across a corpus.

The Rust engine looks up tokens in compiled tables from Universal Dependencies
and open dictionaries. It runs locally and gives deterministic results. You can
call it from Python, the command line, Rust, C or [Go](https://github.com/gulldan/udlex-go).

[224 languages and licenses](https://github.com/gulldan/udlex/blob/main/docs/languages.md) · [API](https://github.com/gulldan/udlex/blob/main/docs/api.md) · [Evaluation](https://github.com/gulldan/udlex/blob/main/benchmarks/README.md) · [Releases](https://github.com/gulldan/udlex/releases)

Dictionaries that you build with udlex 1.2.0 have [more compact tables](https://github.com/gulldan/udlex/commit/ceb8108ad9d6595feecb8e81e989a1348a087722)
and predict the lemma of an unknown word one letter at a time. The published
v1.1.0 dictionaries work with 1.2.0 but were built before this change.

## Install

Use Python 3.11+ and [uv](https://docs.astral.sh/uv/). In an empty directory,
run `uv init --bare` first. In an existing uv project, start here.

The engine and each dictionary install separately. The **English dictionary
is for non-commercial use only**. Check the [license for your language](https://github.com/gulldan/udlex/blob/main/DICTIONARY_LICENSES.md)
or build a dictionary from your own data below.

```sh
uv add udlex
uv add "udlex-dict-eng-nc @ https://github.com/gulldan/udlex/releases/download/v1.1.0/udlex_dict_eng_nc-1.1.0-py3-none-any.whl"
uv run udlex lemma -q eng mice were running
```

Expected output, one lemma per word in the original order.

```text
mouse
be
run
```

## Use

```py
import udlex

lexicon = udlex.load("eng")
print(lexicon.lemmatize(["mice", "were", "running"]))
# ['mouse', 'be', 'run']
```

Split text into tokens before calling udlex. Load the dictionary once per
process and share it across threads. To use a consistent key for a search
index, pass `context=False` to `lemmatize` when indexing and querying.

## Languages

The engine is on PyPI. Its [1.2.0 release](https://github.com/gulldan/udlex/blob/main/CHANGELOG.md)
uses the [v1.1.0 dictionaries](https://github.com/gulldan/udlex/releases/tag/v1.1.0).
Pick a three-letter ISO 639-3 code from the [language table](https://github.com/gulldan/udlex/blob/main/docs/languages.md).
It lists each dictionary's license, download size and accuracy.

- `uv run udlex languages` lists installed dictionaries.
- `uv run udlex install --dry-run fin rus` prints download URLs for Finnish
  and Russian. Use `uv add` with the wheel URL so the dependency stays in `uv.lock`.
- Outside a uv project, `udlex install <iso> ...` installs into the current
  environment with `uv pip` or pip. Inside a project it prints the `uv add`
  command because `uv sync` removes untracked packages.

<details>
<summary>Supported platforms, wheel names and offline installation</summary>

Wheels cover Linux with glibc 2.28+ (x86_64 and aarch64), macOS (arm64 and
x86_64) and Windows (x86_64). Building from source on other systems such as
Alpine or older Linux distributions requires Rust 1.101+.

Download `udlex_dict_<iso>-1.1.0-py3-none-any.whl` and install the file with
`uv add`. Non-commercial wheels have `_nc` after the code. Python and the CLI
find the installed dictionaries in the `udlex_bundle` namespace.

Each `udlex-dict-<iso>-1.1.0-bundle.tar.gz` archive (`-nc` after the code where
applicable) extracts to `bundle/<iso>`. Unpack several into one directory.
Without a dictionary wheel, udlex looks in `./bundle`. You can also set
`UDLEX_BUNDLE` or pass the directory to `udlex.load(directory, iso)`.

</details>

<details>
<summary>Build a two-word dictionary from a local file</summary>

Install the engine with `uv add udlex`. No dictionary download is required.
Save this as `quickstart.py` and run `uv run quickstart.py`. Each line in
the input table contains a word form and its lemma separated by a tab.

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

</details>

## Documentation

[Quick start](https://github.com/gulldan/udlex/blob/main/docs/quickstart.md) · [Python, CLI and C API](https://github.com/gulldan/udlex/blob/main/docs/api.md) · [Override individual words](https://github.com/gulldan/udlex/blob/main/docs/user-dictionary.md) · [Build dictionaries](https://github.com/gulldan/udlex/blob/main/docs/building-dictionaries.md)

## Accuracy

On the official test splits for **103 languages**, udlex returned the exact
reference lemma **92.35%** of the time, averaged equally across languages.
The evaluation uses pre-tokenized Universal Dependencies 2.19 data.
The baseline copies the input unchanged. [Results by language](https://github.com/gulldan/udlex/blob/main/dictionaries/catalog/evaluation.json)

| Languages | Scored on | udlex, macro % | Copy, % |
| --- | --- | ---: | ---: |
| 103 | official test split | 92.35 | 58.41 |
| 109 | two-fold estimate (no separate test data) | 82.31 | 57.54 |
| 12 | no gold lemmas: unmeasured | — | — |

The dictionaries use training and development texts. For languages without
an official development split, the substitute was introduced after the first
test evaluation. Treat those results as exploratory.

<details>
<summary>Compare ten lemmatizers on matched test words</summary>

Compare the two percentages **within a row**. The languages differ from row to
row. The [evaluation protocol](https://github.com/gulldan/udlex/blob/main/benchmarks/README.md#comparison-rules)
describes how the study handled overlapping training and test sentences,
including five spaCy languages where the training release was unknown.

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

udlex scored higher than Stanza on 42 of 65 languages. UDPipe 2 scored higher
than udlex on 41 of 77. The median difference with UDPipe 2 is close to zero.
A few languages, especially Uzbek, explain most of the one-point mean advantage
for udlex. Without Uzbek and Zaar, that gap falls to 0.3 percentage points.
Both systems led udlex by about five points on Korean.

</details>

## Speed and memory

**Python, udlex 1.1.1.** Time per token with both dictionaries loaded.
Each row uses the same languages for both systems. Other jobs shared the
machine during these measurements.

| Comparison | Languages | udlex, first / repeat pass | Other system, first / repeat pass |
| --- | ---: | ---: | ---: |
| simplemma | 37 | 0.42 / 0.10 µs | 0.75 / 0.16 µs |
| LemmaGen3 | 17 | 0.47 / 0.11 µs | 0.22 / 0.20 µs |

<details>
<summary>Version changes and historical throughput for udlex 1.0.0</summary>

udlex caches recent guesses. In Python, 1.1.0 took 2.3 times as long as 1.0.1
on the first pass and 1.2 times as long on the next pass (geometric means over
212 languages, 256 words per batch). Across 39 languages, 1.1.1 took 91% and
96% of the corresponding times for 1.1.0.

**The table below uses udlex 1.0.0 and its own dictionaries.** Measurements
used pre-tokenized UD 2.19 test sentences on an AMD Ryzen 9 7950X with 16 cores
and an RTX 4090. Rates are medians across languages. Speedups are geometric means
of per-language ratios on one core. Parallel rates use the faster of 16 threads
and 16 processes, or one GPU for neural systems. Memory is median resident memory
after loading the model and test text, measured on one core for the same languages.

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

Rust throughput ranged from 6.2 to 120 million words/s per core for dictionaries
with lookup tables. Sixteen of 169 packages copied every input and reached up to
858 million words/s. Excluding them gives a median of 45.9 million words/s.
simplemma was faster only on Georgian, by 1% against Rust and 30% against Python.
Python gained 1.46× on 16 threads and 8.9× on 16 processes. UDPipe 2 was not
timed. Results depend on the processor and the mix of words.

[Generated tables](https://github.com/gulldan/udlex/blob/main/benchmarks/generated/numbers.tex) · [Timing records](https://github.com/gulldan/udlex/tree/main/benchmarks/evidence/speed) · [How to regenerate tables and limits of the timing harness](https://github.com/gulldan/udlex/blob/main/benchmarks/README.md)

</details>

## Limitations

- **Input.** Supply tokens. The engine does not split sentences, tokenize text
  or assign parts of speech.
- **Ambiguous forms.** For words such as *left*, `lemmatize` considers at most
  two words on each side. `lemma` uses no context. Pass a part of speech with
  `upos=` to resolve ambiguity.
- **Unseen words.** Most packages guess from the letters of the word. Thirteen
  return unknown words unchanged. Set `use_rules=False` or pass `--lookup-only`
  on the command line to disable guessing.
- **Variation.** Accuracy ranges from below 50% to nearly 100%. Many estimates
  rely on small corpora. Check the [language table](https://github.com/gulldan/udlex/blob/main/docs/languages.md).
- **Memory.** Half the downloads are under 0.4 MB. Finnish downloads at 392 MB
  and occupies 1,005 MB on disk. Russian uses 275 MB, Polish 202 MB and Serbian
  155 MB on disk. Opening a dictionary reads the entire file into the shared
  file cache. Memory pressure can evict pages and slow down lookups.

## Other interfaces

- **Rust.** Run `cargo add udlex-rs`, extract a bundle, then call
  `let lexicon = udlex_rs::load("bundle", "eng")?;` and
  `lexicon.lemma("mice", false)`. [Rust API](https://docs.rs/udlex-rs)
- **C.** [Download the Linux or macOS build](https://github.com/gulldan/udlex/releases/tag/v1.2.0)
  (`udlex-native-1.2.0-*.tar.gz`) or build `libudlex_capi` from the repository
  root with `cargo build --locked --release --manifest-path rust/Cargo.toml -p udlex-capi`.
  [Header](https://github.com/gulldan/udlex/blob/main/rust/capi/include/udlex.h) · [C API](https://github.com/gulldan/udlex/blob/main/docs/api.md#c-api)
- **Go.** [gulldan/udlex-go](https://github.com/gulldan/udlex-go)

## Licenses

The engine uses the [MIT license](https://github.com/gulldan/udlex/blob/main/LICENSE). Each dictionary has its own
[license and sources](https://github.com/gulldan/udlex/blob/main/DICTIONARY_LICENSES.md). Of the 224 packages in v1.1.0,
185 use CC BY-SA (184 under 4.0 and one under 3.0). The remaining 39 use
CC BY-NC-SA 4.0, including English, Czech, Arabic and Italian.
**Packages ending in `-nc` are for non-commercial use only.**

Each table retains its source license. The released dictionaries contain no
lemmas annotated by a language model. `SOURCES.json` lists the URL, version,
author and license of every source. When redistributing a dictionary, follow
its license and keep `NOTICE` and `SOURCES.json`.

## Citation

[Cite udlex](https://github.com/gulldan/udlex/blob/main/CITATION.cff) · [Contribute](https://github.com/gulldan/udlex/blob/main/CONTRIBUTING.md)
