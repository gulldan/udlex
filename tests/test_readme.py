"""The README, its translations and the crate's README state the same true facts."""

import json
import re
import runpy
from pathlib import Path

import pytest

from udlex import _cli_commands

ROOT = Path(__file__).parents[1]
CATALOG = ROOT / "dictionaries" / "catalog"
ENGLISH = (ROOT / "README.md").read_text(encoding="utf-8")
TRANSLATIONS = sorted(ROOT.glob("README.*.md"))


def _shape(text: str) -> dict[str, list[str]]:
    text = text.replace("https://github.com/gulldan/udlex/blob/main/", "")
    rows = [line for line in text.splitlines() if line.startswith("|")]
    return {
        "sections": re.findall(r"^(#+) ", text, re.MULTILINE),
        "links": sorted(set(re.findall(r"\]\(([^)]+)\)", text)) - {"README.md"}),
        "numbers": re.findall(r"\d+(?:\.\d+)?", "\n".join(rows).replace(",", ".")),
        "codes": re.findall(r"`([a-z]{3})`", "\n".join(rows)),
    }


@pytest.mark.parametrize("path", TRANSLATIONS, ids=lambda path: path.name)
def test_a_translation_has_the_same_sections_links_and_numbers(path: Path) -> None:
    english, translated = _shape(ENGLISH), _shape(path.read_text(encoding="utf-8"))
    for shape in (english, translated):
        shape["links"] = [link for link in shape["links"] if link != path.name]
    assert translated == english


def test_the_readme_agrees_with_the_catalog() -> None:
    catalog = json.loads((CATALOG / "DICTIONARIES.json").read_text(encoding="utf-8"))
    restricted = set(catalog["noncommercial_languages"])
    total = len(catalog["dictionaries"])
    (free,) = re.findall(r"^\| CC BY-SA: .*", ENGLISH, re.MULTILINE)
    (closed,) = re.findall(r"^\| CC BY-NC-SA: .*", ENGLISH, re.MULTILINE)
    assert restricted.isdisjoint(re.findall(r"`(\w+)`", free))
    assert restricted.issuperset(re.findall(r"`(\w+)`", closed))
    assert f" {total - len(restricted)}, " in free
    assert f" {len(restricted)}, " in closed
    assert f"**udlex is a fast lemmatizer for {total} languages.**" in ENGLISH
    pages = (ROOT / "docs" / "languages.md").read_text(encoding="utf-8")
    row = re.compile(r"^\| test \| (\d+) \| ([\d.]+) \| ([\d.]+) \|", re.MULTILINE)
    (scored,) = row.findall(pages)
    languages, accuracy, copied = scored
    assert f"**{accuracy}%** of words, averaged over {languages} languages" in ENGLISH
    assert f"{copied}%" in ENGLISH


def test_the_readme_has_the_measured_accuracy_and_speed() -> None:
    tables = runpy.run_path(str(ROOT / "benchmarks" / "scripts" / "make_tables.py"))
    accuracy = tables["readme_accuracy"](tables["release_scores"]())
    speed = tables["readme_speed"](tables["speed"]())
    measured = [line for line in accuracy + speed if line.startswith("|")]
    begin, end = (ENGLISH.index(f"## {name}\n") for name in ("Accuracy", "Limitations"))
    shown = re.findall(r"^\| (?!Language ).*\d.*$", ENGLISH[begin:end], re.MULTILINE)
    assert sorted(shown) == sorted(measured)
    text = " ".join(ENGLISH[begin:end].split())
    for line in speed:
        if not line.startswith("|"):
            for value in re.findall(r"\d[\d.]*[Mk]", line):
                assert value in text, line
    better = {"UDPipe 2": 0, "Stanza": 0}
    for row in re.findall(r"^\| \w+ `\w{3}` \|(.*)\|$", ENGLISH, re.MULTILINE):
        ours, *theirs = (cell.strip(" *") for cell in row.split("|"))
        for name, value in zip(better, theirs, strict=False):
            better[name] += value != "—" and float(value) > float(ours)
    assert (
        "UDPipe 2 is more accurate than udlex on {} and Stanza on {},".format(
            *better.values()
        )
        in text
    )


def test_the_crate_readme_downloads_the_current_dictionaries() -> None:
    text = (ROOT / "rust" / "README.md").read_text(encoding="utf-8")
    versions = set(re.findall(r"\d+\.\d+\.\d+", text))
    assert versions == {_cli_commands.DICTIONARY_VERSION}
