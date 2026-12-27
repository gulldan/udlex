# Changelog

The engine (`udlex` on PyPI) and the dictionary packages are versioned
together; a dictionary package declares the engine versions it works with.

## [Unreleased]

### After upgrading

- The dictionary packages of 1.0 and 1.1 go on working. Those of 1.1 are faster, those
  of 1.0 on words that return.
- A dictionary that this version builds or compiles needs this version or a later
  one. Earlier versions refuse it or say that there is no dictionary for the language.
  Upgrading udlex helps in both cases.
- `udlex compile` writes the lookup tables of your own dictionaries, built with an
  earlier version, in the smaller form. What they have learned from a treebank gets
  smaller and quicker only when you build them again.
- Building udlex from source needs Rust 1.101 or newer; until now it was 1.89. The
  ready packages need no Rust.

### Added

- Rust callers can pass a stream of tokenised sentences to
  [`lemmatize_many`](docs/api.md#rust) on a base or layered lexicon.
  Each sentence keeps its own context and gets one list of answers.

### Changed: size

- Large dictionaries built with this version are several times smaller on disk, in
  memory and to download, and the packing changes no answer. Their words share every
  equal ending, and the guesser keeps what it has learned in fewer bytes. A small
  dictionary can grow, most often because its guesser is larger.
- They open several times faster, too: the words of their largest table are not read
  through any more. Checksums still guard every file, and a table that is wrong in
  spite of them gives wrong lemmas, never a crash.

### Changed: answers

- A dictionary built with this version guesses better at the lemmas of words that it
  does not know. It writes them letter by letter, as the words of the treebank teach
  it, and then asks the dictionaries which of the likely ones they know.
- A dictionary built with this version chooses better between the lemmas of an
  ambiguous word: it also knows the usual part of speech of the two words on each
  side, and learns from its mistakes how much each of them says. The parts of speech
  are in a new file, `usual_tags.bin`.
- The guesser for unknown words and the choice by neighbours ship unless the
  development text shows that they do harm. Until now they had to make the answers
  better there, which a short text cannot show. A corpus of fewer than 50 different
  pairs of a word and its lemma teaches no guesser any more.
- More tokens get the right lemma that way, averaged over the development texts of 93
  languages, which the dictionaries had not seen.

### Changed: speed

- A loaded dictionary remembers the words that it has answered last, so that a word
  that returns costs a look or two: in a list or alone, with `info=True`, with a user
  dictionary and through the C interface. No answer depends on it. Threads that ask
  at the same time have such a memory each, which takes about 2 MB after a long text;
  see [threads and memory](docs/api.md#threads-and-memory).
- A guess for a word outside the dictionaries takes fewer steps, and the words of a
  list are looked up together, so that their waits for memory overlap. On Linux 5.14
  and later a dictionary built with this version is in memory once it is open.
- The words beside an ambiguous one choose its lemma in less time with dictionaries
  built by this version, and fewer words need a choice. Dictionaries of earlier
  versions keep the slower way.
- The Python package makes the string of a lemma that returns only once, and no longer
  leaves a copy in UTF-8 in every token that is not ASCII.

### Fixed: dictionaries

- A few words of a German treebank have a search pattern for a lemma, such as
  `"^[a-zäöü].+los$`. Dictionaries no longer learn from them, and accuracy is no longer
  measured on them: the German texts for that are 49 tokens smaller.

## [1.1.1] - 2026-12-24

### Changed: speed

- A text that udlex has not seen yet takes 0.88 of the time of 1.1.0 from Rust and
  0.91 from Python, one that it has 0.93 and 0.96: a word outside the dictionaries
  is guessed without weighing the lemmas that cannot win. Every answer and every
  dictionary file stays the same.

### Fixed: documentation

- The README said that simplemma takes 8.7 µs a word on the first pass over a text.
  That included loading its dictionary; without it the pass takes 0.75 µs a word.

### Dictionaries

- Unchanged: the packages of the v1.1.0 release work with 1.1.1, and `udlex install`
  still takes them from there.

## [1.1.0] - 2026-12-23

All 224 dictionary packages are built again. 27 of the 1.0.0 packages returned
every word unchanged, and 49 more came without their dictionaries.

### After upgrading

- `lemmatize` and `lemmatize_many` look at the words beside an ambiguous one with
  the new packages. Where every form must have one lemma, for example for the keys
  of a search index, pass `context=False` or call `lemma`.
- Install your languages again, for example `udlex install eng`: a new engine
  goes on using the 1.0.0 packages until you do. They still work.
- A dictionary that you built without a `dev` split may return every word
  unchanged; `udlex languages` then shows the mode `identity`. Build it again.
- Earlier versions left files that only the account that built them can read. If
  a service under another account loads such a bundle, run
  `chmod -R a+rX my-bundle` once.
- A C program that uses a library you built yourself needs `-Wl,-rpath` the next
  time you link it.

### Fixed: answers

- `lemma_span` looks a whole mention up in your user dictionary before the
  entity table and returns the lemma as you wrote it. `entity=True` and
  `entities=` still ask only the entity table.
- Overrides set for `ara` or `fas` take effect with the `arb` and `pes`
  dictionaries that `load` opens for these codes, also those set earlier. If a
  bundle has overrides for both codes, only those of `arb` and `pes` count.
- `lemma_span` gives a one-word mention in decomposed Unicode (NFD) the same
  capitals as the composed one.
- `lemma_span` raises `ValueError` also for a mention given as tokens that opens
  or closes with whitespace; it was guessed or came back unchanged.
- `Lexicon(path, use_external=False)` no longer looks capitalized words up in
  the external dictionary; `load()` already did not.
- With `use_entities_lower=True` a name typed in lowercase is found too; before,
  only its capitalized forms were.
- A lemma made by a suffix rule or a phrase pattern is always composed (NFC).
- `lemma_span` raises `ValueError` for a negative bound, as documented; it
  raised `OverflowError`.
- A word or a name is found also when it is typed with another apostrophe, a
  non-breaking or soft hyphen, an invisible character such as a direction mark,
  the look-alike letters of another keyboard (Persian, Urdu, Romanian, mixed
  Latin and Cyrillic), a stress mark or the spelling of before a reform.
- A lowercase word gets no capital from a treebank that has it only in capitals
  or at the start of a sentence: `migración` was answered with `Migración`.
- `lemma_span` keeps the capitals of every part of a hyphenated name: the lemma
  of `Юго-Восточной` is `Юго-Восточный`.

### Fixed: loading and verifying

- Languages load in a virtual environment on RHEL 9, Rocky Linux, AlmaLinux,
  CentOS Stream, Amazon Linux 2023 and openSUSE Tumbleweed. Each was refused as
  a duplicate, because `lib64` and `lib` are the same folder there.
- A language loads when the same dictionary is installed twice, for example for
  everybody and for one user, also when the first of them is damaged.
  `udlex install` could cause that, and then no installed language loaded.
- An installed language loads while the package of another one is being
  installed, or after that was interrupted.
- A dictionary loads while another program makes or removes hard links to its
  files, as uv does when it installs the same package a second time.
- Loading, `verify`, `lemma` and `compile` no longer fail when another process
  replaces the dictionary or edits the user dictionary at that moment, or when a
  signal interrupts a read.
- Entity and span queries keep working after an upgrade has replaced the files
  of a loaded dictionary.
- A damaged entity table is reported by loading and by `udlex verify`, not only
  by the first entity query.
- When a dictionary that you built does not open, `udlex.load` gives the reason.
  Mostly it said that the language is not available.
- The current directory can be opened as a dictionary: `udlex.Lexicon(".")`.
- Hidden files that macOS adds (`._*`, `.DS_Store`) no longer make a dictionary
  or a user bundle unreadable.
- `./bundle` is read again after pip has removed the last dictionary package;
  the empty folder that pip leaves counted as an installed dictionary.
- In a process with several interpreters, as mod_wsgi and uWSGI have,
  `info.source is udlex.Source.EXACT` and the like hold in each of them.
- A second interpreter in a process with a free-threaded Python gets an
  `ImportError` for udlex; it could crash the process.
- A malformed `.map` or `.inline` table with valid checksums is refused. Opening
  or the first lookup could panic, or answer words that it does not list.
- `udlex verify` no longer reports an intact dictionary as broken when a lemma
  holds U+2028 or a similar character, and it goes on to the next dictionary
  after every kind of damaged metadata.
- A dictionary that is laid out as symbolic links opens, as the cache of
  huggingface_hub, `uv --link-mode symlink`, Bazel and Nix do it. The checksums
  are checked as before, and nothing is written through a link.

### Fixed: user dictionaries

- When the file `current` of a user dictionary is lost, an edit is refused; it
  started from nothing and dropped every earlier override.
- A language loads with a user bundle in which its first edit still runs,
  changed nothing, failed or was killed. Loading and `user-dict verify` failed.
- An edit that is active is never reported as failed.
- `set`, `import` and `remove` ignore spaces around the form and the lemma. They
  were stored, and the override did not apply; `remove` finds such ones too.
- On Windows two edits at the same moment no longer fail with "writer lock must
  be one stable regular file".
- On Windows an edit or a build no longer fails with "Access is denied" while
  another process loads the dictionary.
- `history` and `verify` no longer fail while somebody edits the same bundle,
  and `history` lists no edit that failed.
- `user-dict status` no longer calls a lowercase override redundant when it
  changes the answer for a capitalized form.
- A process forked during an edit or a build no longer blocks later ones until
  it exits.
- `import` reads files with Windows line endings.
- A form of tens of thousands of letters no longer crashes the process.
- User dictionaries can be created on exFAT and FAT disks under macOS.
- `user-dict verify` ignores hidden files and names any other stray file.

### Fixed: building

- A dictionary built without a `dev` split keeps every word it was given. With
  256 or more different words in the text or table, the build often produced a
  dictionary that returned every word unchanged. `Outcome.selected_on` is `None`
  for such builds.
- `proper_noun_threshold` works also for a training text with fewer than 256
  different words.
- A training text with line breaks or tabs as tokens, as spaCy writes them, can
  be used, and so can one in which several very long tokens share a lemma.
- A byte order mark at the start of a table or an import is no longer part of
  the first word, and a training text that starts with one is not refused.
- Spaces around the cells of a table are ignored, and a row that has an empty
  cell or only spaces is skipped. Such a row stopped the build.
- An empty lemma in a training text counts as missing; it came back as an empty
  answer.
- The umask decides who may read the files of a build or an edit, as for any
  other new file.
- Building, compiling and editing work on network shares and on shared folders
  of virtual machines that cannot flush a directory.
- A wrong name or language code is refused before the work. A name that differs
  from the directory was accepted, and the result did not open.
- A build into a folder of unpacked release archives is refused. It succeeded,
  but then the new dictionary, or every one in that folder, did not load.
- Building a dictionary again replaces damaged or missing files; it failed or
  kept them.
- What a killed or failed build or edit leaves is deleted by the next one.
- A first build that fails no longer breaks `udlex verify` for the whole bundle,
  and a build that is active is never reported as failed.
- `udlex compile --prune` and `prune_bundle` really delete the source tables,
  also those of earlier builds. Their lookup tables stay, because running
  programs may still open them.
- `compile_bundle` and `prune_bundle` create nothing where there is no
  dictionary, and `udlex compile` passes over such directories.
- A build keeps its temporary files beside the dictionary; a large one filled
  the system's directory for them.
- A symbolic link beside `current` no longer makes a finished build fail.
- With `use_entities_lower=True` a name that has several lemmas comes back
  unchanged in every casing; `KYIVA` could become `Kyiva`.
- The accuracy reported for a dictionary built with `token_case="surface"` is
  that of the dictionary, not of one without the option.
- A word that no table can hold is reported with its file and line.
- A build that meets a running one says so instead of "operation would block".
- The errors for a wrong option, a wrong variant (it was in Russian) and a wrong
  third column of an entity table name all accepted values.
- A build with a `dev` split keeps the words of its tables and its text unless
  `dev` proves that answers are better without them; four of five small tables
  were dropped. Suffix rules ship as soon as they gain on `dev`.

### Fixed: command line

- `udlex` reads and writes UTF-8 in every locale. On Windows with Python 3.14 or
  older, piped words with non-ASCII letters came back unchanged or damaged, or
  ended the command with an error. `PYTHONIOENCODING` still wins.
- A byte order mark at the start of the input no longer hides the first word.
- `udlex install` replaces an installed dictionary that is damaged; it reported
  success and left it as it was.
- `udlex install` leaves the work to pip where uv may not write, and on Windows
  wherever there is a pip.
- `udlex install` asks no package index for udlex itself: a local folder or a
  mirror is enough without network. The folder may be relative with a space in
  its name.
- `udlex languages` without any dictionary and a failed `udlex install` name the
  page that lists all languages.
- A mistyped `--user-bundle` or a damaged table is no longer reported as "built
  but not compiled".
- An empty `UDLEX_USER_BUNDLE` counts as unset; it meant the working directory.
- A percent sign in `UDLEX_BUNDLE` no longer breaks `udlex --help` and, with
  Python 3.14 or newer, every command.
- `udlex ... | head` ends without an error message, Ctrl-C without a traceback.
- `udlex lemma` answers a blank input line with a blank line, so that input and
  output stay side by side; the word after it starts a sentence. With `--json`
  it is an object of the empty token.

### Fixed: C library and Rust crate

- A C program finds a library that you built yourself by its file name. On
  macOS, and on Linux when it was linked by the path of the library, it looked
  only in Cargo's target directory. Link with `-Wl,-rpath` as in `docs/api.md`.
- The link line for the shared library in `LINKING.txt` of the C archives gives
  a program that starts.
- udlex-rs accepts any libc 0.2 instead of exactly 0.2.191.
- udlex-rs contains the text of its license.

### Added

- An ambiguous form gets the lemma that fits the words beside it: *left* is
  *leave* in *he left early* and *left* in *on the left side*. `lemmatize`,
  `lemmatize_many` and `udlex lemma` do it by default where the package has
  learned it; the source is then `context`.
- Unknown words are guessed by a small learned model instead of by the longest
  suffix alone. It weighs the endings and the beginnings of the word, its
  capitals, the lemmas that the treebank and the dictionaries know, and the
  answer of the dictionaries, which it may correct. It is no neural network, and
  the answers are the same on every machine.
- `build_lexicon(guesser=True)` learns that model, and `context_keys=True` now
  also learns the choice by neighbours. With `dev`, each ships only if it helps.
- `udlex.Lexicon` and `build_lexicon` take `pathlib` paths.
- `copy.copy` and `copy.deepcopy` of a lexicon return the lexicon itself, so
  scikit-learn can cross-validate with one in a single process (`n_jobs=1`).
- `udlex install` says on standard error which of the chosen packages are for
  non-commercial use only.
- `udlex --version`.
- `udlex_native_open_error` tells a C program why a dictionary did not open.
- Published wheels and C archives contain the license texts of the Rust crates
  compiled into them.
- The language table lists the download size of every dictionary. The README
  shows how to use udlex from Rust.

### Changed: speed

Geometric means against 1.0.1 over the 169 released languages with a test text,
on one core of a Ryzen 9 7950X.

- Looking words up takes 0.85 of the time one call at a time and 0.72 in batches
  of 256; from Python, `Lexicon.lemmatize` takes 0.73 for batches of 256 and
  `lemmatize_many` 0.78. Languages outside the Latin, Greek and Cyrillic scripts
  mostly gain more. Uzbek and Ancient Hebrew take 1.4 times as long, because
  many of their words are looked up in other spellings too.
- With a user dictionary that has only exact overrides, lookups take 0.63 of the
  time one call at a time and 0.54 in batches.
- Opening a dictionary takes 0.82 of the time and far less memory: a Python
  process needs 50 MB instead of 351 for Russian and 0.58 GB instead of 3.3 GB
  for all 169, plus the parts that lookups read.
- Loading a language by its code no longer slows down with the number of
  installed dictionaries: with all 169 installed, `udlex.load("fao")` takes
  0.2 ms instead of 6.
- Threads that look up short sentences disturb each other less: with the English
  dictionary and 16 tokens per call, four threads reach 21.3 instead of 6.9
  million tokens a second.
- `lemmatize(tokens, info=True)` for 256 tokens and reading every lemma takes
  0.68 of the time. `LemmaInfo.lemma` is the same string object at every read.
- Adding a word to a user dictionary of 100,000 rows takes 0.53 of the processor
  time, and compiling a dictionary 0.69 of the time.
- On Python 3.15 `import udlex` takes 19 ms instead of 30.
- `udlex user-dict` no longer reads the whole history after an edit.
- NumPy arrays and columns of pandas and polars are taken as a whole and not one
  element after another: a column of pandas strings is answered 4.3 times as
  fast, one of Python strings 1.7 times, a NumPy array of text twice and a
  polars column 1.3 times (medians).
- A long call of `lemmatize` or `lemmatize_many` needs about half of the memory
  and lets other threads run several times. Beside a thread that computes in
  Python it takes about a fifth longer for that.
- `udlex lemma` needs about 40 % of the instructions for words from a pipe or a
  file.

### Changed: dictionaries

- On the official test texts of 103 languages the average accuracy rises from
  89.85 % to 92.35 %, and on the 109 languages scored in two halves from
  73.87 % to 82.31 %. 195 languages get better answers and 9 worse ones: Latgalian
  loses 3.5 points, Macedonian 3.1, Guarani 2.1 and Livvi 1.4, all on test texts
  of 170 to 1,500 words, the others less than 0.3.
- On the languages that both cover, udlex is now ahead of Stanza by 0.5 points,
  and on the median language level with UDPipe 2; both were ahead of 1.0.0.
- These 25 packages returned every word unchanged and answer now: abq ajp aqz bgs
  brh ckb dta fao fsl guj gwi hac hit mnc mon myu nep ori qti sce sin tha tir xal
  yrk. Those of Tangut and Wu (txg, wuu) still return the words of their test
  texts, whose lemmas are the words themselves.
- These 49 packages came without their dictionaries and hold them now: abk akk aln
  apu arh arr axm azz bam bho bor ceb che cop cpg ctn cux dar eme ess gld gub gun
  hau hbo kas lzh lzz mal nds nhi oge orv ota pay pcm peh pka ruc san say sdh tpn
  ude usp xav xnr yor yue. Vietnamese comes without its own, because its
  development text is answered better so.
- 211 packages guess unknown words instead of 131, now also those of English,
  German, French, Spanish and Russian: 189 with the learned model, 22 with suffix
  rules. 161 packages choose by the neighbours.
- The learned models take time. With the new packages, a text that udlex has not
  seen takes 2.3 times as long as with 1.0.1 and its packages, and more than five
  times in a few languages with many unknown words, such as Ancient Hebrew. udlex
  keeps the last guesses of a language, in a few megabytes at most: a text seen
  before takes 1.2 times as long, and one word at a time as long as with 1.0.1
  (geometric means over 212 languages, from Python in batches of 256).
- The suffix rules guess better too: a rare suffix follows the next shorter one, a
  guess that is a known lemma goes before a likelier one, and unknown names and
  acronyms keep their capitals more often (Estonian ETF, not Etf).
- A word that the training text uses as a lemma is answered with itself, unless
  the text gives that form another lemma.
- Versions 1.0.0 and 1.0.1 open the new packages too, but reach 90.86 % on the
  103 languages: they use only the first rule of a suffix.
- A word table on its own teaches only suffix rules that lead to a lemma of a
  table; all other words come back unchanged. Pass a training text to get more.
- In the pipeline for the packages
  - the training text breaks ties between the lemmas of a source;
  - names keep their capitals where that helps on the development text;
  - soft hyphens, direction marks and the like are dropped, and so are stress
    marks that a treebank writes only by chance, as in Ukrainian and Russian;
  - Sanskrit and Gothic get the rows of Wiktionary also in the script of their
    treebanks, and Serbian and Sanskrit hold every word in both of their
    scripts;
  - packages with a treebank know the parts of speech, so `upos=` changes
    answers;
  - Northern Sami, Kurmanji, Buryat and Tundra Nenets get all of their entries
    of Wiktionary;
  - Slovenian takes only the spellings of Sloleks and not its transcriptions.

### Changed

- `build_lexicon` raises `OSError` when the training text, a word table or an
  entity table does not exist, instead of building without it. `dev` and `test`
  may still be missing.
- The error for a language that is not installed names `udlex install` and asks
  for an ISO 639-3 code.
- The user dictionary names both words when it refuses a pair in different
  scripts.
- In Rust, `Lexicon::ensure_entities` never fails: opening checks that table.
- Linux wheels and the C library need glibc 2.28 and no longer 2.34, so RHEL 8
  can use them.
- The documentation says what a reader of the format does with a suffix rule
  that leaves no word.
- Kani proofs cover the unchecked reads of the table formats; see
  `CONTRIBUTING.md`.
- Wheels and the C library are built with serde_json 1.0.157 and serde 1.0.230;
  the older serde_json had advisories that did not affect udlex.

### Removed

- Reading a bundle no longer moves or deletes files in it. It completed or undid
  installations that versions before 1.0.0 had left unfinished; none of them was
  published.

## [1.0.1] - 2026-11-22

### Fixed

- Windows: building a lexicon, `udlex compile` and every user-dictionary write
  failed with "Access is denied". Reading dictionaries was not affected.

### Changed

- CI builds the fourteen release wheels on every platform, tests on Windows,
  and publishes to PyPI and crates.io from a release.

### Dictionaries

- Unchanged: the 1.0.0 packages of the v1.0.0 release work with 1.0.1, and
  `udlex install` still takes them from there.

## [1.0.0] - 2026-11-22

First public release.

### Engine

- Rust core that lemmatizes a token from memory-mapped compiled tables: the
  treebank vocabulary, a merged dictionary table, an isolated entity table and
  suffix rules for unknown words. Loaded lexicons are immutable and safe to
  share across threads.
- Python package (PyO3, stable ABI for CPython 3.11 and newer, plus
  free-threaded builds): `udlex.load`, `Lexicon.lemmatize`, `lemmatize_many`,
  `lemma`, `lemma_span` for entity mentions, and the provenance of every lemma
  (`info=True`, `udlex.Source`).
- Command line: `udlex install`, `languages`, `lemma`, `user-dict`, `verify`,
  `compile`.
- User dictionaries: transactional, audited overrides kept outside the shipped
  packages, with history, rollback and verification.
- C library (`udlex-capi`, header `rust/capi/include/udlex.h`) on the same
  dictionary format, without Python.
- Dictionary format 5.

### Dictionaries

- 224 language packages built from Universal Dependencies 2.19 and pinned open
  dictionaries, published as wheels and archives on the GitHub release, not on
  PyPI. Each package carries a `NOTICE`, the treebank's README and LICENSE,
  and `SOURCES.json` with the license of every source.
- 39 packages are non-commercial (`-nc`) because of their treebank's license.
- Accuracy of every package is in [docs/languages.md](docs/languages.md); the
  build pipeline is in [dictionaries/](dictionaries/README.md).

### Integrations

- Go bindings in the separate repository gulldan/udlex-go.

[1.1.1]: https://github.com/gulldan/udlex/releases/tag/v1.1.1
[1.1.0]: https://github.com/gulldan/udlex/releases/tag/v1.1.0
[1.0.1]: https://github.com/gulldan/udlex/releases/tag/v1.0.1
[1.0.0]: https://github.com/gulldan/udlex/releases/tag/v1.0.0
