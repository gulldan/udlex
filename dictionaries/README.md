# Dictionary packages

This directory builds one `udlex-dict-<iso>` package per language of
Universal Dependencies 2.19, from the treebank and from form-to-lemma
dictionaries whose licenses allow redistribution. Every input is pinned by URL
and SHA-256 in [`sources.json`](sources.json); the license policy lives in
[`policy.json`](policy.json).

```sh
dictionaries/build.sh /path/to/workdir [/path/to/previous-release]
```

The command needs Python 3.11 or newer with `udlex` built from this checkout and
`pymorphy3==2.0.6`. It runs the stages below. Run it again after an interruption
or a change: a download, an extracted source and a built language are reused only
while their inputs, the build code and the engine stay the same. The second path is
the `release` folder of the build to compare with; scoring is skipped without it.

| Stage | Script | Output |
| --- | --- | --- |
| Download and verify every input | `fetch.py` | `cache/<sha256>` |
| Pick one treebank per language, write splits | `splits.py` | `work/roster.json`, `work/splits/<iso>/` |
| Turn every dictionary into `form, lemma, count` tables | `extract.py` | `work/pairs/<source>/<iso>.tsv.gz` |
| Choose order and options on dev, build | `choose.py` | `work/build/<iso>/decision.json` |
| Wheels, archives, licenses, catalog | `package.py` | `release/packages/`, `release/DICTIONARIES.json` |
| Score this build, the previous release and copying | `evaluate.py` | `release/evaluation.json` |
| Per-language table | `report.py` | `release/EVALUATION.md` |

## Data use

A language whose anchor treebank has train and test splits learns from train.
Dev, when there is one, chooses the dictionary order, the engine options and the
rule thresholds, and joins the final refit. Test is read only by `evaluate.py`.
Dev and test lose every sentence whose document, sentence id or text occurs in
an earlier split, and each split keeps one copy of a repeated sentence. When no
dev sentence is left, a tenth of the training documents, chosen by hash, stands
in for dev and joins the final refit. Below 2,000 training tokens there is no
stand-in: everything ships.

The dictionary order follows the study's protocol: the exact best permutation
and ordered subset of the dictionaries are fitted on training words that the
other four fifths of training do not contain, and replace the declared order
only when the full cascade trained on train is better on dev by an exact
McNemar test (p ≤ 0.05) and by at least max(5, dev tokens / 10000) words. The
lemma adapter, the compound marker and the surface case of names
(`token_case`) pass the same gate. Combining marks that the training split never
writes, and accents that it writes in fewer than one word in a thousand
(Wiktionary stress, Latin vowel length), are removed from dictionary entries
before lookup; the vowel signs of a script it never uses stay. Of several lemmas
that a dictionary gives a form equally often, the one most frequent in the
training split is taken.

Every build with gold lemmas also learns a guesser for unknown words and a model
that chooses between the lemmas of an ambiguous word by the words beside it. Both
learn from train alone first and ship unless the answers on dev get worse with
them, at the level of the choice of the variant (`p <= 0.01`); then they learn
from train and dev, like the tables.

The Serbian and the Sanskrit treebank use one script and most readers the other
(Cyrillic, Devanagari), so these packages learn from every sentence in both.
They hold every dictionary row in both too.

A language with gold lemmas but no training split, or whose test split loses
every sentence to that rule (Bulgarian, Old French), learns from its whole
treebank. Its accuracy is a two-fold estimate: the treebank is cut into two
halves of whole documents, and each half is scored by a build that learned from
the other. Such packages keep the declared order; thresholds and the shipped
variant come from a dev carved out of their own training half, or, below 2,000
tokens, everything ships. Languages without gold lemmas get a package only when
a dictionary covers them; it holds lookup tables and suffix rules that answer
only with a lemma of these tables.

## Licenses

The build code is MIT, like the rest of udlex. Each dictionary package has its
own license, which follows from the sources listed in its `NOTICE` and in the
`sources` of its metadata; packages named `-nc` are for non-commercial use only.

Every table keeps the license of its source. The corpus tables (`exact`,
`lower`, rules, `entities`) are learned from the treebank alone and carry its
license; every row of the `external` table comes from exactly one dictionary
and carries that dictionary's license. A package with a non-commercial part is
named `udlex-dict-<iso>-nc` and released as a whole under CC BY-NC-SA 4.0;
otherwise the package takes the strictest license of its parts.

Like spaCy's `meta.json`, `SOURCES.json` (also the package's entry in
`DICTIONARIES.json`) lists `sources` with name, URL, version, author and SPDX
license, and for each the generation files it fills; `tables` groups the files
by part, `part_licenses` lists the distinct licenses, and `license`, the one
declared in the wheel's `License-Expression`, is CC-BY-NC-SA-4.0 for `-nc`
packages and the strictest part license otherwise. The parts are separable by
row, not by file: `external` merges all dictionaries, each row taken from the
first dictionary in the shipped order that holds the form, minus the forms the
corpus tables answer; rows whose shipped lemma differs from the dictionary's
(lemma adapter, compound marker, script guard) are counted as `changed_lemmas`.
`strings.txt`/`strings.idx` are one string pool that may hold lemmas of every
table and `meta.json` holds counts and the dev selection evidence; both are
listed as the `shared` part under the package license. The NOTICE has one
section per part. A treebank whose README and LICENSE disagree, and the
treebanks listed in `noncommercial_review`, count as non-commercial and carry
`requires_license_review`. Sources with copyleft or unclear licenses, and the
sources named in `excluded_sources`, are left out; both lists are
configuration. Where a left-out copyleft dictionary covers a language with a
dev split, `decision.json` records what including it would change on dev.

Each wheel and archive holds the treebank README and LICENSE, a NOTICE with the
attribution of every input, and `SOURCES.json` with digests, the selection
evidence and the recipe.

## Pins

Some upstream files are not versioned (kaikki.org extracts, BÍN, SALDO
morphology). They are pinned by URL and SHA-256 like every other input, so a
rebuild refuses them once the upstream file changes. To take a newer file, delete
the old `sha256` and `size` in `sources.json` and run `fetch.py --pin`, which
fills in what is missing. A source may also carry a `mirror`: `pairs-<id>.tar`
release assets holding its extracted `<iso>.tsv.gz` tables and the manifest that
names the upstream digests (`mirror.py` packs them, splitting any archive above
GitHub's 2 GiB asset limit). When a mirrored upstream file is gone or no longer
matches its pin, `fetch.py` downloads the archive instead and `extract.py`
starts from the pairs, after checking every table against the manifest. The
present sources carry no mirror.

## Catalog of this build

[`catalog/`](catalog) holds the `DICTIONARIES.json`, `evaluation.json`,
`EVALUATION.md` and `SHA256SUMS` of the build the packages were made from; the
wheels and archives themselves are release assets, not part of the repository.
`SHA256SUMS` lists them under `packages/`, the folder of the build. To check files
downloaded next to it:

```sh
sed 's,packages/,,' SHA256SUMS | sha256sum --ignore-missing -c
```
