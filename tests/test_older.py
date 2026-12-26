"""Dictionaries that older versions or an earlier checkout built answer as ever."""

import json
import zipfile
from pathlib import Path

import pytest

import udlex

OLDER = Path(__file__).parent / "older" / "older.zip"


@pytest.mark.parametrize("version", ["1.0.1", "1.1.1", "format-6"])
@pytest.mark.parametrize("iso", ["fra", "lat"])
def test_an_older_dictionary_answers_as_ever(
    version: str, iso: str, tmp_path: Path
) -> None:
    with zipfile.ZipFile(OLDER) as archive:
        archive.extractall(tmp_path)
    answers = json.loads((tmp_path / version / f"{iso}.json").read_text("utf-8"))
    tokens, alone, beside, sources = map(list, zip(*answers, strict=True))
    lexicon = udlex.Lexicon(tmp_path / version / iso, use_user=False)
    # The second time from memory.
    for _ in range(2):
        assert [lexicon.lemma(token) for token in tokens] == alone
        assert lexicon.lemmatize(tokens) == beside
        told = lexicon.lemmatize(tokens, info=True)
        assert [(one.lemma, str(one.source)) for one in told] == list(
            zip(beside, sources, strict=True)
        )
