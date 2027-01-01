# How the numbers were measured

**The results are in the main README: [accuracy](../README.md#accuracy) and
[speed](../README.md#speed).** This folder holds the measurements behind them. The
accuracy of every language is in the [language table](../docs/languages.md).

## Accuracy

- Accuracy is exact lemma match on the words of the Universal Dependencies 2.19 test
  split.
- A system is compared with udlex only on languages where both were scored on the same
  test words. Rows of the table of systems therefore cover different languages and are
  not comparable with each other.
- udlex, UDPipe, Stanza and Trankit learned from the training texts of these treebanks.
  simplemma and LemmaGen3 were built from other word lists, and some of the spaCy models
  learned from other corpora. Where those follow other rules for lemmas, the score is lower.
- A language is dropped for a system when its model was trained on more than 1 % of our
  test sentences, when Stanza has no lemmatizer for it, or when Stanza's lemma dictionary
  knows at least half of the test word types our train lacks.
- For five spaCy languages (German, English, Croatian, Russian and Ukrainian) the UD
  release behind the model is not known, so this check was not possible; they stay in.
- French and Portuguese are missing from the table of languages: there the other systems
  were scored on another treebank than udlex.

Versions: simplemma 2.0.0, LemmaGen3 3.5.2, UDPipe 1 with the ud-2.5-191206 models,
UDPipe 2 with ud-2.17-251125, Stanza 1.15.1, Trankit 1.1.2, CoreNLP 4.6.0, and spaCy with
the 3.8.18 versions of its models.

## Speed

All times are from one core of an AMD Ryzen 9 7950X, called from Python. The text is the
test split of each language, already split into words, up to 20,000 words.

- **udlex 1.2.2, simplemma and LemmaGen3** were timed on 1 January 2027 with the v1.2.1
  dictionaries by [`new_text.py`](harness/new_text/new_text.py); its first lines say how
  to run it. Every run is a fresh process, which loads the dictionary, then reads the text
  for the first time, then four times more. The numbers are medians of five runs. udlex
  gets batches of 256 words, the other two single words, as each library is meant to be
  called. Other jobs used about three of the 16 cores.
- **The other systems** were timed in November 2026 on random samples of the same test
  sentences; `evidence/speed/cells.jsonl.gz` has every run. Five weeks later a second run
  on that machine gave the same one-core speeds within 10 % in the median. UDPipe 2 was
  not timed.
- The speed of udlex is that of new text in every row. "Times faster" is the geometric
  mean over the languages of a row; speeds and memory are medians.
- Memory is what the process holds with the dictionary or model loaded and the text in
  memory; for udlex, simplemma and LemmaGen3 after the first pass.

## Files

```sh
uv run --frozen python -I benchmarks/scripts/make_tables.py
```

prints the tables of the README and writes [`generated/numbers.tex`](generated/numbers.tex),
the accuracy results and the speeds of November 2026 as LaTeX macros. It reads only
committed files:

| Input | What it holds |
| --- | --- |
| `evidence/census/` | Other lemmatizers scored on the same test words, and the report of test sentences that their models had seen |
| `evidence/speed/new-text.jsonl.gz` | Every run of `new_text.py` |
| `evidence/speed/` | The runs of November 2026: `cells.jsonl.gz` has one record per timed cell, `summary.json` the medians, `environment.json` the machine and the hashes of everything timed |
| [`../dictionaries/catalog/`](../dictionaries/catalog) | `evaluation.json`, the accuracy of every package, and `DICTIONARIES.json`, their sources and licenses |

The udlex cells of November are those of 1.0.0, which guessed unknown words in a simpler
way. They appear only in `numbers.tex`, not in the README.

## The harness of November 2026

The cells were produced by the harness in
[`harness/speed`](harness/speed): `quiet_run.sh` drives
`all_languages.sh` (CPU modes) and a GPU phase, `bench.py` times each cell in a fresh
pinned process and checks every answer against the system's own accuracy run, and
`native/` is the Rust worker for udlex. The CPU cells of the other systems were reused
from an earlier session on the same machine with an earlier version of the harness;
[`evidence/speed/REUSED.md`](evidence/speed/REUSED.md) says which, and each reused cell
carries `reused_from`.

Each start of a run snapshots the environment, including the SHA-256 of every harness
file (`environment*.json`; those of the reused run are under `evidence/speed/reused/`).
The harness changed between starts: the reused competitor cells were timed by an
earlier `bench.py`, and the udlex cells by an earlier state of `harness/speed`. Its
files were edited after the measurement; only `native/Cargo.toml` still has the
recorded hash.
The first 16 udlex cells (Abkhaz, and one Abaza cell) were timed before a restart, by
the `bench.py` of `environment.json`, which differs only in not skipping languages
whose cells are all done.
The worker (`worker.py`) and the native udlex worker have the same hashes in every
snapshot.

The harness is here to be read; it does not run from this repository alone. Two parts
are not published: `compare_engines.py`, which opens spaCy and Trankit and which
`bench.py run` hashes for every system, and the `bench` package, which opens simplemma
and LemmaGen3.

`scripts/collect_evidence.py` copied the receipts into this directory and recorded the
digests of the release it timed. It keeps every measured value and drops what describes the machine's other
users: names of foreign processes (their CPU share stays), free-text operator notes and
absolute paths. The SHA-256 of each original file is in
[`evidence/sources.json`](evidence/sources.json).
Running it again on the same originals gives byte-identical files.
