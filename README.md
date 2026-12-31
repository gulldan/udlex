**English** · [Русский](https://github.com/gulldan/udlex/blob/main/README.ru.md) · [简体中文](https://github.com/gulldan/udlex/blob/main/README.zh-CN.md) · [Español](https://github.com/gulldan/udlex/blob/main/README.es.md) · [日本語](https://github.com/gulldan/udlex/blob/main/README.ja.md) · [Deutsch](https://github.com/gulldan/udlex/blob/main/README.de.md)

# udlex

[![PyPI](https://img.shields.io/pypi/v/udlex)](https://pypi.org/project/udlex/) [![crates.io](https://img.shields.io/crates/v/udlex-rs)](https://crates.io/crates/udlex-rs) [![CI](https://github.com/gulldan/udlex/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/gulldan/udlex/actions/workflows/ci.yml?query=branch%3Amain) [![License: MIT](https://img.shields.io/badge/license-MIT-blue)](https://github.com/gulldan/udlex/blob/main/LICENSE)

**udlex is a fast lemmatizer for 224 languages.** It turns each word of a
tokenized text into its dictionary form: `mice were running` becomes
`mouse be run`. Use it to match inflected words in search or to count them in a
corpus. It runs locally on a CPU and gives the same answer for the same input.

## Install

```sh
pip install udlex
udlex install eng
```

The second command downloads the English dictionary. Each language is a separate
package, named by its [three-letter code](https://github.com/gulldan/udlex/blob/main/docs/languages.md).
**The English dictionary is for non-commercial use only**; many others
allow commercial use, see below.

In a [uv](https://docs.astral.sh/uv/) project, run `uv add udlex` and
`uv run udlex install eng`, then the `uv add` command it prints, so that
`uv.lock` records the dictionary.

udlex needs Python 3.11 or later and no other Python packages. There are wheels for
Linux (glibc 2.28 or later) and macOS on x86_64 and ARM64, and for Windows on x86_64.

## Use

```py
import udlex

lexicon = udlex.load("eng")
print(lexicon.lemmatize(["The", "mice", "were", "running"]))
# ['the', 'mouse', 'be', 'run']
```

From the command line:

```sh
udlex lemma -q eng mice were running
```

- Split the text into words first: udlex takes a list of words.
- Load a dictionary once and share it between threads.
- For a search index, pass `context=False` both when indexing and when querying, so
  that a word always gets the same lemma.

## Languages and licenses

The code is under the MIT license. Each dictionary has the license of its sources.

| Dictionary license | Languages |
| --- | --- |
| CC BY-SA: commercial use allowed | 185, including German `deu`, Spanish `spa`, French `fra`, Portuguese `por`, Russian `rus`, Chinese `cmn`, Japanese `jpn`, Korean `kor` and Turkish `tur` |
| CC BY-NC-SA: **non-commercial use only** | 39, including English `eng`, Italian `ita`, Polish `pol`, Dutch `nld`, Czech `ces`, Ukrainian `ukr`, Arabic `arb` and Hindi `hin` |

[All languages](https://github.com/gulldan/udlex/blob/main/docs/languages.md) with
accuracy and download size · [License details](https://github.com/gulldan/udlex/blob/main/DICTIONARY_LICENSES.md),
including extra conditions of some sources

If your language or license does not fit, [build a dictionary](https://github.com/gulldan/udlex/blob/main/docs/building-dictionaries.md)
from your own word list.

## Accuracy

On the official Universal Dependencies 2.19 test sets, udlex returns the exact
reference lemma for **93.12%** of words, averaged over 103 languages. Leaving every
word unchanged would give 58.41%.

The same test words, given to other lemmatizers:

| System | Languages | System, % | udlex, % |
| --- | ---: | ---: | ---: |
| Stanza | 65 | 95.32 | 96.40 |
| UDPipe 2 | 77 | 94.48 | 96.03 |
| spaCy lg | 17 | 90.63 | 97.59 |
| simplemma | 33 | 90.75 | 97.25 |

Compare numbers within a row only, because each row covers different languages. The
lead over UDPipe 2 comes from a few languages; the median difference is close to
zero. On Korean, Stanza and UDPipe 2 are about one point better.
[All ten systems and the method](https://github.com/gulldan/udlex/blob/main/docs/benchmarks.md)

## Speed

Time per word from Python with the dictionaries loaded, measured with udlex 1.1.1:

| Compared with | Languages | udlex, first / repeated pass | Other system, first / repeated pass |
| --- | ---: | ---: | ---: |
| simplemma | 37 | 0.42 / 0.10 µs | 0.75 / 0.16 µs |
| LemmaGen3 | 17 | 0.47 / 0.11 µs | 0.22 / 0.20 µs |

[Throughput, memory and neural systems](https://github.com/gulldan/udlex/blob/main/docs/benchmarks.md)

## Limitations

- **Words only.** udlex does not split text into words or sentences and does not tag
  parts of speech.
- **Ambiguous words.** For a word such as *left*, `lemmatize` looks at up to two words
  on each side and can still choose the wrong lemma. If you know the part of speech,
  pass it with `upos=`.
- **Unknown words.** Most dictionaries guess the lemma from the letters. Pass
  `use_rules=False` to `load` to get unknown words back unchanged.
- **Uneven accuracy.** It ranges from under 40% to nearly 100%, and many estimates rest
  on small corpora. Check your language in the [table](https://github.com/gulldan/udlex/blob/main/docs/languages.md).

## Rust, Go and C

| For | Package | Install |
| --- | --- | --- |
| Python | [udlex](https://pypi.org/project/udlex/) | `pip install udlex` |
| Rust | [udlex-rs](https://crates.io/crates/udlex-rs) | `cargo add udlex-rs` |
| Go | [udlex-go](https://github.com/gulldan/udlex-go) | `go get github.com/gulldan/udlex-go` |
| C | [libudlex_capi](https://github.com/gulldan/udlex/blob/main/docs/api.md#c-api) | [archive for Linux or macOS](https://github.com/gulldan/udlex/releases/latest) |

All four carry the same version number and read the same dictionaries.

## Documentation

- [Quick start](https://github.com/gulldan/udlex/blob/main/docs/quickstart.md), with
  offline installation
- [API](https://github.com/gulldan/udlex/blob/main/docs/api.md) for Python, the command
  line, Rust and C
- [Override single words](https://github.com/gulldan/udlex/blob/main/docs/user-dictionary.md)
- [Build a dictionary](https://github.com/gulldan/udlex/blob/main/docs/building-dictionaries.md)
- [Changelog](https://github.com/gulldan/udlex/blob/main/CHANGELOG.md)

## Trust and support

Releases are built from this repository by GitHub Actions. PyPI shows the
[provenance](https://pypi.org/project/udlex/#files) of every file, and each GitHub
release is immutable and carries SHA-256 checksums.

[Ask a question or report a bug](https://github.com/gulldan/udlex/issues) ·
[Report a vulnerability](https://github.com/gulldan/udlex/blob/main/SECURITY.md) ·
[Contribute](https://github.com/gulldan/udlex/blob/main/CONTRIBUTING.md) ·
[Cite udlex](https://github.com/gulldan/udlex/blob/main/CITATION.cff)
