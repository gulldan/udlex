"""Time udlex, simplemma and LemmaGen3 on a text that the process has not read before.

usage: new_text.py OUT CPU REPEATS TEXTS BUNDLE NATIVE [ISO...]

Needs Linux and ``pip install udlex simplemma lemmagen3``. TEXTS holds
``<iso>/test.jsonl``, the splits that dictionaries/splits.py writes; BUNDLE the unpacked
dictionary archives of a release; NATIVE is the program built from native/. Every
language and system gets a fresh process on one CPU, in random order, REPEATS times. OUT
gets one JSON object per process: nanoseconds per word of the first pass and the median
of four more, and the resident memory after the first pass.
"""

import json
import os
import random
import statistics
import subprocess
import sys
import time
from pathlib import Path

CENSUS = Path(__file__).resolve().parents[2] / "evidence" / "census"
WORDS = 20_000  # of a text, in whole sentences
BATCH = 256  # words in one call of udlex, in whole sentences


def read_text(path):
    """Return the first sentences of a split, about WORDS words."""
    sentences, words = [], 0
    with Path(path).open(encoding="utf-8") as fh:
        for line in fh:
            sentences.append(json.loads(line)["tokens"])
            words += len(sentences[-1])
            if words >= WORDS:
                break
    return sentences, words


def caller(system, code, sentences, bundle):
    """Return a function that lemmatizes the text once, called as each library is meant to."""
    if system == "udlex-py":
        import udlex

        lexicon = udlex.load(bundle, code)
        batches, batch = [], []
        for sentence in sentences:
            batch += sentence
            if len(batch) >= BATCH:
                batches.append(batch)
                batch = []
        batches += [batch] if batch else []
        lexicon.lemmatize(["a"])
        return lambda: [lexicon.lemmatize(batch) for batch in batches]
    words = [word for sentence in sentences for word in sentence]
    if system == "simplemma":
        import simplemma  # ty: ignore[unresolved-import]  # not a dependency

        simplemma.lemmatize("a", lang=code)
        return lambda: [simplemma.lemmatize(word, lang=code) for word in words]
    from lemmagen3 import Lemmatizer  # ty: ignore[unresolved-import]  # not a dependency

    lemmatize = Lemmatizer(code).lemmatize
    lemmatize("a")
    return lambda: [lemmatize(word) for word in words]


def one(system, code, text, bundle):
    """Time one system on one language and print the result."""
    sentences, words = read_text(text)
    run = caller(system, code, sentences, bundle)
    times, memory = [], 0
    for _ in range(5):
        start = time.perf_counter()
        run()
        times.append((time.perf_counter() - start) * 1e9 / words)
        if not memory:
            status = Path("/proc/self/status").read_text(encoding="utf-8")
            memory = int(status.split("VmRSS:")[1].split()[0]) * 1024
    again = statistics.median(times[1:])
    print(
        json.dumps({"words": words, "first": times[0], "again": again, "rss": memory})
    )


def busy():
    """Return the CPU seconds that the whole machine has worked."""
    ticks = [
        int(x)
        for x in Path("/proc/stat").read_text("utf-8").split("\n")[0].split()[1:9]
    ]
    return (sum(ticks) - ticks[3] - ticks[4]) / os.sysconf("SC_CLK_TCK")


def main(out, cpu, repeats, texts, bundle, native, *only):
    """Time every language with a text and a dictionary."""
    inventory = json.loads((CENSUS / "inventory.json").read_text(encoding="utf-8"))[
        "languages"
    ]
    here = [sys.executable, "-I", str(Path(__file__).resolve()), "--one"]
    jobs = []
    for iso in only or sorted(p.name for p in Path(texts).iterdir()):
        text = Path(texts, iso, "test.jsonl")
        if Path(bundle, iso).is_dir() and text.is_file() and text.stat().st_size:
            jobs.append((iso, "udlex-rs", [native, bundle, iso, str(text)]))
            jobs.append((iso, "udlex-py", [*here, "udlex-py", iso, str(text), bundle]))
    timed = {iso for iso, _, _ in jobs}
    for system in ("simplemma", "lemmagen3"):
        cells = json.loads((CENSUS / f"{system}.json").read_text(encoding="utf-8"))[
            "cells"
        ]
        for iso in sorted(timed & cells.keys()):
            if cells[iso]["status"] == "scored":
                text, code = (
                    str(Path(texts, iso, "test.jsonl")),
                    inventory[iso]["config"].split("_")[0],
                )
                jobs.append((iso, system, [*here, system, code, text, bundle]))
    with Path(out).open("w", encoding="utf-8") as fh:
        for repeat in range(int(repeats)):
            random.Random(repeat).shuffle(jobs)
            for iso, system, argv in jobs:
                clock, work = time.perf_counter(), busy()
                done = subprocess.run(
                    ["taskset", "-c", cpu, *argv], capture_output=True, text=True
                )
                if done.returncode:
                    sys.exit(f"{iso} {system}: {done.stderr[-500:]}")
                cores = (busy() - work) / (time.perf_counter() - clock)
                row = {
                    "lang": iso,
                    "system": system,
                    "repeat": repeat,
                    **json.loads(done.stdout),
                }
                fh.write(json.dumps({**row, "busy_cores": round(cores, 1)}) + "\n")


if __name__ == "__main__":
    if sys.argv[1] == "--one":
        one(*sys.argv[2:])
    else:
        main(*sys.argv[1:])
