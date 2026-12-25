"""Local CLI resolution, diagnostics and bundle integrity."""

from __future__ import annotations

import hashlib
import io
import itertools
import json
import os
import sys
from contextlib import redirect_stdout
from pathlib import Path
from typing import TYPE_CHECKING

import pytest

import udlex
from udlex import _cli_commands, bundle
from udlex.cli import main

if TYPE_CHECKING:
    from collections.abc import Callable


def _declare_bundle(directory: Path, *lexicons: tuple[str, str]) -> None:
    """Write a generation-bound V1 inventory for CLI boundary tests."""
    rows = []
    for iso, config in lexicons:
        generation = (
            (directory / config / "current").read_text(encoding="utf-8").strip()
        )
        rows.append({"iso639_3": iso, "config": config, "generation": generation})
    (directory / "manifest.json").write_text(
        json.dumps({"format_version": udlex.FORMAT_VERSION, "lexicons": rows}) + "\n",
        encoding="utf-8",
    )


@pytest.fixture
def small_bundle(tmp_path: Path, write_lexicon: Callable[..., None]) -> Path:
    """A two-language bundle, enough to exercise resolution and listing."""
    for name, iso, language, forms in (
        ("xx_one", "xxa", "Firstish", {"коты": "кот"}),
        ("xx_two", "xxb", "Secondish", {"cats": "cat"}),
    ):
        write_lexicon(
            tmp_path / name,
            name=name,
            iso639_3=iso,
            language=language,
            forms=forms,
        )
    return tmp_path


@pytest.fixture
def compiled_bundle(small_bundle: Path) -> Path:
    """The same bundle, compiled: readers only open the compiled tries."""
    for directory in sorted(p for p in small_bundle.iterdir() if p.is_dir()):
        udlex.compile_bundle(str(directory))
    return small_bundle


def test_a_language_is_named_by_its_iso_code(
    compiled_bundle: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert main(["--bundle", str(compiled_bundle), "lemma", "-q", "xxa", "коты"]) == 0
    assert capsys.readouterr().out == "кот\n"


def test_a_language_is_also_named_by_its_treebank(
    compiled_bundle: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert (
        main(["--bundle", str(compiled_bundle), "lemma", "-q", "xx_one", "коты"]) == 0
    )
    assert capsys.readouterr().out == "кот\n"


def test_a_language_is_also_named_by_path(
    compiled_bundle: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    directory = str(compiled_bundle / "xx_one")
    assert main(["lemma", "-q", directory, "коты"]) == 0
    assert capsys.readouterr().out == "кот\n"


def test_a_percent_sign_in_the_bundle_path_does_not_break_the_parser(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setenv("UDLEX_BUNDLE", "feature%2Fx")
    with pytest.raises(SystemExit) as raised:
        main(["--help"])
    assert raised.value.code == 0
    assert "feature%2Fx" in capsys.readouterr().out


def test_an_empty_user_bundle_variable_counts_as_unset(
    compiled_bundle: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    monkeypatch.chdir(compiled_bundle)
    monkeypatch.setenv("UDLEX_USER_BUNDLE", "")
    assert udlex.load(compiled_bundle, "xxa").lemma("коты") == "кот"
    assert main(["--bundle", str(compiled_bundle), "lemma", "-q", "xxa", "коты"]) == 0
    assert capsys.readouterr().out == "кот\n"
    with pytest.raises(SystemExit, match="requires --user-bundle"):
        main(["user-dict", "init", "xxa", "--reason", "test"])


def test_piped_text_is_utf_8_in_every_locale(
    compiled_bundle: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def answer(words: bytes) -> bytes:
        source, output = io.BytesIO(words), io.BytesIO()
        monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(source, encoding="cp1251"))
        monkeypatch.setattr(sys, "stdout", io.TextIOWrapper(output, encoding="cp1251"))
        assert main(["--bundle", str(compiled_bundle), "lemma", "-q", "xxa"]) == 0
        sys.stdout.flush()
        return output.getvalue().strip()

    monkeypatch.delenv("PYTHONIOENCODING", raising=False)
    assert answer("\ufeffкоты\n".encode()) == "кот".encode()
    with pytest.raises(SystemExit, match="can't decode byte 0xea"):
        answer("коты\n".encode("cp1251"))
    monkeypatch.setenv("PYTHONIOENCODING", "cp1251")
    assert answer("коты\n".encode("cp1251")) == "кот".encode("cp1251")


def test_piped_words_are_answered_together_unless_somebody_waits(
    compiled_bundle: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    calls: list[tuple[int, bool | None]] = []

    class Lexicon:
        def __init__(self, *_: object, **options: object) -> None:
            del options

        def lemmatize(
            self,
            words: list[str],
            *,
            sentence_initial: list[bool],
            context: bool | None,
            **_: object,
        ) -> list[str]:
            calls.append((len(words), context))
            # Every word here stands after a blank line.
            assert sentence_initial == [True] * len(words)
            return words

    monkeypatch.setattr("udlex._cli_commands._udlex.Lexicon", Lexicon)
    for line_buffering, expected in (
        # The word before comes along, or two on each side.
        (True, [(1, False)] + [(2, False)] * 599),
        (False, [(256 + 2, None), (2 + 256 + 2, None), (2 + 88, None)]),
    ):
        calls.clear()
        output = io.TextIOWrapper(io.BytesIO(), line_buffering=line_buffering)
        monkeypatch.setattr(sys, "stdin", io.StringIO("cats\n\n" * 300))
        monkeypatch.setattr(sys, "stdout", output)
        assert main(["--bundle", str(compiled_bundle), "lemma", "-q", "xxa"]) == 0
        assert calls == expected


def test_many_piped_words_are_answered_in_order_in_every_layout(
    compiled_bundle: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def answers(*layout: str) -> list[str]:
        output = io.TextIOWrapper(io.BytesIO(), encoding="utf-8")
        monkeypatch.setattr(sys, "stdin", io.StringIO('коты\nдо"м\\\n' * 300))
        monkeypatch.setattr(sys, "stdout", output)
        bundled = ["--bundle", str(compiled_bundle), "lemma", "-q"]
        assert main([*bundled, *layout, "xxa"]) == 0
        output.seek(0)
        return output.read().splitlines()

    assert answers() == ["кот", 'до"м\\'] * 300
    assert answers("--with-info") == ["кот\texact", 'до"м\\\tidentity'] * 300
    rows = [
        {"token": "коты", "lemma": "кот", "source": "exact"},
        {"token": 'до"м\\', "lemma": 'до"м\\', "source": "identity"},
    ]
    encoded = [json.dumps(row, ensure_ascii=False, sort_keys=True) for row in rows]
    assert answers("--json") == encoded * 300


def test_piped_words_see_their_neighbours_across_batches(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    rows = [(["one", "saw"], ["one", "see"])] * 3 + [(["a", "saw"], ["a", "saw"])] * 2
    train = tmp_path / "train.jsonl"
    train.write_text(
        "".join(json.dumps({"tokens": t, "lemmas": y}) + "\n" for t, y in rows)
    )
    udlex.build_lexicon(
        tmp_path / "eng",
        train=train,
        dev=None,
        test=None,
        paradigms=[],
        name="eng",
        language="English",
        iso639_3="eng",
        context_keys=True,
    )
    bundled = ["--bundle", str(tmp_path), "lemma", "-q", "eng"]
    assert main([*bundled, "a", "saw"]) == 0
    assert capsys.readouterr().out == "a\nsaw\n"
    # The pair stands on both sides of the border after 256 words.
    monkeypatch.setattr(sys, "stdin", io.StringIO("one\n" * 255 + "a\nsaw\n\nsaw\n"))
    monkeypatch.setattr(sys, "stdout", output := io.TextIOWrapper(io.BytesIO()))
    assert main(bundled) == 0
    output.seek(0)
    assert output.read() == "one\n" * 255 + "a\nsaw\n\nsee\n"


def test_piped_words_see_two_words_beyond_their_batch(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    rows = []
    # The word between is another one each time: only the far one tells what is right.
    for between in map("".join, itertools.product("bdfg", "aeiou", "klmn")):
        for far, tag, lemma in (("one", "PRON", "see"), ("a", "DET", "saw")):
            row = {
                "tokens": [far, between, "saw"],
                "lemmas": [far, between, lemma],
                "upos": [tag, "X", "VERB" if lemma == "see" else "NOUN"],
            }
            rows += [row, {name: values[::-1] for name, values in row.items()}]
    train = tmp_path / "train.jsonl"
    train.write_text("".join(json.dumps(row) + "\n" for row in rows))
    udlex.build_lexicon(
        tmp_path / "eng",
        train=train,
        dev=None,
        test=None,
        paradigms=[],
        name="eng",
        language="English",
        iso639_3="eng",
        context_keys=True,
    )
    lexicon = udlex.Lexicon(tmp_path / "eng", use_user=False)
    sentences = [[far, "x", "saw"] for far in ("one", "a")]
    sentences += [sentence[::-1] for sentence in sentences]
    told = [["one", "x", "see"], ["a", "x", "saw"]]
    told += [lemmas[::-1] for lemmas in told]
    assert [lexicon.lemmatize(sentence) for sentence in sentences] == told
    # The border after 256 words lies at every place of every sentence once.
    for sentence, lemmas in zip(sentences, told, strict=True):
        for before in range(3):
            words = ["x"] * (255 - before) + ["", *sentence, ""]
            text = "".join(f"{word}\n" for word in words)
            monkeypatch.setattr(sys, "stdin", io.StringIO(text))
            monkeypatch.setattr(sys, "stdout", output := io.TextIOWrapper(io.BytesIO()))
            assert main(["--bundle", str(tmp_path), "lemma", "-q", "eng"]) == 0
            output.seek(0)
            assert output.read().split("\n")[-6:-1] == ["", *lemmas, ""]


def test_every_input_line_gets_an_output_line(
    compiled_bundle: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    monkeypatch.setattr(sys, "stdin", io.StringIO("коты\n\nКоты\nкоты\n"))
    assert main(["--bundle", str(compiled_bundle), "lemma", "-q", "xxa"]) == 0
    assert capsys.readouterr().out == "кот\n\nкот\nкот\n"
    monkeypatch.setattr(sys, "stdin", io.StringIO("\n"))
    main(["--bundle", str(compiled_bundle), "lemma", "-q", "--with-info", "xxa"])
    assert capsys.readouterr().out == "\n"


@pytest.mark.skipif(sys.platform == "win32", reason="Windows reports EINVAL")
def test_a_reader_that_stops_early_gets_no_error(compiled_bundle: Path) -> None:
    reader, writer = os.pipe()
    os.close(reader)
    with os.fdopen(writer, "w", encoding="utf-8") as output, redirect_stdout(output):
        assert main(["--bundle", str(compiled_bundle), "lemma", "xxa", "коты"]) == 1


def test_ctrl_c_ends_without_a_traceback(
    compiled_bundle: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    class Interrupted(io.StringIO):
        def __next__(self) -> str:
            raise KeyboardInterrupt

    monkeypatch.setattr(sys, "stdin", Interrupted())
    assert main(["--bundle", str(compiled_bundle), "lemma", "-q", "xxa"]) == 130


def test_an_unknown_language_says_what_to_do_next(small_bundle: Path) -> None:
    with pytest.raises(SystemExit) as raised:
        main(["--bundle", str(small_bundle), "lemma", "zzz", "коты"])
    assert "udlex languages" in str(raised.value)


def test_listing_filters_on_code_and_name(
    small_bundle: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert main(["--bundle", str(small_bundle), "languages", "second"]) == 0
    output = capsys.readouterr().out
    assert "xxb" in output
    assert "xxa" not in output


def test_verify_accepts_a_healthy_bundle(
    compiled_bundle: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert main(["--bundle", str(compiled_bundle), "verify"]) == 0
    assert "0 failure(s)" in capsys.readouterr().out


def test_verify_reads_a_lemma_with_a_unicode_line_break(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    write_lexicon(
        tmp_path / "xx_one",
        name="xx_one",
        iso639_3="xxa",
        language="Firstish",
        forms={"cats": "cat\u2028", "dogs": "dog"},
    )
    assert main(["--bundle", str(tmp_path), "verify"]) == 0


def test_a_failed_open_names_its_cause_when_sources_are_retained(
    compiled_bundle: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    lemma = ["--bundle", str(compiled_bundle), "lemma", "-q", "xxa", "коты"]
    with pytest.raises(SystemExit, match="missing-user"):
        main(["--user-bundle", str(compiled_bundle / "missing-user"), *lemma])

    (table,) = compiled_bundle.glob("xx_one/.generations/*/exact.hybrid")
    table.write_bytes(bytes(table.stat().st_size))
    with pytest.raises(SystemExit, match=r"exact\.hybrid: integrity check failed"):
        main(lemma)
    assert main(["--bundle", str(compiled_bundle), "verify"]) == 1
    assert "exact.hybrid: integrity check failed" in capsys.readouterr().out


def test_verify_does_not_pass_an_empty_directory(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    """Nothing checked is not the same as nothing wrong."""
    assert main(["--bundle", str(tmp_path), "verify"]) == 1
    assert "no lexicons" in capsys.readouterr().out


def test_verify_uses_manifest_inventory_and_ignores_undeclared_stale_roots(
    compiled_bundle: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    stale = compiled_bundle / "zz_stale"
    stale.mkdir()
    (stale / "meta.json").write_text("{ broken", encoding="utf-8")
    _declare_bundle(compiled_bundle, ("xxa", "xx_one"))

    assert main(["--bundle", str(compiled_bundle), "verify"]) == 0

    output = capsys.readouterr().out
    assert "1 checked, 0 failure(s)" in output
    assert "zz_stale" not in output


@pytest.mark.parametrize("command", ["verify", "compile"])
def test_cli_fails_closed_when_a_manifested_lexicon_is_missing(
    compiled_bundle: Path, command: str
) -> None:
    _declare_bundle(compiled_bundle, ("xxa", "xx_one"))
    manifest = json.loads(
        (compiled_bundle / "manifest.json").read_text(encoding="utf-8")
    )
    manifest["lexicons"].append(
        {"iso639_3": "zzb", "config": "zz_missing", "generation": "missing"}
    )
    (compiled_bundle / "manifest.json").write_text(
        json.dumps(manifest), encoding="utf-8"
    )

    with pytest.raises(SystemExit, match="zz_missing"):
        main(["--bundle", str(compiled_bundle), command])


@pytest.mark.parametrize("command", ["verify", "compile"])
def test_cli_fails_closed_on_a_corrupt_bundle_manifest(
    compiled_bundle: Path, command: str
) -> None:
    (compiled_bundle / "manifest.json").write_text("{ broken", encoding="utf-8")

    with pytest.raises(SystemExit, match=r"manifest|JSON"):
        main(["--bundle", str(compiled_bundle), command])


def test_compile_uses_manifest_inventory_and_rejects_an_explicit_stale_root(
    small_bundle: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    stale = small_bundle / "zz_stale"
    stale.mkdir()
    (stale / "meta.json").write_text("{ broken", encoding="utf-8")
    _declare_bundle(small_bundle, ("xxa", "xx_one"))

    assert main(["--bundle", str(small_bundle), "compile"]) == 0
    assert "zz_stale" not in capsys.readouterr().out
    with pytest.raises(SystemExit, match="no such lexicon"):
        main(["--bundle", str(small_bundle), "compile", "zz_stale"])
    with pytest.raises(SystemExit, match="generation-bound published bundle"):
        main(["--bundle", str(small_bundle), "compile", "--prune"])


@pytest.mark.parametrize(
    ("declared", "action", "wrong"),
    [
        (
            bundle.MIN_FORMAT_VERSION - 1,
            "rebuild the bundle with udlex.build_lexicon",
            "upgrade udlex",
        ),
        (
            bundle.FORMAT_VERSION + 1,
            "upgrade udlex",
            "rebuild the bundle with udlex.build_lexicon",
        ),
    ],
)
def test_a_bundle_outside_the_range_says_which_side_is_stale(
    tmp_path: Path, declared: int, action: str, wrong: str
) -> None:
    """Name the stale side, and never suggest "compile", which deletes tables."""
    lexicon = tmp_path / "xx_one"
    lexicon.mkdir()
    (lexicon / "meta.json").write_text(
        json.dumps(
            {
                "name": "xx_one",
                "language": "Firstish",
                "iso639_3": "xxa",
                "source": "xx_one.train",
                "training_tokens": 1,
                "max_suffix": 6,
                "format_version": declared,
            }
        ),
        encoding="utf-8",
    )
    with pytest.raises(SystemExit) as raised:
        main(["--bundle", str(tmp_path), "lemma", "-q", "xx_one", "коты"])
    message = str(raised.value)
    assert "unsupported bundle format" in message
    assert str(declared) in message
    assert bundle.FORMAT_RANGE in message
    assert action in message
    assert wrong not in message
    assert "compile" not in message


def test_a_built_lexicon_is_already_compiled(small_bundle: Path) -> None:
    compiled = udlex.compile_bundle(str(small_bundle / "xx_one"))
    assert not compiled.from_sources
    assert compiled.tables == 0
    assert udlex.Lexicon(str(small_bundle / "xx_one")).lemma("коты") == "кот"


def test_compiling_a_pruned_lexicon_leaves_it_alone(small_bundle: Path) -> None:
    """A missing source must never read as an empty table and wipe the tries."""
    lexicon = small_bundle / "xx_one"
    assert udlex.prune_bundle(lexicon)
    before = {
        str(path.relative_to(lexicon)): path.read_bytes()
        for path in sorted(lexicon.rglob("*"))
        if path.is_file()
    }

    compiled = udlex.compile_bundle(str(lexicon))

    assert not compiled.from_sources
    assert compiled.tables == 0
    assert {
        str(path.relative_to(lexicon)): path.read_bytes()
        for path in sorted(lexicon.rglob("*"))
        if path.is_file()
    } == before
    assert udlex.Lexicon(str(lexicon)).lemma("коты") == "кот"


def test_compiling_half_a_lexicon_refuses(small_bundle: Path) -> None:
    """Sources partly there means partly deleted, and guessing which is worse."""
    lexicon = small_bundle / "xx_one"
    (bundle.active_directory(lexicon) / "external.tsv").unlink()
    with pytest.raises(OSError, match="incomplete sources"):
        udlex.prune_bundle(lexicon)


def test_compile_passes_over_directories_without_a_lexicon(small_bundle: Path) -> None:
    (small_bundle / ".git").mkdir()

    assert main(["--bundle", str(small_bundle), "compile"]) == 0


def test_compile_prune_deletes_the_sources_of_every_generation(
    small_bundle: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    table = small_bundle / "words.txt"
    for rows in ("cats\tcat\n", "cats\tcat\nmice\tmouse\n"):
        table.write_text(rows, encoding="utf-8")
        udlex.build_lexicon(
            str(small_bundle / "eng"),
            train=None,
            dev=None,
            test=None,
            paradigms=[("words", str(table), False, False)],
            name="eng",
            language="English",
            iso639_3="eng",
        )
    assert list(small_bundle.rglob("*.tsv"))

    assert main(["--bundle", str(small_bundle), "compile", "--prune"]) == 0

    assert not list(small_bundle.rglob("*.tsv"))
    assert "of sources" in capsys.readouterr().out
    assert udlex.load(small_bundle, "eng").lemma("mice") == "mouse"


def test_the_command_line_reports_an_already_compiled_lexicon(
    small_bundle: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert main(["--bundle", str(small_bundle), "compile", "--prune"]) == 0
    capsys.readouterr()
    assert main(["--bundle", str(small_bundle), "compile"]) == 0
    assert "already compiled" in capsys.readouterr().out


def test_install_names_every_released_wheel() -> None:
    """Wheel names, the ``_nc`` set and SHA256SUMS agree with the catalog."""
    directory = Path(__file__).parents[1] / "dictionaries" / "catalog"
    catalog = json.loads((directory / "DICTIONARIES.json").read_text(encoding="utf-8"))
    assert catalog["dictionary_version"] == _cli_commands.DICTIONARY_VERSION
    noncommercial = set(catalog["noncommercial_languages"])
    assert noncommercial == _cli_commands.NONCOMMERCIAL_DICTIONARIES
    sums = (directory / "SHA256SUMS").read_text(encoding="utf-8").splitlines()
    listed = {name: digest for digest, name in (line.split("  ", 1) for line in sums)}
    assert "SHA256SUMS" not in listed
    for name in ("DICTIONARIES.json", "evaluation.json", "EVALUATION.md"):
        digest = hashlib.sha256((directory / name).read_bytes()).hexdigest()
        assert digest == listed[name], f"{name} is not the released file"
    for entry in catalog["dictionaries"]:
        wheel = _cli_commands.dictionary_wheel(entry["iso639_3"])
        assert wheel == entry["wheel"]["name"]
        assert listed[f"packages/{wheel}"] == entry["wheel"]["sha256"]


def test_install_dry_run_prints_release_urls(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.delenv("UDLEX_DICTIONARIES", raising=False)
    assert main(["install", "--dry-run", "fin", "ENG", "ara", "eng-nc"]) == 0
    version = _cli_commands.DICTIONARY_VERSION
    base = f"https://github.com/gulldan/udlex/releases/download/v{version}/"
    assert capsys.readouterr().out.split() == [
        f"{base}udlex_dict_{name}-{version}-py3-none-any.whl"
        for name in ("fin", "eng_nc", "arb_nc", "eng_nc")
    ]


def test_install_says_which_dictionaries_are_noncommercial(
    capsys: pytest.CaptureFixture[str],
) -> None:
    assert main(["install", "--dry-run", "fin", "eng", "ces"]) == 0
    assert capsys.readouterr().err == (
        "udlex: for non-commercial use only: udlex_dict_eng_nc, udlex_dict_ces_nc\n"
    )


def test_install_rejects_a_name_that_is_not_a_code() -> None:
    with pytest.raises(SystemExit, match="not an ISO 639-3 code"):
        main(["install", "english"])


def _record_runs(monkeypatch: pytest.MonkeyPatch) -> list[list[str]]:
    runs: list[list[str]] = []

    def run(command: list[str], *, check: bool) -> object:
        assert not check
        runs.append(command)
        return type("Done", (), {"returncode": 0})()

    monkeypatch.setattr(_cli_commands.subprocess, "run", run)
    return runs


def test_install_prefers_uv_bound_to_this_interpreter(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    runs = _record_runs(monkeypatch)
    monkeypatch.chdir(tmp_path)
    monkeypatch.setenv("UDLEX_DICTIONARIES", "https://mirror.test/d/")
    monkeypatch.setattr("shutil.which", lambda _name: "/bin/uv")
    monkeypatch.setattr("importlib.util.find_spec", lambda _name: None)
    assert main(["install", "fin"]) == 0
    wheel = "https://mirror.test/d/" + _cli_commands.dictionary_wheel("fin")
    uv = ["/bin/uv", "pip", "install", "--python", sys.executable]
    assert runs == [[*uv, "--no-deps", wheel]]


def test_install_falls_back_to_pip_and_a_local_mirror(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    runs = _record_runs(monkeypatch)
    monkeypatch.chdir(tmp_path)
    monkeypatch.setenv("UDLEX_DICTIONARIES", str(tmp_path))
    monkeypatch.setattr("shutil.which", lambda _name: None)
    monkeypatch.setattr("importlib.util.find_spec", lambda _name: object())
    assert main(["install", "fin"]) == 0
    wheel = str(tmp_path / _cli_commands.dictionary_wheel("fin"))
    assert runs == [[sys.executable, "-m", "pip", "install", "--no-deps", wheel]]


def test_install_replaces_a_damaged_dictionary(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    write_lexicon: Callable[..., None],
) -> None:
    runs = _record_runs(monkeypatch)
    monkeypatch.setattr("shutil.which", lambda _name: "/bin/uv")
    assert main(["install", "fin"]) == 0
    (tmp_path / "udlex_dict_fin-1.0.0.dist-info").mkdir()
    fin = tmp_path / "udlex_bundle" / "fin"
    write_lexicon(
        fin, name="fin", iso639_3="fin", language="fin", forms={"cats": "cat"}
    )
    monkeypatch.syspath_prepend(tmp_path)
    assert main(["install", "fin"]) == 0
    assert runs[1] == runs[0]
    (fin / "current").unlink()
    assert main(["install", "fin"]) == 0
    assert runs[2] == [*runs[0], "--force-reinstall", "--no-cache-dir"]


def test_a_missing_language_leads_to_the_language_table(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setenv("UDLEX_BUNDLE", str(tmp_path))
    assert main(["languages"]) == 0
    assert "docs/languages.md" in capsys.readouterr().err
    failed = type("Done", (), {"returncode": 1})()
    monkeypatch.setattr(_cli_commands.subprocess, "run", lambda *_a, **_k: failed)
    monkeypatch.setattr("shutil.which", lambda _name: "/bin/uv")
    assert main(["install", "zho"]) == 1
    assert "docs/languages.md" in capsys.readouterr().err


def test_install_names_the_wheels_of_a_relative_folder_in_full(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.chdir(tmp_path)
    monkeypatch.setenv("UDLEX_DICTIONARIES", "my wheels")
    assert main(["install", "--dry-run", "fin"]) == 0
    wheel = Path.cwd() / "my wheels" / _cli_commands.dictionary_wheel("fin")
    assert capsys.readouterr().out == f"{wheel}\n"


def test_install_in_a_uv_project_names_the_uv_add_that_keeps_it(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
) -> None:
    _record_runs(monkeypatch)
    (tmp_path / "uv.lock").write_text("", encoding="utf-8")
    (tmp_path / "src").mkdir()
    monkeypatch.chdir(tmp_path / "src")
    monkeypatch.setenv("UDLEX_DICTIONARIES", "https://mirror.test/d")
    monkeypatch.setattr("shutil.which", lambda _name: "/bin/uv")
    assert main(["install", "eng"]) == 0
    wheel = "https://mirror.test/d/" + _cli_commands.dictionary_wheel("eng")
    assert f'uv add "udlex-dict-eng-nc @ {wheel}"' in capsys.readouterr().err
    monkeypatch.setenv("UDLEX_DICTIONARIES", str(tmp_path))
    assert main(["install", "eng"]) == 0
    local = (tmp_path / _cli_commands.dictionary_wheel("eng")).resolve()
    assert f'"udlex-dict-eng-nc @ {local.as_uri()}"' in capsys.readouterr().err


def test_install_leaves_an_environment_of_another_account_to_pip(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    runs = _record_runs(monkeypatch)
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr("shutil.which", lambda _name: "/bin/uv")
    monkeypatch.setattr("os.access", lambda _path, _mode: False)
    monkeypatch.setattr("importlib.util.find_spec", lambda _name: object())
    assert main(["install", "fin"]) == 0
    assert runs[0][:4] == [sys.executable, "-m", "pip", "install"]
    monkeypatch.setattr("os.access", lambda _path, _mode: True)
    monkeypatch.setattr("sys.platform", "win32")
    assert main(["install", "fin"]) == 0
    assert runs[1] == runs[0]


def test_install_explains_when_no_installer_exists(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    runs = _record_runs(monkeypatch)
    monkeypatch.setattr("importlib.util.find_spec", lambda _name: None)
    monkeypatch.setattr("shutil.which", lambda _name: None)
    with pytest.raises(SystemExit, match="neither uv nor pip"):
        main(["install", "fin"])
    assert runs == []
