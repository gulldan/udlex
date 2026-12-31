# Contributing

Bug reports, fixes and new dictionary sources are welcome. Open an issue first
for anything larger than a fix, so we can agree on the approach. Report
security problems privately, as described in [SECURITY.md](SECURITY.md).

By contributing you agree that your code is released under the
[MIT license](LICENSE). Dictionary data keeps the license of its source; see
[DICTIONARY_LICENSES.md](DICTIONARY_LICENSES.md).

## Setup

You need [uv](https://docs.astral.sh/uv/) and the Rust toolchain pinned in
`rust-toolchain.toml` (rustup installs it on first use).

```sh
git clone https://github.com/gulldan/udlex
cd udlex
uv run --frozen pytest -q     # builds the extension with maturin, then tests
```

After changing Rust code, rebuild the extension with
`uv run --frozen maturin develop --release` before running Python tests.

## Checks

Run what CI runs before you open a pull request:

```sh
uv run --frozen ruff check
uv run --frozen ruff format --check
uv run --frozen ty check src/udlex tests
uv run --frozen pytest -q
cargo fmt --manifest-path rust/Cargo.toml --all --check
cargo clippy --locked --manifest-path rust/Cargo.toml --workspace --all-targets \
  --features udlex-rs/train,udlex-rs/user-dictionary-write -- -D warnings
cargo test --locked --manifest-path rust/Cargo.toml --workspace \
  --features udlex-rs/train,udlex-rs/user-dictionary-write
```

CI also checks that the generated pages and numbers are current, executes the
single ```` ```python ```` block in `docs/building-dictionaries.md` and builds the C
smoke test against the dictionary it creates. Keep exactly one such block there;
other examples use ```` ```py ````.

Changes to the table formats or to `unsafe` code also run the
[Kani](https://model-checking.github.io/kani/) proofs in the `proofs.rs` files.
Each one names the inputs it covers. They are not part of CI: the full run takes
about three minutes and up to 6 GB of memory for one job.

```sh
cargo install --locked kani-verifier --version 0.68.0 && cargo kani setup
cd rust && cargo kani -Z stubbing -j 4 --output-format terse
```

## Documentation

- [`docs/languages.md`](docs/languages.md) and
  [`DICTIONARY_LICENSES.md`](DICTIONARY_LICENSES.md) are generated from the
  catalog. Edit [`dictionaries/pages.py`](dictionaries/pages.py), not the
  pages, and run `uv run --frozen python dictionaries/pages.py`;
  `--check` fails when a page is stale.
- Numbers about accuracy and speed come from committed receipts:
  [`dictionaries/catalog`](dictionaries/catalog) and
  [`benchmarks/generated/numbers.tex`](benchmarks/generated/numbers.tex).
  Do not type new numbers by hand.
- `README.<language>.md` translate `README.md`; update them in the same change.
  `tests/test_readme.py` compares their sections, links and numbers, and checks the
  facts of the README against the catalog.
- PyPI shows `README.md` and crates.io shows `rust/README.md`, both as they were at
  the release: a correction reaches them only with the next version.

## Dictionaries

Dictionary packages are built by the pipeline in
[`dictionaries/`](dictionaries/README.md), never by hand. A new source needs a
license that allows redistribution (copyleft and unclear licenses are
excluded by [`policy.json`](dictionaries/policy.json)), a pinned URL and
SHA-256 in [`sources.json`](dictionaries/sources.json), and a rebuild whose
`evaluation.json` shows what it changes. Every input is used under the rules in
[Data use](dictionaries/README.md#data-use): test splits are read only by the
evaluation.

## Pull requests

Keep a change to one topic, with tests for new behaviour. Write commit
messages in the imperative ("Add ...", "Fix ..."), and add a line to
[CHANGELOG.md](CHANGELOG.md) for anything a user would notice.

## Releases

The packages for Python, Rust, C and Go carry one version number. A release goes out
in this order, each step after the one before it has succeeded:

1. Set the version in `rust/Cargo.toml`, `rust/capi/Cargo.toml` and `CITATION.cff`,
   and describe the change in `CHANGELOG.md`. `DICTIONARY_VERSION` in
   `src/udlex/_cli_commands.py` changes only with new dictionaries.
2. Tag `vX.Y.Z` on `main`. `release.yml` builds the wheels and C libraries and drafts
   the GitHub release. Add the dictionaries, if they are new, and publish it.
3. Run `pypi.yml` and `crates.yml` for the tag.
4. In [udlex-go](https://github.com/gulldan/udlex-go), set the same version for the
   module and for its `udlex-rs` dependency, rebuild the libraries and tag it.
