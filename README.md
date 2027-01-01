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

Share of words with the right lemma, in percent, best in bold:

| Language | udlex | UDPipe 2 | Stanza | spaCy lg | simplemma |
| --- | ---: | ---: | ---: | ---: | ---: |
| Arabic `arb` | 95.28 | 95.25 | **95.50** | — | — |
| Catalan `cat` | 98.81 | **99.49** | 99.08 | 96.55 | 95.38 |
| Danish `dan` | 97.31 | **97.65** | 96.99 | 94.85 | 94.91 |
| Dutch `nld` | 95.99 | **96.48** | 95.50 | 91.34 | 91.11 |
| English `eng` | 98.63 | **99.06** | 98.72 | 96.61 | 94.72 |
| Finnish `fin` | **96.30** | 92.33 | 95.22 | 81.73 | 84.00 |
| German `deu` | **99.00** | 98.09 | 98.50 | 83.06 | 97.08 |
| Greek `ell` | **98.38** | 96.16 | 96.58 | 88.93 | 92.81 |
| Hindi `hin` | **98.87** | **98.87** | 96.84 | — | 95.24 |
| Italian `ita` | 98.25 | **98.92** | 98.35 | 97.47 | 95.20 |
| Japanese `jpn` | 98.16 | **98.53** | 98.32 | — | — |
| Korean `kor` | 93.23 | **94.39** | 94.16 | 87.10 | — |
| Polish `pol` | 98.32 | **98.41** | 97.33 | 93.74 | 94.76 |
| Romanian `ron` | **96.19** | 95.85 | 95.85 | 70.19 | 86.93 |
| Russian `rus` | **97.66** | 97.58 | 96.69 | 85.86 | 93.25 |
| Slovenian `slv` | 98.26 | **98.73** | 97.88 | 95.93 | 95.31 |
| Spanish `spa` | 98.90 | 99.12 | **99.31** | 98.57 | 92.84 |
| Swedish `swe` | **98.36** | 97.89 | 98.01 | 91.74 | 94.21 |
| Turkish `tur` | 93.62 | **94.73** | 93.64 | — | 91.16 |
| Ukrainian `ukr` | 97.68 | **97.76** | 96.67 | 89.68 | 91.84 |

These are the 15 languages that all five systems cover, and five large ones that some
of them lack. French and Portuguese are missing because the other systems were scored
there on another treebank. Of these 20 languages, UDPipe 2 is more accurate than udlex on
12 and Stanza on 8, mostly by less than one point; both are neural.

Averages over every language that a system shares with udlex:

| System | Languages | System, % | udlex, % | udlex better / worse, languages |
| --- | ---: | ---: | ---: | ---: |
| UDPipe 2 | 77 | 94.48 | 96.03 | 45 / 29 |
| Stanza | 65 | 95.32 | 96.40 | 54 / 11 |
| Trankit | 46 | 91.32 | 96.71 | 41 / 5 |
| UDPipe 1 | 44 | 91.36 | 97.51 | 44 / 0 |
| simplemma | 33 | 90.75 | 97.25 | 33 / 0 |
| spaCy lg | 17 | 90.63 | 97.59 | 17 / 0 |
| spaCy sm | 17 | 89.55 | 97.59 | 17 / 0 |
| LemmaGen3 | 16 | 82.27 | 97.83 | 16 / 0 |
| spaCy trf | 7 | 93.98 | 98.37 | 7 / 0 |
| CoreNLP | 1 | 96.37 | 98.63 | 1 / 0 |

Compare averages within a row only, because each row covers different languages. The
lead over UDPipe 2 comes from a few languages; the median difference is close to zero.
udlex, UDPipe, Stanza and Trankit learned from the same treebanks as the test sets. The
others also draw on word lists and corpora with other rules for lemmas, which can lower
their scores here: the German, Russian and Ukrainian models of spaCy, for example.

[Accuracy of every language](https://github.com/gulldan/udlex/blob/main/docs/languages.md) ·
[How accuracy was compared](https://github.com/gulldan/udlex/blob/main/benchmarks/README.md#accuracy)

## Speed

Words per second on one core of an AMD Ryzen 9 7950X, called from Python, with the
dictionary or model loaded. Each row covers the languages that both systems have:

| System | Languages | System, words/s | udlex, words/s | udlex is faster | Memory, MB: system / udlex |
| --- | ---: | ---: | ---: | ---: | ---: |
| LemmaGen3 | 17 | 4.1M | 4.8M | 1.1× | 22 / 33 |
| simplemma | 37 | 1.5M | 4.7M | 2.9× | 66 / 29 |
| spaCy sm | 20 | 27k | 4.8M | 180× | 699 / 32 |
| spaCy lg | 20 | 25k | 4.8M | 200× | 1516 / 32 |
| UDPipe 1 | 50 | 15k | 4.6M | 260× | 125 / 29 |
| CoreNLP | 1 | 27k | 8.3M | 310× | 251 / 34 |
| Stanza | 90 | 4.5k | 3.5M | 840× | 1016 / 26 |
| spaCy trf | 8 | 278 | 5.2M | 20k× | 1239 / 32 |
| Trankit | 53 | 74 | 4.4M | 54k× | 2938 / 29 |

M is a million, k a thousand. All but LemmaGen3 and simplemma also tag parts of speech in
that time. On an RTX 4090, spaCy trf reaches 20k words per second, Stanza 16k and
Trankit 3.9k. UDPipe 2 was not timed.

udlex 1.2.2 was given lists of 256 words of a text that it had not seen before. The
median over 169 languages is 5.2M such words per second from Python and 7.4M from Rust;
when the same text returns, 19.5M and 35.7M.

[How speed was measured](https://github.com/gulldan/udlex/blob/main/benchmarks/README.md#speed)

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

- [API](https://github.com/gulldan/udlex/blob/main/docs/api.md) for Python, the command
  line, Rust and C, with offline installation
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
