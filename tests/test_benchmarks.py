"""The published speed numbers follow the receipts, not the newest catalog."""

from __future__ import annotations

import importlib
from pathlib import Path
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    import pytest


def test_speed_numbers_describe_the_packages_that_were_timed(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """A later release may give tables to a package that only copied when timed."""
    scripts = Path(__file__).parents[1] / "benchmarks" / "scripts"
    monkeypatch.syspath_prepend(scripts)
    tables = importlib.import_module("make_tables")
    summary = tables.speed()
    timed = tables.udlex_macros(summary)
    for name in ("DICTIONARIES.json", "evaluation.json"):
        text = (tables.CATALOG / name).read_text(encoding="utf-8")
        later = text.replace('"variant": "identity"', '"variant": "full"')
        (tmp_path / name).write_text(later, encoding="utf-8")
    monkeypatch.setattr(tables, "CATALOG", tmp_path)
    assert tables.udlex_macros(summary) == timed
