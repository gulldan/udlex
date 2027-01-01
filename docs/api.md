# API

[Install](#install) · [Python](#python) · [Command line](#command-line) ·
[Rust](#rust) · [C](#c-api)

The Python package is the full interface; `help(udlex)` explains every argument. The
command line and the C library have a part of it.

## Install

`pip install udlex` takes a wheel from PyPI. Where there is none, for example on Alpine
or a Linux older than glibc 2.28, it builds the package, which needs Rust 1.101 or newer.

`udlex install rus deu` downloads dictionaries from the
[v1.2.1 release](https://github.com/gulldan/udlex/releases/tag/v1.2.1) and installs them
into the current environment. The next `uv sync` of a uv project would remove them, so
there the command also prints the `uv add` line that records them in `uv.lock`. With
`--dry-run` it prints the addresses and installs nothing:

```sh
uv run udlex install --dry-run rus
uv add "udlex-dict-rus @ https://github.com/gulldan/udlex/releases/download/v1.2.1/udlex_dict_rus-1.2.1-py3-none-any.whl"
```

Without network access, download the wheels once and give the files to pip or `uv add`.
The `udlex-dict-<iso>-1.2.1-bundle.tar.gz` archives hold the same dictionaries as plain
directories: each unpacks into `bundle/<iso>`, and several can share one `bundle`. The
names of non-commercial dictionaries contain `nc`, as in
`udlex_dict_eng_nc-1.2.1-py3-none-any.whl`.

### Where dictionaries are found

`udlex.load("<iso>")` and the command line read one place, the first that applies:

1. the directory in `UDLEX_BUNDLE`, if set;
2. the installed dictionary wheels, if any;
3. `./bundle`.

`udlex.load(directory, "<iso>")` and `udlex --bundle directory` open one directory and
skip the search. `udlex.bundle_paths()` shows what will be searched. When a language is
missing, the error names the places it looked.

Load dictionaries only from sources you trust, and keep their directories writable only
by the accounts that manage them.

## Python

```py
import udlex

lexicon = udlex.load("rus")
print(lexicon.lemmatize(["Мама", "мыла", "раму"]))
# ['мама', 'мыть', 'рама']

for info in lexicon.lemmatize(["мыла", "гуглояндексами"], info=True):
    print(info.lemma, info.source, info.source.is_known())
```

### Opening a dictionary

| Call | Does |
| --- | --- |
| `udlex.load("rus")` | Find an installed language by ISO 639-3 code (or by the `name` of a lexicon you built) and open it. |
| `udlex.load(directory, "rus")` | Open a language from one bundle directory. |
| `udlex.Lexicon(path)` | Open one lexicon directory directly. |
| `udlex.supported_languages(bundle=None)` | `Language` records (code, name, variant, `selection_accuracy`, entries) without opening any table. |
| `udlex.bundle_paths()`, `udlex.bundle_path(iso)` | Where installed dictionaries are, and which directory holds a language. |

Options of `load`:

- `use_rules=True`: guess unknown words, if the package has learned to
  (variant `full` or `rules`). `False` returns such words unchanged.
- `use_external=True`: consult the merged dictionary table for forms the
  treebank tables do not cover.
- `user_bundle=None`: a [user dictionary](user-dictionary.md) root; defaults to
  `UDLEX_USER_BUNDLE`.

Other keyword arguments (`udlex.Probes`) switch single lookup stages off for
ablations; production code does not need them.

`load` raises `ValueError` when no installed dictionary has the language,
`FileNotFoundError` for a missing directory and `OSError` when a lexicon
cannot be opened or was written by an incompatible version.

### Lemmatizing

| Method | Input | Returns |
| --- | --- | --- |
| `lemmatize(tokens, *, sentence_initial=None, info=False, context=None)` | one or more sentences as a token list | a lemma per token |
| `lemmatize_many(sentences, *, info=False, context=None)` | a list of token lists | a list of lemma lists; from 128 tokens on, the GIL is released during lookups |
| `lemma(token, *, sentence_initial=False, info=False)` | one token | its lemma |
| `knows(token)` | one token | whether a table (not a rule) answers it |
| `lemma_span(mention, start=0, end=None, *, separators=None)` | an entity mention as text or tokens | its canonical form |

Shared arguments:

- `sentence_initial`: a bool per token for `lemmatize`, one bool for `lemma`. It tells
  a capitalised ordinary word from a name, so it only changes capitalised tokens.
  Without it, the first token of the call is sentence-initial. When one call holds
  several sentences, mark where each begins, or use `lemmatize_many`.
- `info=True`: return `LemmaInfo(lemma, source)` instead of strings, with the
  same lookups.
- `protected` and `entities` (per-token masks for `lemmatize`; `protected`
  and `entity` flags for `lemma`): return a token unchanged, or look it up only
  in the entity table.
- `context`: the words beside it, two on each side at most, choose between the
  lemmas of an ambiguous form where the dictionary has learned it, as the packages
  from 1.1.0 on have. `context=False` gives every token the lemma it has by itself, as
  `lemma` does.
- `upos` on `lemmatize`: a part of speech per token, which then chooses first.

A `str` passed as `tokens` is refused with `TypeError` instead of being read
as characters. A lemma spelled like its token is the same string object.

`lemma_span` is for named-entity mentions found by your own NER: it looks the
whole span up in the user dictionary, then in the entity table. A single word
then falls back to the token chain; a mention of several words comes back
unchanged. That is the usual case: outside Vietnamese, the entity tables of the
released packages hold almost only single words. Stored names have single spaces:
where a line may break inside a mention, pass `mention.split()`.

### Provenance

`LemmaInfo.source` is a `udlex.Source` member; its value is a stable lowercase
string for logs.

| Source | Meaning |
| --- | --- |
| `exact`, `lower`, `exact_lower` | treebank vocabulary, by exact or lowercased key |
| `external`, `external_lower` | the merged dictionary table |
| `entity`, `entity_lower` | the isolated entity table |
| `user`, `user_lower` | a user-dictionary override |
| `context` | treebank vocabulary, chosen by the neighbours or the part of speech |
| `phrase`, `composed` | span patterns, multiword composition |
| `rule` | a guess for an unknown word |
| `identity` | nothing matched; the token is returned |
| `protected` | the caller asked to keep the token |

`Source.is_known()` is true when a stored entry answered;
`Source.is_lemmatized()` is false only for `identity` and `protected`.

A word without a treebank entry is also looked up the way the dictionary may
spell it, when it holds a typographic apostrophe (`’`, `‘`, `ʼ`, `ʻ`) or hyphen,
a soft hyphen or another invisible character, in Persian and Urdu `ي ك` for
`ی ک`, in Romanian `ş ţ` for `ș ț`. `l’` answers as `l'` does, with the same
source. A lemma that comes from another dictionary than the treebank keeps the
apostrophe of the word: `м’яти` gives `м’ята`.

A word that no table holds is asked once more without the stress and other marks
beside its Greek, Cyrillic, Armenian or Hebrew letters, in one script when it
mixes look-alike Latin and Cyrillic letters, with a single accent when it is
Greek, with `у` for a first `ў` (Belarusian after a vowel) and, in Romanian, with
`â` for an inner `î` (as before 1993): `плато́` then answers as `плато` does, with
the same lemma and source. Names, spans of one word and context keys are found in
the same spellings.

### Lexicon metadata

A loaded `Lexicon` reports `name`, `language`, `iso639_3`, `variant`
(which stages the package ships: `full`, `lookup` without suffix rules, `rules`
without the dictionary table, `corpus` without both, `identity` without any),
`accuracy` and `baseline` (test accuracy and copy baseline; `None` in the
released packages, whose scores are in [languages.md](languages.md)),
`generation` and `format_version`, and, with a user dictionary,
`has_user_dictionary` and `user_entries`.

### Threads and memory

Opening a dictionary is the slow step: do it once and share the `Lexicon`. It never
changes, and threads do not wait for each other in it, only for the GIL where Python has
one. It cannot be pickled: a worker process of `multiprocessing` or joblib loads its own.
The files of a dictionary are in memory once for all processes that use it. Installing
another version meanwhile is safe; writing into the files of a loaded one, or truncating
them, can crash the process.

A lexicon also remembers the words that it has answered last, 32,768 at most, so that a
word that returns costs a look or two; no answer depends on it. That takes some 30 kB
after a short text and grows to about 2 MB after a long one. A thread that asks while
another one does gets such a memory of its own, up to 32 in all: eight busy threads can
take 17 MB. The Python package also keeps the strings of up to 16,384 lemmas. All of
this goes with the lexicon.

In CPython 3.11 to 3.15 with a GIL on 64-bit machines, the Python package reads the
items of a `list` and the letters of a `str` where they lie in memory, after a check
that this version lays them out as expected. In every other Python it asks the stable
ABI for them, which gives the same answers, takes longer and leaves a copy in UTF-8 in
every token that is not ASCII.

### Building

`udlex.build_lexicon(destination, train=..., dev=..., test=..., paradigms=..., name=..., language=..., iso639_3=...)`
builds and publishes one lexicon; see [building dictionaries](building-dictionaries.md).
`udlex.compile_bundle` and `udlex.prune_bundle` recompile or strip retained
build sources of a local lexicon.

### Environment

| Variable | Effect |
| --- | --- |
| `UDLEX_BUNDLE` | Use this bundle directory instead of the installed wheels. |
| `UDLEX_USER_BUNDLE` | Default user-dictionary root for `load` and the command line. |
| `UDLEX_DICTIONARIES` | Base URL or local directory `udlex install` takes the wheels from (default: the v1.2.1 release). |

An empty variable counts as unset.

## Command line

`udlex [--bundle DIR] [--user-bundle DIR] [--no-user] COMMAND`. Run
`udlex COMMAND --help` for every option and `udlex --version` for the version.

| Command | Does |
| --- | --- |
| `install ISO...` | Install dictionary wheels from the v1.2.1 release with `uv pip` bound to this interpreter, or its pip when uv is absent or the environment is not writable (on Windows, whenever it has pip); in a uv project, print the `uv add` command that keeps them. `--dry-run` prints the wheel locations. |
| `languages [PATTERN]` | List dictionaries with accuracy, copy baseline, entries and variant. |
| `lemma ISO [TOKEN...]` | Print one lemma per token; reads standard input, one token per line, when no token is given; a blank line stays blank (with `--json` an object of the empty token) and ends a sentence. `-q` drops the header, `--lookup-only` disables guesses, `--with-info`/`--json` add the source, `--entity`/`--protected` as in Python. |
| `user-dict ...` | Manage [overrides](user-dictionary.md): `init`, `set`, `remove`, `import`, `list`, `history`, `rollback`, `status`, `verify`. |
| `verify` | Open every lexicon of a bundle and report failures. |
| `compile [ISO...]` | Compile retained source tables of a local bundle; `--prune` deletes them afterwards. |

Put options before the language or after the tokens, not between tokens. Input
and output are UTF-8 in every locale; `PYTHONIOENCODING` overrides that.

## Rust

For a stream of tokenised sentences use `Lexicon::lemmatize_many` or
`LayeredLexicon::lemmatize_many`. Each input sentence is an iterator of
borrowed words. The result yields one vector of lemmas per sentence, in
order, including an empty vector for an empty sentence.

```rust
let rows = [["Из", "стали"], ["Они", "стали"]];
for lemmas in lexicon.lemmatize_many(rows) {
    println!("{}", lemmas.join(" "));
}
```

The iterator looks ahead to group about 512 tokens. It finishes the last
sentence in each group even when that sentence alone exceeds 512 tokens.
Neighbours stop at each sentence boundary. If a caller needs an immediate
answer, pass one sentence to `lexicon.lemmatize(&tokens)`.

The [sentences example](../rust/examples/sentences.rs) reads one sentence per
line, with tokens separated by tabs. It writes the lemmas in the same layout
and holds at most 1,024 lines of input at once.

```sh
cargo run --release --manifest-path rust/Cargo.toml --example sentences -- bundle/rus < sentences.tsv
```

## C API

The C library reads the same dictionaries without Python. The
[latest release](https://github.com/gulldan/udlex/releases/latest) has it prebuilt for
Linux (glibc 2.28 or later) and macOS, with the header, as
`udlex-native-<version>-<platform>.tar.gz`. Or build it with Rust and Cargo:

```sh
cargo build --locked --release --manifest-path rust/Cargo.toml -p udlex-capi
```

Include [`rust/capi/include/udlex.h`](../rust/capi/include/udlex.h) and link
`libudlex_capi`. The program looks for the shared library in the `-rpath`
directory:

```sh
cc app.c -I rust/capi/include -L rust/target/release -ludlex_capi \
  -Wl,-rpath,"$PWD/rust/target/release"
```

All strings are UTF-8 byte ranges with explicit lengths, without terminators.

| Function | Does |
| --- | --- |
| `udlex_native_load(bundle, len, language, len, use_rules, &out)` | Open a language in a bundle directory. |
| `udlex_native_open(path, len, &out)` | Open one lexicon directory. |
| `udlex_native_open_error(out, cap, &out_len)` | Write why the last `OPEN_FAILED` of this thread happened. |
| `udlex_native_lemma(lexicon, token, len, sentence_initial, out, cap, &out_len)` | Write the lemma of one token into `out`. |
| `udlex_native_close(lexicon)` | Close a handle; `NULL` is allowed. |
| `udlex_native_version()` | Static version string. |

Return codes: `UDLEX_NATIVE_OK` (0); `UDLEX_NATIVE_MORE_SPACE` (1), with
`out_len` set to the capacity needed and `out` untouched; and negative errors
`INVALID_ARGUMENT`, `INVALID_UTF8`, `OPEN_FAILED`, `PANIC`. A handle may be read
from several threads at once, each with its own buffer; keep the dictionary
files unchanged until every handle is closed.

```c
#include <stdio.h>
#include <string.h>

#include "udlex.h"

int main(void) {
  udlex_native_lexicon *lexicon = NULL;
  const char *bundle = "bundle", *language = "eng", *token = "mice";
  if (udlex_native_load((const uint8_t *)bundle, strlen(bundle),
                        (const uint8_t *)language, strlen(language), 1,
                        &lexicon) != UDLEX_NATIVE_OK)
    return 1;
  uint8_t lemma[256];
  size_t length = 0;
  if (udlex_native_lemma(lexicon, (const uint8_t *)token, strlen(token), 1,
                         lemma, sizeof lemma, &length) == UDLEX_NATIVE_OK)
    printf("%.*s\n", (int)length, (const char *)lemma);
  udlex_native_close(lexicon);
  return 0;
}
```

For a lemma longer than the buffer, the call returns `UDLEX_NATIVE_MORE_SPACE`;
allocate `length` bytes and call again. The C library has no user-dictionary or
span functions.
