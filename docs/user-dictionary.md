# User dictionary

A user dictionary holds your own `form → lemma` overrides. It is checked
before the shipped tables, so it fixes a wrong lemma or adds a missing word
without rebuilding a package.

It lives in its own directory, the *user bundle*, never inside a dictionary
package, so reinstalling or upgrading a package does not touch it. Every change
writes a new immutable generation with an audit receipt (who, why, what
changed) and then switches to it atomically; a failed write leaves the previous
generation active. One user bundle holds any number of languages, each under
the code of its dictionary. `load` takes `ara` for `arb` and `fas` for `pes`, so
each of these pairs shares its overrides.

## Match modes

- `exact` (default): the token must match the form exactly.
- `lower`: the form is stored lowercased and matches any casing of the token.

An exact override answers with source `user`, a lowercase one with
`user_lower`.

The lemma comes back as you wrote it. `lemma_span` looks the whole mention up
here before it asks the shipped tables, so a form may hold spaces
(`New York`). Calls that ask for the entity table alone, `entity=True` and
`entities=`, skip your overrides.

## From Python

```py
import udlex

overrides = udlex.UserDictionary("overrides", "eng")
overrides.init(reason="product names")
overrides.set("udlex", "udlex", reason="keep the name")
overrides.set("Geese", "goose", match="lower", reason="irregular plural")
overrides.set("mice", "mouse", replace=True, reason="fix")

lexicon = udlex.load("eng", user_bundle="overrides")
print(lexicon.lemmatize(["GEESE", "mice"], info=True))
```

Every change takes a non-empty `reason`; `actor` defaults to the local user
name. Adding a form that already has an override fails unless you pass
`replace=True`; spaces around the form and the lemma are ignored.
`remove(form, match=..., reason=...)` deletes one; removing a missing form is a
no-op.

A lemma that differs from its form must be written with letters of the same
scripts: `Гугл → Google`, `1990'da → 1990` and `& → and` are refused with an
`OSError`. Japanese kanji and kana count as one script.

`import_file(path, reason=...)` merges a strict headerless TSV file with one
`form<TAB>lemma<TAB>mode` row per line, where `mode` is `exact` or `lower`;
spaces around a cell are ignored and conflicts need `replace=True`. `entries()`
lists the active overrides, `history()` the receipts, oldest first, and
`rollback(generation, reason=...)` copies an old generation into a new one.
`udlex.verify_user_bundle(path)` authenticates every language and generation in
a user bundle.

Every change stores a full copy of the language's overrides, so give many
changes to one `import_file` instead of calling `set` in a loop. Old copies are
never removed. To free the space, delete directories in
`overrides/eng/.generations` while nobody edits the bundle, but keep the one
that `overrides/eng/current` names; `history()` and `rollback` no longer know
the deleted ones. If `current` itself is lost, say in an interrupted copy, every
command refuses until it names a generation again.

A loaded `Lexicon` keeps the generation it was opened with. Load it again to
see later changes.

## From the shell

Pass the root with `--user-bundle` or set `UDLEX_USER_BUNDLE`.

```sh
export UDLEX_USER_BUNDLE=overrides
udlex user-dict init eng --reason "product names"
udlex user-dict set eng Geese goose --match lower --reason "irregular plural"
udlex user-dict import eng fixes.tsv --reason "review batch 12"
udlex user-dict list eng
udlex user-dict status eng          # what each override changes in the base dictionary
udlex user-dict history eng
udlex user-dict rollback eng <generation> --reason "undo batch 12"
udlex user-dict verify
udlex lemma eng geese               # uses the overrides
udlex --no-user lemma eng geese     # validates them but answers from the base only
```

`status` compares every override with the base dictionary: `new_coverage`
(no base table knows the form), `redundant` (the base already gives the same
lemma), `identity_guard` (the override keeps the form as its own lemma where
the base changes it) and `changed_answer` (any other different lemma). A
`lower` override is compared in lowercase, capitalised and in capitals; the base
lemma shown is the first that differs. Most commands take `--json` for
machine-readable output.

Restrict write access to the user bundle to the accounts that manage it: its
entries take precedence over everything shipped.
