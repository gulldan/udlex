# Accuracy and speed

The full tables behind the summary in the [README](../README.md). The evidence and the
script that turns it into numbers are in [`benchmarks/`](../benchmarks/README.md).

## Accuracy

On the official test splits for **103 languages**, udlex returned the exact
reference lemma **93.12%** of the time, averaged equally across languages.
The evaluation uses pre-tokenized Universal Dependencies 2.19 data.
The baseline copies the input unchanged. [Results by language](../dictionaries/catalog/evaluation.json)

| Languages | Scored on | udlex, macro % | Copy, % |
| --- | --- | ---: | ---: |
| 103 | official test split | 93.12 | 58.41 |
| 109 | two-fold estimate (no separate test data) | 85.67 | 57.54 |
| 12 | no gold lemmas: unmeasured | — | — |

The dictionaries use training and development texts. For languages without
an official development split, the substitute was introduced after the first
test evaluation. Treat those results as exploratory.

Every language: [languages.md](languages.md).

## Ten lemmatizers on the same test words

Compare the two percentages **within a row**. The languages differ from row to
row. The [evaluation protocol](../benchmarks/README.md#comparison-rules)
describes how the study handled overlapping training and test sentences,
including five spaCy languages where the training release was unknown.

| System | Languages | System, % | udlex, % |
| --- | ---: | ---: | ---: |
| Stanza | 65 | 95.32 | 96.40 |
| UDPipe 2 | 77 | 94.48 | 96.03 |
| Trankit | 46 | 91.32 | 96.71 |
| UDPipe 1 | 44 | 91.36 | 97.51 |
| simplemma | 33 | 90.75 | 97.25 |
| spaCy sm | 17 | 89.55 | 97.59 |
| spaCy lg | 17 | 90.63 | 97.59 |
| spaCy trf | 7 | 93.98 | 98.37 |
| LemmaGen3 | 16 | 82.27 | 97.83 |
| CoreNLP | 1 | 96.37 | 98.63 |

udlex scored higher than Stanza on 54 of 65 languages and higher than UDPipe 2
on 45 of 77. The median difference with UDPipe 2 is close to zero. A few
languages, especially Uzbek, explain much of the 1.5-point mean advantage for
udlex. Without Uzbek and Zaar, that gap falls to 0.8 percentage points.
Both systems led udlex by about one point on Korean.

## Time per word from Python

Measured with udlex 1.1.1. Time per token with both dictionaries loaded.
Each row uses the same languages for both systems. Other jobs shared the
machine during these measurements.

| Comparison | Languages | udlex, first / repeat pass | Other system, first / repeat pass |
| --- | ---: | ---: | ---: |
| simplemma | 37 | 0.42 / 0.10 µs | 0.75 / 0.16 µs |
| LemmaGen3 | 17 | 0.47 / 0.11 µs | 0.22 / 0.20 µs |

udlex caches recent guesses. In Python, 1.1.0 took 2.3 times as long as 1.0.1 on the first pass and
1.2 times as long on the next one (geometric means over 212 languages, 256 words per
batch). Across 39 languages, 1.1.1 took 91% and 96% of the corresponding
times of 1.1.0.

## Throughput and memory, udlex 1.0.0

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

[Generated tables](../benchmarks/generated/numbers.tex) ·
[Timing records](../benchmarks/evidence/speed) ·
[How to regenerate the tables, and the limits of the timing harness](../benchmarks/README.md)
