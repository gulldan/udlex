"""Several interpreters in one process, as a server such as mod_wsgi has them."""

from __future__ import annotations

import importlib
import sys
import sysconfig
from typing import TYPE_CHECKING

import pytest

import udlex

if TYPE_CHECKING:
    from collections.abc import Callable
    from pathlib import Path

FREE_THREADED = bool(sysconfig.get_config_var("Py_GIL_DISABLED"))


def _run_in_second_interpreter(script: str) -> str | None:
    """Run a script there; from Python 3.13 on return what it failed with."""
    if sys.version_info >= (3, 13):
        interpreters = importlib.import_module("_interpreters")
        second = interpreters.create("legacy")
    else:
        interpreters = importlib.import_module("_xxsubinterpreters")
        second = interpreters.create(isolated=False)
    problem = interpreters.run_string(
        second, f"import sys; sys.path[:] = {sys.path!r}; import udlex\n{script}"
    )
    interpreters.destroy(second)
    return None if problem is None else problem.msg


@pytest.mark.skipif(FREE_THREADED, reason="only one interpreter can use udlex there")
def test_every_interpreter_gets_its_own_sources(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    bundle, answer = tmp_path / "bundle", tmp_path / "answer"
    write_lexicon(
        bundle / "rus",
        name="rus",
        iso639_3="rus",
        language="Russian",
        forms={"котами": "кот"},
    )
    info = udlex.load(bundle, "rus").lemma("котами", info=True)
    assert info.source is udlex.Source.EXACT

    script = f"""
info = udlex.load({str(bundle)!r}, "rus").lemma("котами", info=True)
with open({str(answer)!r}, "w") as file:
    print(info.source is udlex.Source.EXACT, file=file)
"""
    assert _run_in_second_interpreter(script) is None
    assert answer.read_text() == "True\n"


@pytest.mark.skipif(not FREE_THREADED, reason="with a GIL several can use udlex")
def test_a_second_free_threaded_interpreter_is_refused() -> None:
    assert "only one interpreter" in str(_run_in_second_interpreter(""))
