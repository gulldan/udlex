"""Render the catalog and the evaluation as one Markdown table per language."""

from __future__ import annotations

import argparse
from pathlib import Path

from common import read_json


def percent(hits: int | None, total: int) -> str:
    """Accuracy cell."""
    return "—" if hits is None or not total else f"{100 * hits / total:.2f}"


def order_cell(entry: dict) -> str:
    """Chosen order, and what the dev gate said about the learned ones."""
    selection = entry["selection"]
    chosen = " > ".join(entry["order"]) or "(none)"
    declared = selection.get("policies", {}).get("declared", entry["order"])
    if "order_gate" not in selection:
        return f"{chosen} (declared, no dev)"
    verdicts = [
        f"{arm} net {v['net']:+d} p={v['p']:.2g}"
        for arm, v in selection["order_gate"].items()
    ]
    origin = "declared" if entry["order"] == declared else "learned"
    return f"{chosen} ({origin}; {'; '.join(verdicts) or 'learned = declared'})"


def excluded_cell(entry: dict) -> str:
    """Left-out sources with their reason and, for copyleft, the dev cost."""
    costs = entry["selection"].get("copyleft_cost", {})
    cells = []
    for item in entry["excluded_sources"]:
        cost = costs.get(item["id"])
        extra = f", dev {cost['net']:+d}/{cost['dev_tokens']}" if cost else ""
        cells.append(f"{item['id']} ({item['reason']}{extra})")
    return "; ".join(cells) or "—"


def main() -> None:
    """Command line entry point."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release", type=Path)
    args = parser.parse_args()
    release = read_json(args.release / "DICTIONARIES.json")
    evaluation = read_json(args.release / "evaluation.json")
    previous = evaluation["previous"]
    scores = {r["iso639_3"]: r for r in evaluation["languages"]}
    lines = [
        "# Dictionary packages and their accuracy",
        "",
        (
            "Exact lemma match on gold tokens. `test`: official test split;"
            " `2-fold`: two halves of a treebank without separate test data."
            f" `New` is release {release['dictionary_version']}, and {previous} is the"
            " release before it, with `*` where its dictionary learned from the"
            " scored sentences."
        ),
        "",
        (
            "Macro averages; each row compares systems on one language set. The"
            f" right half is the subset whose {previous} dictionary did not learn from"
            " the scored sentences."
        ),
        "",
        (
            f"| Group | Languages | New | Copy | With {previous} | New | {previous} |"
            " Copy | New better / worse |"
        ),
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for name, group in evaluation["summary"].items():
        both = group["with_previous"]
        old = both["macro"] or {"new": None, "old": None, "copy": None}
        cells = [
            "—" if old[s] is None else f"{old[s]:.2f}" for s in ("new", "old", "copy")
        ]
        lines.append(
            f"| {name} | {group['languages']} | {group['macro']['new']:.2f} | "
            f"{group['macro']['copy']:.2f} | {both['languages']} | "
            f"{' | '.join(cells)} | {both['new_better']} / {both['new_worse']} |"
        )
    lines += [
        "",
        (
            "| ISO | Language | Eval | Treebank | Package | Dictionaries |"
            f" Excluded | Order | New | {previous} | Copy | Tokens |"
        ),
        "| --- | --- | --- | --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: |",
    ]
    for entry in release["dictionaries"]:
        iso = entry["iso639_3"]
        score = scores.get(iso)
        corpus = entry["corpus"]
        treebank = f"{corpus['treebank']} ({corpus['license']})" if corpus else "—"
        sources = (
            ", ".join(f"{s['id']} ({s['license']})" for s in entry["dictionaries"])
            or "—"
        )
        mode = {"test": "test", "two-fold": "2-fold"}.get(entry["evaluation"], "none")
        if score:
            tokens = score["tokens"]
            old = percent(score["old"], tokens)
            if score["old"] is not None and score["old_saw_evaluation"]:
                old += "*"
            cells = [percent(score["new"], tokens), old, percent(score["copy"], tokens)]
        else:
            tokens, cells = 0, ["—", "—", "—"]
        lines.append(
            f"| {iso} | {entry['language']} | {mode} | {treebank} | "
            f"{entry['distribution']} | {sources} | {excluded_cell(entry)} | "
            f"{order_cell(entry)} | {' | '.join(cells)} | {tokens or '—'} |"
        )
    (args.release / "EVALUATION.md").write_text(
        "\n".join(lines) + "\n", encoding="utf-8"
    )


if __name__ == "__main__":
    main()
