# Building dictionaries

There are two ways to get a dictionary that the release does not have: build a
small one from your own form/lemma tables, or rerun the release pipeline. For
fixes on top of a shipped dictionary, a [user dictionary](user-dictionary.md)
is simpler.

## Two words in a minute

Save this as `quickstart.py` and run it with `python quickstart.py`. Each line of the
table holds a word form and its lemma, separated by a tab.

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
udlex --bundle example-bundle lemma -q eng cats mice
```

## From a form/lemma table

`udlex.build_lexicon` builds one lexicon and publishes it atomically into a
directory, which must be called like its `name`. Do not build where release
archives are unpacked: their manifests accept only the dictionaries they came
with. Without a treebank it answers from your tables and guesses only lemmas that
they list:

```py
from pathlib import Path

import udlex

Path("my-bundle").mkdir(exist_ok=True)  # the bundle directory must exist
udlex.build_lexicon(
    "my-bundle/eng",
    train=None,
    dev=None,
    test=None,
    paradigms=[
        ("terms", "terms.tsv", False, False),  # consulted first
        ("general", "general.tsv", True, False),
    ],
    name="eng",
    language="English",
    iso639_3="eng",
)
lexicon = udlex.load("my-bundle", "eng")
```

Each table is plain UTF-8 TSV, one pair per line; further columns and spaces
around a cell are ignored. Blank lines, `# ` comments and rows with an empty
cell are skipped. `paradigms` lists the tables best first, as
`(label, path, lemma_first, normalized_unique)`:

- `lemma_first`: `False` for `form<TAB>lemma`, `True` for `lemma<TAB>form`.
- `normalized_unique`: `True` only for a table already NFC-normalised, sorted
  and with one row per form, as the release pipeline writes them. Pass `False`
  otherwise.

A row is also skipped, without an error, when its form and lemma differ and are
not written with letters of the same scripts: `USA → США`, `% → percent`,
`4 → four`. In a scraped dictionary such a row is usually a mistake. Japanese
kanji and kana count as one script.

`udlex --bundle my-bundle verify` checks that every lexicon in the directory
opens; `udlex --bundle my-bundle languages` lists them.

When a later version of udlex stores tables in a newer format,
`udlex --bundle my-bundle compile` writes those of your dictionaries anew from the
source tables that a build keeps beside them. What was learned from a treebank, the
guesser and the choice by neighbours, stays in the older format, which udlex goes on
reading, until you build the dictionary again.

A rebuild adds a generation and keeps the earlier ones, because a running
program may still read them; `udlex compile --prune` deletes only their source
tables. When every program has loaded the dictionary again and no build is
running, you can free the space: delete each directory in
`my-bundle/eng/.generations` that `my-bundle/eng/current` does not name.

With a training corpus (`train`, and optionally `dev`, as the JSONL splits the
release pipeline writes from CoNLL-U), the same call also learns the treebank
tables and suffix rules and tunes them on dev; the returned `Outcome` reports
what was built and its accuracy on `test` when given. A line is one sentence:

```json
{"tokens": ["The", "geese"], "lemmas": ["the", "goose"], "upos": ["DET", "NOUN"]}
```

`upos` may be left out, and a lemma may be `null` where it is not known. A token
that is only a line break or a tab is not learned; a word with one inside is an
error.

Without `dev`, everything you give ships: a word is answered as the training
corpus has it, else by the first table that lists it, and only a word that none
of them has is guessed, by suffix rules learned from the training corpus. Without
a corpus the rules come from the first table and answer only with a lemma that a
table lists; any other word stays as it is. A lemma of the training corpus
(without one: of the first table) counts as a form that keeps itself: after
`saws → saw`, a row `saw → see` of a later table changes nothing. With `dev`,
your words still stay unless it proves answers better without them, and rules
ship when they gain on it.

The release packages are built with two more options, which learn from the
corpus. `context_keys=True` learns when the neighbouring words or the `upos` tag
of an ambiguous form call for another lemma than its usual one. `guesser=True`
learns to write the lemmas of unknown words letter by letter, and to choose among
the likely ones by what the tables and the dictionaries know: such words get the
right lemma more often than with the rules alone, and the build takes longer. A
corpus of fewer than 50 different pairs of a word and its lemma is too small to learn
that from. With `dev`, each ships unless it makes the answers on `dev` worse than
chance explains.

## The release pipeline

[`dictionaries/`](../dictionaries) holds the scripts that built the 224 v1.2.1
packages: download and verify every pinned input, split the UD 2.19
treebanks, extract the dictionaries, choose the dictionary order and options
on dev, package wheels and archives with their licenses, and score them. The
stages, the data-use rules and the license policy are documented in
[`dictionaries/README.md`](../dictionaries/README.md); the inputs are pinned by
URL and SHA-256 in [`dictionaries/sources.json`](../dictionaries/sources.json)
and the license policy is [`dictionaries/policy.json`](../dictionaries/policy.json).

To add a dictionary source, add it to `sources.json` with its license and
pins, rebuild, and compare the new `evaluation.json` with the committed one in
[`dictionaries/catalog`](../dictionaries/catalog). After the catalog changes,
regenerate the documentation pages:

```sh
uv run --frozen python dictionaries/pages.py
```
