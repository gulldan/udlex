"""Builds small dictionaries with one version of udlex and keeps what it answers.

This puts a folder into ``older.zip``, in place of an earlier one of that name. It holds
what a released version builds, or for the format of the checkout what that does:

    uv run --isolated --no-project --with udlex==1.1.1 python tests/older/make.py 1.1.1
    uv run --frozen python tests/older/make.py format-6

The languages are made up of random syllables. ``fra`` writes accents, compounds and
names and has words with two lemmas. ``lat`` marks the vowels of its words but not
those of its lemmas, and its word table gives some regular words lemmas of their own.
Both are also asked for words without their marks.
"""

import inspect
import json
import random
import sys
import tempfile
import zipfile
from pathlib import Path
from typing import Any

import udlex

LENGTHS = str.maketrans("aeiou", "āēīōū")
UNMARKED = str.maketrans("āēīōūéèêô", "aeioueeeo")
NOUNS = ("", "s", "es", "elle", "elles")
VERBS = ("er", "ons", "ez", "ait", "aient", "é")


def syllables(random_: random.Random, vowels: str) -> str:
    return "".join(
        random_.choice("bcdfgklmnprstv") + random_.choice(vowels)
        for _ in range(random_.choice((1, 2, 2, 3)))
    ) + random_.choice("ltrnp")


def french(random_: random.Random) -> tuple[list[tuple[str, str, str]], str]:
    """Words with their lemmas and tags, and the rows of a word table."""
    nouns = [syllables(random_, "aeiouéèô") for _ in range(120)]
    verbs = [syllables(random_, "aeiouéê") for _ in range(80)]
    words = [(noun + end, noun, "NOUN") for noun in nouns for end in NOUNS]
    words += [(verb + end, verb + "er", "VERB") for verb in verbs for end in VERBS]
    words += [(f"re{verb}ons", f"{verb}er", "VERB") for verb in verbs[:40]]
    words += [
        (f"{one}{other}s", f"{one}_{other}", "NOUN")
        for one, other in zip(nouns[:60], nouns[30:], strict=False)
    ]
    words += [(noun.translate(UNMARKED), noun, "NOUN") for noun in nouns[:70]]
    names = [syllables(random_, "aeiou").title() for _ in range(40)]
    words += [(name + end, name, "PROPN") for name in names for end in ("", "s")]
    table = [f"{form}\t{lemma}" for form, lemma, tag in words[::3] if tag != "PROPN"]
    return words, "\n".join(table) + "\n"


def latin(random_: random.Random) -> tuple[list[tuple[str, str, str]], str]:
    stems = [syllables(random_, "aeiou") for _ in range(150)]
    words = [
        ((stem + end).translate(LENGTHS), stem + "a", "NOUN")
        for stem in stems
        for end in ("a", "am", "arum", "is", "as")
    ]
    table = [f"{form}\t{lemma}" for form, lemma, _ in words[::3]]
    for _ in range(30):
        form = syllables(random_, "aeiou").translate(LENGTHS) + "ārum"
        table.append(f"{form}\t{syllables(random_, 'aeiou')}a")
    return words, "\n".join(table) + "\n"


def sentences(random_: random.Random, words: list[tuple[str, str, str]]) -> list[dict]:
    """The words, among them one that is a noun behind `la` and a verb behind `il`, and
    one whose lemma the ending of the next word tells."""
    rows = []
    for at in range(0, len(words), 4):
        some = words[at : at + 4]
        article, lemma, tag = random_.choice(
            [("la", "porte", "NOUN"), ("la", "porte", "NOUN"), ("il", "porter", "VERB")]
        )
        some += [(article, article, "DET"), ("porte", lemma, tag), (".", ".", "PUNCT")]
        for before, (form, _, _) in reversed(list(enumerate(some[:4]))):
            if form.endswith(("elles", "aient")):
                lemma = "être" if form.endswith("elles") else "suivre"
                some.insert(before, ("suis", lemma, "VERB"))
        forms, lemmas, tags = zip(*some, strict=True)
        forms = (forms[0].capitalize(), *forms[1:])
        rows.append({"tokens": forms, "lemmas": lemmas, "upos": tags})
    return rows


def questions(
    random_: random.Random, words: list[tuple[str, str, str]], table: str
) -> list[str]:
    forms = [form for form, _, _ in words]
    others = [syllables(random_, "aeiouéèāō") + end for end in (*NOUNS, *VERBS) * 6]
    glued = [random_.choice(forms) + random_.choice(forms) for _ in range(60)]
    marked = [form for form in forms if not form.isascii()]
    bare = [form.translate(UNMARKED) for form in random_.sample(marked, 90)]
    asked = [*random_.sample(forms, 90), *others, *glued, *bare]
    asked += [word.upper() for word in random_.sample(asked, 20)]
    asked += [word.title() for word in random_.sample(asked, 20)]
    asked += ["", "3", "ǅes", "ßons", "cafe\u0301s", "l'été", "x" * 90 + "s", "ﬁlles"]
    listed = [row.split("\t")[0] for row in table.splitlines()[-30:]]
    asked += [*listed, *map(str.title, listed)]
    random_.shuffle(asked)
    text = "la porte . Il porte l'été ? porte la il porte porte"
    followed = [
        word
        for ending in ("elles", "aient") * 9
        for word in ("suis", syllables(random_, "aeiou") + ending, ".")
    ]
    return [*asked, *text.split() * 6, *followed]


def build(home: Path, iso: str, words: list[tuple[str, str, str]], table: str) -> None:
    random_ = random.Random(iso)  # noqa: S311 - nothing secret
    random_.shuffle(words)
    train, dev = home / "train.jsonl", home / "dev.jsonl"
    for split, some in ((train, words[::2]), (dev, words[1::8])):
        rows = [json.dumps(row) + "\n" for row in sentences(random_, some)]
        split.write_text("".join(rows), encoding="utf-8")
    tables = home / "words.tsv"
    tables.write_text(table, encoding="utf-8")
    parameters = inspect.signature(udlex.build_lexicon).parameters
    learned: dict[str, Any] = {"context_keys": True, "guesser": True}
    udlex.build_lexicon(
        str(home / "bundle" / iso),
        train=str(train),
        dev=str(dev),
        test=None,
        paradigms=[("words", str(tables), False, False)] if table else [],
        name=iso,
        language=iso,
        iso639_3=iso,
        compound_marker="_",
        **{name: on for name, on in learned.items() if name in parameters},
    )


def main() -> None:
    random_ = random.Random(1)  # noqa: S311 - nothing secret
    with tempfile.TemporaryDirectory() as temporary:
        home = Path(temporary)
        (home / "bundle").mkdir()
        for iso, words, table in (("fra", *french(random_)), ("lat", *latin(random_))):
            build(home, iso, words, table)
            lexicon = udlex.Lexicon(str(home / "bundle" / iso), use_user=False)
            tokens = questions(random_, words, table)
            answers = [
                [token, lexicon.lemma(token), beside.lemma, str(beside.source)]
                for token, beside in zip(
                    tokens, lexicon.lemmatize(tokens, info=True), strict=True
                )
            ]
            kept = json.dumps(answers, ensure_ascii=False, indent=0)
            (home / "bundle" / f"{iso}.json").write_text(kept, encoding="utf-8")
        older, folder = Path(__file__).with_name("older.zip"), f"{sys.argv[1]}/"
        with zipfile.ZipFile(older) as archive:
            others = [at for at in archive.namelist() if not at.startswith(folder)]
            files = {name: archive.read(name) for name in others}
        for path in (home / "bundle").rglob("*"):
            if path.is_file() and path.name != ".write.lock":  # holds a process number
                name = path.relative_to(home / "bundle").as_posix()
                files[folder + name] = path.read_bytes()
        with zipfile.ZipFile(older, "w") as archive:
            for name in sorted(files):
                # Without the time, so that the same dictionaries make the same file.
                archive.writestr(zipfile.ZipInfo(name), files[name], zipfile.ZIP_LZMA)


if __name__ == "__main__":
    main()
