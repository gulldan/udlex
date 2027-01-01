"""Checks of the dictionary build's selection, resolution, splitting and licensing."""

from __future__ import annotations

import gzip
import hashlib
import http.client
import io
import itertools
import json
import random
import tarfile
import unicodedata
import zipfile
from collections import Counter
from typing import TYPE_CHECKING, ClassVar, Literal

import pytest

if TYPE_CHECKING:
    from pathlib import Path

udlex = pytest.importorskip("udlex")
choose = pytest.importorskip("choose")
fetch = pytest.importorskip("fetch")
mirror = pytest.importorskip("mirror")
evaluate = pytest.importorskip("evaluate")
extract = pytest.importorskip("extract")
package = pytest.importorskip("package")
pages = pytest.importorskip("pages")
report = pytest.importorskip("report")
splits = pytest.importorskip("splits")


def objective(
    maps: list[dict[str, str]], gold: dict[str, Counter[str]], order: list[int]
) -> int:
    """Correct training tokens when the first listed source holding a form answers."""
    total = 0
    for form, labels in gold.items():
        answer = next((maps[j][form] for j in order if form in maps[j]), form)
        total += labels.get(answer, 0)
    return total


def test_learned_order_is_the_exact_optimum() -> None:
    rng = random.Random(7)  # noqa: S311 - reproducible test data
    for _ in range(40):
        forms = [f"f{i}" for i in range(12)]
        lemmas = ["a", "b", "c"]
        maps = [
            {f: rng.choice(lemmas) for f in forms if rng.random() < 0.6}
            for _ in range(4)
        ]
        gold = {
            f: Counter({rng.choice([*lemmas, f]): rng.randint(1, 3)}) for f in forms
        }
        policies = choose.learn(maps, gold)
        best = max(
            objective(maps, gold, list(p)) for p in itertools.permutations(range(4))
        )
        assert objective(maps, gold, policies["learned"]) == best
        assert objective(maps, gold, policies["subset"]) >= best
        assert sorted(policies["learned"]) == list(range(4))


def test_mcnemar_exact_two_sided() -> None:
    assert choose.mcnemar([False] * 6, [True] * 6) == (6, 0, 2 / 64)
    assert choose.mcnemar([True, False], [True, False])[2] == 1.0


def test_resolution_prefers_count_then_treebank_then_frequency_then_length(
    tmp_path: Path,
) -> None:
    path = tmp_path / "t.tsv.gz"
    rows = [
        ("a", "x", 2),
        ("a", "y", 1),
        ("b", "long", 1),
        ("b", "s", 1),
        ("c", "s", 1),
    ]
    with gzip.open(path, "wt", encoding="utf-8") as out:
        out.writelines(f"{f}\t{y}\t{n}\n" for f, y, n in sorted(rows))
    assert choose.resolve([str(path)], None, Counter()) == {
        "a": "x",
        "b": "s",
        "c": "s",
    }
    treebank = Counter({"y": 9, "long": 1})
    assert choose.resolve([str(path)], None, treebank) == {
        "a": "x",
        "b": "long",
        "c": "s",
    }


def test_marks_absent_from_training_are_stripped() -> None:
    strip = choose.stripper({"̆"})
    assert strip("ру́сский") == "русский"
    assert strip("й") == "й"


@pytest.mark.parametrize(("stressed", "noun"), [(1, "слухання"), (6, "слу́хання")])
def test_a_few_accents_do_not_keep_the_stress_of_dictionaries(
    tmp_path: Path, stressed: int, noun: str
) -> None:
    # Ukrainian text with a Greek, a Lithuanian and a Hebrew word.
    words = [*["о́браз"] * stressed, "κάρυον", "ėą", "עץ"]
    words += ["і"] * choose.MIN_STRIP_TOKENS
    entries = ["слу́хання", "drąsiai̇̃s", "κάρυον", "עֵ֧ץ", "अ॒ग्निम्"]
    with gzip.open(tmp_path / "t.tsv.gz", "wt", encoding="utf-8") as out:
        out.writelines(f"{word}\t{word}\t1\n" for word in sorted(entries))
    source = {"id": "t", "pairs": [str(tmp_path / "t.tsv.gz")]}
    train = [{"tokens": words, "lemmas": words}]
    choose.prepare_tables([source], train, tmp_path)
    table = (tmp_path / "t.tsv").read_text(encoding="utf-8").split()
    assert set(table) == {noun, "drąsiais", "κάρυον", "עץ", "अग्निम्"}


def test_a_lemma_of_many_forms_is_stripped_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    path = tmp_path / "t.tsv.gz"
    with gzip.open(path, "wt", encoding="utf-8") as out:
        out.writelines(f"форма{n}\tфо́рма\t1\n" for n in range(9))
    decomposed: Counter[str] = Counter()
    normalize = unicodedata.normalize

    def counting(form: Literal["NFC", "NFD"], value: str) -> str:
        decomposed[value] += form == "NFD"
        return normalize(form, value)

    monkeypatch.setattr(unicodedata, "normalize", counting)
    table = choose.resolve([str(path)], (set(), set()), Counter())
    assert table == {f"форма{n}": "форма" for n in range(9)}
    assert decomposed["фо́рма"] == 1


def test_dictionary_rows_are_given_in_both_scripts(tmp_path: Path) -> None:
    with gzip.open(tmp_path / "t.tsv.gz", "wt", encoding="utf-8") as out:
        out.write("knjige\tknjiga\t1\nкњиге\tknjiga\t1\n")
    source = {"id": "t", "pairs": [str(tmp_path / "t.tsv.gz")]}
    choose.prepare_tables([source], None, tmp_path, rewrite=choose.cyrillic)
    table = (tmp_path / "t.tsv").read_text(encoding="utf-8")
    assert table == "knjige\tknjiga\nкњиге\tкњига\n"


def test_residual_votes_only_count_forms_unseen_elsewhere() -> None:
    sentences = [
        {"tokens": ["x", "y"], "lemmas": ["x", "y"], "block": f"d:{n}"}
        for n in range(10)
    ] + [{"tokens": ["rare"], "lemmas": ["r"], "block": "d:rare"}]
    assert set(choose.residual_votes(sentences)) == {"rare"}


def test_package_license_follows_the_strictest_component() -> None:
    assert package.package_license(["CC-BY-SA-4.0", "BSD-2-Clause"]) == (
        "CC-BY-SA-4.0",
        False,
    )
    assert package.package_license(["CC-BY-4.0", "CC-BY-SA-3.0"]) == (
        "CC-BY-SA-3.0",
        False,
    )
    assert package.package_license(["CC-BY-NC-SA-3.0", "CC-BY-SA-4.0"]) == (
        "CC-BY-NC-SA-4.0",
        True,
    )


def test_disagreeing_readme_and_license_count_as_noncommercial(tmp_path: Path) -> None:
    bank = tmp_path / "UD_X-Y"
    bank.mkdir()
    (bank / "README.md").write_text("License: CC BY-SA 4.0\n")
    (bank / "LICENSE.txt").write_text(
        "http://creativecommons.org/licenses/by-nc-sa/4.0/\n"
    )
    found = splits.treebank_license(bank, "xxx")
    assert found["noncommercial"]
    assert found["requires_license_review"]
    assert found["license"] == "CC-BY-NC-SA-4.0"


def test_a_search_pattern_is_no_lemma() -> None:
    rows = [
        ["1", "Nahtlos", '"^[a-zäöü].+los$"', "ADJ"],
        ["2", '"', '"', "PUNCT"],
        ["3", "^^", "^^", "SYM"],
    ]
    assert splits.item("de_hdt", rows, "block")["lemmas"] == [None, '"', "^^"]


def test_official_splits_drop_test_sentences_seen_in_train(tmp_path: Path) -> None:
    bank = tmp_path / "UD_X-Y"
    bank.mkdir()
    sentence = "1\tDogs\tdog\tNOUN\t_\t_\t0\troot\t_\t_\n\n"
    other = "1\tCats\tcat\tNOUN\t_\t_\t0\troot\t_\t_\n\n"
    (bank / "xx_y-ud-train.conllu").write_text(
        "# newdoc id = d1\n# sent_id = s1\n" + sentence
    )
    (bank / "xx_y-ud-dev.conllu").write_text(
        "# newdoc id = d2\n# sent_id = s2\n" + other
    )
    (bank / "xx_y-ud-test.conllu").write_text(
        "# newdoc id = d1\n# sent_id = s3\n"
        + other
        + "# newdoc id = d3\n# sent_id = s4\n"
        + sentence
    )
    result = splits.write_official("xx_y", bank, tmp_path / "out")
    assert result["test"].get("tokens", 0) == 0
    assert result["test"]["dropped_shared"] == 2


def test_table_parser_skips_the_copyright_block(tmp_path: Path) -> None:
    path = tmp_path / "t.tab.gz"
    with gzip.open(path, "wt", encoding="utf-8") as out:
        out.write("#!DICT-ID x\n#<COPYRIGHT>\nCopyright notice\n#</COPYRIGHT>\n")
        out.write("kota\tkot:Sm2\tsubst\n")
    spec = {
        "container": "gz",
        "delimiter": "\t",
        "form": 0,
        "lemma": 1,
        "comment": "#",
        "block": ["#<COPYRIGHT>", "#</COPYRIGHT>"],
        "lemma_sub": [["(?<=.):.*$", ""]],
    }
    notices: list[str] = []
    assert list(extract.table(path, spec, notices)) == [("kota", "kot")]
    assert notices == ["Copyright notice"]


def test_sloleks_transcriptions_are_not_word_forms(tmp_path: Path) -> None:
    path = tmp_path / "sloleks.xml"
    path.write_text(
        "<lexicon><entry><head><headword><lemma>hiša</lemma></headword></head><body>"
        "<wordForm><orthography><form>hiše</form></orthography>"
        "<accentuation><form>híše</form></accentuation>"
        "<pronunciation><form script='IPA'>ˈxiːʃɛ</form>"
        "<form script='SAMPA'>xi:SE</form></pronunciation></wordForm>"
        "</body></entry></lexicon>",
        encoding="utf-8",
    )
    assert list(extract.sloleks(path)) == [("hiše", "hiša")]


def test_extraction_drops_invisible_characters() -> None:
    assert extract.clean("écranté", "\ufeffécran\u00adter") == ("écranté", "écranter")
    assert extract.clean("samých\u200e\u200e", "sám") == ("samých", "sám")
    persian = ("می\u200cخواهم", "خواستن")
    assert extract.clean(*persian) == persian


@pytest.mark.parametrize(
    ("right", "options"), [(20, {"token_case": "surface"}), (6, {})]
)
def test_dev_gate_keeps_the_case_of_names_only_on_evidence(
    right: int, options: dict[str, str]
) -> None:
    def score(_order: list[str], **extra: object) -> list[bool]:
        return [n < (right if "token_case" in extra else 5) for n in range(20)]

    assert choose.dev_gate(score, {"declared": ["a"]}, [])["options"] == options


def test_rows_are_given_in_the_script_of_the_treebank_too(tmp_path: Path) -> None:
    for iso, form, lemma, latin in (
        ("san", "अश्वौ", "अश्व", "aśvau\taśva\t1\n"),
        ("san", "संस्कृतम्", "संस्कृत", "saṃskṛtam\tsaṃskṛta\t1\n"),
        ("got", "𐌵𐌴𐌽𐍉̄𐌼", "𐌵𐌴𐌽𐍃", "qenōm\tqens\t1\n"),
        ("got", "qenom", "qens", ""),
        ("hin", "घोड़े", "घोड़ा", ""),
    ):
        extract.flush(tmp_path, iso, Counter([(form, lemma)]))
        with gzip.open(tmp_path / f"{iso}.tsv.gz", "rt", encoding="utf-8") as table:
            assert table.read() == choose.nfc(latin) + f"{form}\t{lemma}\t1\n"


def test_sentences_are_learned_in_both_scripts(tmp_path: Path) -> None:
    for word, other in (("Njegoš", "Његош"), ("DŽEP", "ЏЕП"), ("ljubav", "љубав")):
        assert choose.cyrillic(word) == other
    for word, other in (
        ("aśvau", "अश्वौ"),
        ("saṃskṛtam", "संस्कृतम्"),
        ("tad", "तद्"),
        ("devāṁ", "देवाँ"),
        ("k\uffb1p", "कॢप्"),
        ("i\uffb1ā", "इळा"),
        ("p\uffde", "पॄ"),
    ):
        assert choose.devanagari(choose.nfc(word)) == other
    sentence = {"tokens": ["Knjige", "."], "lemmas": ["knjiga", None], "block": "d"}
    (tmp_path / "train.jsonl").write_text(json.dumps(sentence), encoding="utf-8")
    out = choose.in_both_scripts(
        tmp_path / "train.jsonl", choose.cyrillic, tmp_path / "srp"
    )
    other = {"tokens": ["Књиге", "."], "lemmas": ["књига", None], "block": "d"}
    assert choose.jsonl(out) == [sentence, other]


def test_a_package_learns_both_scripts_and_is_judged_in_one(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    config = tmp_path / "sources.json"
    config.write_text('{"sources": []}', encoding="utf-8")
    monkeypatch.setattr(choose, "SOURCES", config)
    stems = [f"knjig{a}{b}" for a, b in itertools.product("abcdefgh", repeat=2)]
    sentence = {
        "tokens": [f"{stem}e" for stem in stems],
        "lemmas": [f"{stem}a" for stem in stems],
        "block": "d",
    }
    splits = tmp_path / "splits" / "srp"
    splits.mkdir(parents=True)
    for name in ("train.jsonl", "dev.jsonl"):
        (splits / name).write_text(json.dumps(sentence), encoding="utf-8")
    row = {"iso639_3": "srp", "language": "Toy", "ud_code": "srp", "mode": "official"}
    choose.run("srp", row, tmp_path)
    built = tmp_path / "build" / "srp"
    lexicon = udlex.Lexicon(built / "lexicon" / "srp", use_user=False)
    assert lexicon.lemmatize(["knjigace", "књигаце"]) == ["knjigaca", "књигаца"]
    judged = choose.read_json(built / "decision.json")["dev_chosen"]
    assert judged["tokens"] == len(stems)


def test_empty_cells_of_an_inflection_table_are_no_forms(tmp_path: Path) -> None:
    entry = {
        "lang_code": "ku",
        "word": "xerîb",
        "senses": [{"glosses": ["strange"]}],
        "forms": [{"form": "xerîbê"}, {"form": "."}, {"form": "-"}],
    }
    dump = tmp_path / "dump.jsonl.gz"
    dump.write_bytes(gzip.compress(json.dumps(entry).encode()))
    assert list(extract.wiktextract(dump)) == [
        ("ku", "xerîb", "xerîb"),
        ("ku", "xerîbê", "xerîb"),
    ]
    codes = extract.language_codes()
    assert codes["ku"] == ["kmr"]
    assert codes["bua"] + codes["se"] + codes["yrk-tun"] == ["bxr", "sme", "yrk"]


def test_carved_dev_is_a_disjoint_tenth() -> None:
    sentences = [
        {"tokens": ["a"] * 10, "lemmas": ["a"] * 10, "block": f"d:{n}"}
        for n in range(300)
    ]
    train, dev = choose.carve(sentences)
    assert len(train) + len(dev) == len(sentences)
    assert not {s["block"] for s in train} & {s["block"] for s in dev}
    assert 0.09 <= len(dev) / len(sentences) <= 0.12
    assert choose.carve(sentences) == (train, dev)
    assert choose.carve(sentences[:10]) == (sentences[:10], [])


def test_failed_language_fails_the_stage(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    row = {"iso639_3": "xyz", "ud_code": "xyz", "mode": "no-lemmas"}
    (tmp_path / "roster.json").write_text(json.dumps({"xyz": row}), encoding="utf-8")
    monkeypatch.setattr("sys.argv", ["choose.py", str(tmp_path)])
    with pytest.raises(SystemExit, match="1 of 1 languages failed: xyz"):
        choose.main()
    # No source was extracted; building without them would hide that.
    assert "manifest.json" in capsys.readouterr().out


def test_changed_inputs_code_or_engine_are_built_again(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    source = {
        "id": "toy",
        "family": "wiktionary",
        "license": "CC0-1.0",
        "parser": "table",
        "format": {"delimiter": "\t", "form": 0, "lemma": 1},
        "languages": ["xyz"],
        "files": [{"sha256": "raw"}],
    }
    config = tmp_path / "sources.json"
    config.write_text(json.dumps({"sources": [source]}), encoding="utf-8")
    monkeypatch.setattr(choose, "SOURCES", config)
    (tmp_path / "raw").write_text("mice\tmouse\tmus\n", encoding="utf-8")
    row = {"iso639_3": "xyz", "language": "Toy", "ud_code": "xyz", "mode": "no-lemmas"}

    def build() -> tuple[bool, str]:
        extract.extract(source, tmp_path, tmp_path / "pairs")
        cached = choose.run("xyz", row, tmp_path) == "xyz cached"
        lexicon = tmp_path / "build" / "xyz" / "lexicon" / "xyz"
        return cached, udlex.Lexicon(str(lexicon), use_user=False).lemma("mice")

    assert build() == (False, "mouse")
    assert build() == (True, "mouse")
    source["format"] |= {"lemma": 2}
    assert build() == (False, "mus")
    monkeypatch.setattr("udlex._udlex.__file__", str(tmp_path / "raw"))
    assert build() == (False, "mus")


def test_fetch_falls_back_to_the_mirrored_pairs(tmp_path: Path) -> None:
    (tmp_path / "upstream").write_bytes(b"changed upstream")
    (tmp_path / "pairs.tar").write_bytes(b"archive")
    digest = hashlib.sha256(b"archive").hexdigest()
    source = {
        "id": "x",
        "files": [
            {"url": (tmp_path / "upstream").as_uri(), "sha256": "0" * 64, "size": 1}
        ],
        "mirror": [
            {"url": (tmp_path / "pairs.tar").as_uri(), "sha256": digest, "size": 7}
        ],
    }
    cache = tmp_path / "cache"
    fetch.PAUSE = 0
    assert not fetch.fetch_source(source, cache, pin=False)
    assert (cache / digest).read_bytes() == b"archive"


def test_download_that_ends_early_is_retried(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    class Reply(io.BytesIO):
        headers: ClassVar = {"Content-Length": "4"}

    class ChunkedReply(Reply):
        def read(self, _: int | None = -1) -> bytes:
            raise http.client.IncompleteRead(self.getvalue())

    replies = iter([Reply(b"ab"), ChunkedReply(b"ab"), Reply(b"abcd")])
    monkeypatch.setattr("urllib.request.urlopen", lambda *_, **__: next(replies))
    monkeypatch.setattr("time.sleep", lambda _: None)
    fetch.download("https://example.org/table", tmp_path / "table")
    assert (tmp_path / "table").read_bytes() == b"abcd"


def test_extraction_starts_from_mirrored_pairs(tmp_path: Path) -> None:
    pairs = tmp_path / "work" / "pairs" / "x"
    pairs.mkdir(parents=True)
    with gzip.open(pairs / "eng.tsv.gz", "wt", encoding="utf-8") as out:
        out.write("cats\tcat\t1\n")
    table = hashlib.sha256((pairs / "eng.tsv.gz").read_bytes()).hexdigest()
    manifest = {
        "id": "x",
        "inputs": ["f" * 64],
        "languages": {"eng": {"sha256": table}},
    }
    (pairs / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
    cache = tmp_path / "cache"
    cache.mkdir()
    mirror.pack(pairs, cache / "pairs.tar")
    digest = hashlib.sha256((cache / "pairs.tar").read_bytes()).hexdigest()
    (cache / "pairs.tar").rename(cache / digest)
    source = {
        "id": "x",
        "parser": "wiktextract",
        "files": [{"url": "https://example.org/raw", "sha256": "f" * 64}],
        "mirror": [{"url": "https://example.org/pairs-x.tar", "sha256": digest}],
    }
    root = tmp_path / "restored"
    assert extract.extract(source, cache, root) == manifest
    assert (root / "x" / "eng.tsv.gz").read_bytes() == (
        pairs / "eng.tsv.gz"
    ).read_bytes()


def test_rejected_mirror_is_rejected_again(tmp_path: Path) -> None:
    pairs = tmp_path / "pairs"
    pairs.mkdir()
    (pairs / "eng.tsv.gz").write_bytes(b"damaged")
    manifest = {"inputs": ["f" * 64], "languages": {"eng": {"sha256": "0" * 64}}}
    (pairs / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
    mirror.pack(pairs, tmp_path / "pairs.tar")
    digest = hashlib.sha256((tmp_path / "pairs.tar").read_bytes()).hexdigest()
    (tmp_path / "pairs.tar").rename(tmp_path / digest)
    source = {
        "id": "x",
        "parser": "wiktextract",
        "files": [{"sha256": "f" * 64}],
        "mirror": [{"sha256": digest}],
    }
    for _ in range(2):
        with pytest.raises(ValueError, match="do not match"):
            extract.extract(source, tmp_path, tmp_path / "restored")
    assert not (tmp_path / "restored" / "x").exists()


def test_packages_choose_a_lemma_by_the_neighbours(tmp_path: Path) -> None:
    verb = {"tokens": ["They", "saw", "it"], "lemmas": ["they", "see", "it"]}
    noun = {"tokens": ["A", "saw"], "lemmas": ["a", "saw"]}
    train = tmp_path / "train.jsonl"
    choose.write_jsonl(train, [verb] * 3 + [noun] * 2)
    row = {"iso639_3": "eng", "language": "English"}
    choose.build(tmp_path / "eng", row, train, None, [])
    lexicon = udlex.Lexicon(str(tmp_path / "eng"))
    assert lexicon.lemmatize(["A", "saw"]) == ["a", "saw"]
    assert lexicon.lemmatize(["A", "saw"], context=False) == ["a", "see"]


def test_external_rows_are_attributed_to_their_dictionary(tmp_path: Path) -> None:
    train = tmp_path / "train.jsonl"
    train.write_text('{"tokens": ["dogs"], "lemmas": ["dog"]}\n', encoding="utf-8")
    tables = tmp_path / "tables"
    tables.mkdir()
    (tables / "a.tsv").write_text(
        "Oxen\tox\ncats\tcat\nmice\tmouse\n", encoding="utf-8"
    )
    (tables / "b.tsv").write_text("dogs\tdoggy\ngeese\tgoose\nmice\tmice\n")
    lexicon = tmp_path / "bundle" / "eng"
    lexicon.parent.mkdir()
    udlex.build_lexicon(
        str(lexicon),
        train=str(train),
        dev=None,
        test=None,
        paradigms=[(n, str(tables / f"{n}.tsv"), False, True) for n in ("a", "b")],
        name="eng",
        language="English",
        iso639_3="eng",
        token_case="surface",  # noqa: S106 - not a password
    )
    found = package.external_provenance(lexicon, tables, ["a", "b"])
    assert found["unattributed"] == 0
    assert found["sources"]["a"] == {"rows": 3, "changed": 0}
    assert found["sources"]["b"] == {"rows": 1, "changed": 0}


def test_parts_name_files_and_drop_unshipped_dictionaries() -> None:
    entry = {
        "corpus": {"treebank": "UD_X-Y", "part_license": "CC-BY-4.0"},
        "dictionaries": [{"id": "w", "license": "CC-BY-SA-4.0", "members": []}],
        "build": {"entries": {"exact": 3}},
        "license": "CC-BY-4.0",
    }
    runtime = {
        f"xxx/.generations/g/{n}": b""
        for n in (
            "exact.hybrid",
            "guesser.bin",
            "meta.json",
            "neighbours.bin",
            "strings.txt",
            "usual_tags.bin",
        )
    }
    parts = package.table_parts(
        entry, runtime, {"sources": {"w": {"rows": 0, "changed": 0}}}
    )
    assert [(p["part"], p["files"], p["license"]) for p in parts] == [
        ("corpus", ["exact.hybrid", "neighbours.bin", "usual_tags.bin"], "CC-BY-4.0"),
        ("shared", ["guesser.bin", "meta.json", "strings.txt"], "CC-BY-4.0"),
    ]
    assert parts[0]["rows"] == {"exact": 3}
    assert package.license_url("CC-BY-NC-SA-3.0").endswith("/by-nc-sa/3.0/")


def test_a_package_names_the_format_and_the_release_that_reads_it(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(package, "FORMAT_VERSION", 78)
    monkeypatch.setattr(package, "MIN_CORE_RELEASE", "1.23.4")
    train = tmp_path / "train.jsonl"
    choose.write_jsonl(train, [{"tokens": ["mice"], "lemmas": ["mouse"]}])
    row = {
        "iso639_3": "xyz",
        "language": "Toy",
        "mode": "no-lemmas",
        "treebank": None,
        "config": None,
    }
    folder = tmp_path / "build" / "xyz"
    choose.build(folder / "lexicon" / "xyz", row, train, None, [])
    source = {
        "id": "wiktionary-en",
        "members": ["wiktionary-en"],
        "family": "wiktionary",
        "license": "CC-BY-SA-4.0",
        "pairs_sha256": "0" * 64,
    }
    decision = {
        "sources": [source],
        "excluded": [],
        "order": ["wiktionary-en"],
        "options": {},
        "outcome": {"entries": {}},
    }
    (folder / "decision.json").write_text(json.dumps(decision), encoding="utf-8")
    (tmp_path / "packages").mkdir()
    entry = package.package_one("xyz", row, tmp_path, tmp_path, "0" * 40)
    assert entry is not None
    with zipfile.ZipFile(tmp_path / "packages" / entry["wheel"]["name"]) as wheel:
        files = {name.rpartition("/")[2]: wheel.read(name) for name in wheel.namelist()}
    assert b"\nRequires-Dist: udlex (>=1.23.4,<2)\n" in files["METADATA"]
    assert json.loads(files["udlex_dict_xyz.json"])["format_version"] == 78
    assert json.loads(files["SOURCES.json"])["bundle_format"] == 78


def test_new_build_is_scored_against_a_released_catalog(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """One folder plays both releases, so both score the same."""
    train = tmp_path / "train.jsonl"
    train.write_text('{"tokens": ["mice"], "lemmas": ["mouse"]}\n', encoding="utf-8")
    (tmp_path / "bundle").mkdir()
    udlex.build_lexicon(
        str(tmp_path / "bundle" / "xyz"),
        train=str(train),
        dev=None,
        test=None,
        paradigms=[],
        name="xyz",
        language="Toy",
        iso639_3="xyz",
    )
    (tmp_path / "packages").mkdir()
    with tarfile.open(tmp_path / "packages" / "xyz.tar.gz", "w:gz") as packed:
        packed.add(tmp_path / "bundle", "bundle")
    entry = {
        "iso639_3": "xyz",
        "language": "Toy",
        "distribution": "udlex-dict-xyz",
        "archive": {"name": "xyz.tar.gz", "sha256": "0" * 64},
        "corpus": {"treebank": "UD_Toy", "mode": "official", "license": "MIT"},
        "evaluation": "test",
        "dictionaries": [],
        "excluded_sources": [],
        "order": [],
        "selection": {},
    }
    work = {
        "DICTIONARIES.json": {"dictionary_version": "7.8.9", "dictionaries": [entry]},
        "roster.json": {
            "xyz": {"mode": "official", "language": "Toy", "treebank": "UD_Toy"}
        },
        "build/xyz/decision.json": {"order": []},
        "splits/xyz/test.jsonl": {"tokens": ["mice", "x"], "lemmas": ["mouse", "y"]},
        "splits/xyz/dev.jsonl": {"tokens": [], "lemmas": []},
    }
    for name, value in work.items():
        path = tmp_path / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value) + "\n", encoding="utf-8")
    monkeypatch.setattr("sys.argv", ["evaluate.py", *[str(tmp_path)] * 3])
    evaluate.main()
    monkeypatch.setattr("sys.argv", ["report.py", str(tmp_path)])
    report.main()
    text = (tmp_path / "EVALUATION.md").read_text(encoding="utf-8")
    assert "| New | 7.8.9 | Copy | Tokens |" in text
    assert "| 50.00 | 50.00 | 0.00 | 2 |" in text
    assert "1.0.0" not in text


@pytest.mark.parametrize(
    ("previous", "now", "seen"),
    [
        ("official", "official", False),
        ("twofold", "official", True),
        ("official", "twofold", True),
    ],
)
def test_only_a_two_fold_package_has_seen_the_scored_words(
    previous: str, now: str, seen: bool
) -> None:
    entry = {"corpus": {"treebank": "UD_Toy", "mode": previous}}
    assert evaluate.saw(entry, "UD_Toy", now) == seen
    assert not evaluate.saw(entry, "UD_Other", now)
    assert not evaluate.saw({"corpus": None}, "UD_Toy", now)


def test_comparison_leaves_out_dictionaries_that_saw_the_scored_words() -> None:
    row = {"mode": "twofold", "dictionaries": [], "tokens": 4, "new": 3, "copy": 2}
    rows = [
        row | {"old": 4, "old_saw_evaluation": True},
        row | {"old": 2, "old_saw_evaluation": False},
    ]
    compared = evaluate.summarize(rows)["two-fold"]["with_previous"]
    assert compared["languages"] == 1
    assert (compared["new_better"], compared["new_worse"]) == (1, 0)


def test_dagger_marks_a_test_language_without_unseen_dev_sentences() -> None:
    """Training holds every document of the Khoekhoe dev split."""
    catalog = pages.read_json(pages.CATALOG / "DICTIONARIES.json")["dictionaries"]
    marks = {entry["iso639_3"]: pages.scored_on(entry) for entry in catalog}
    assert (marks["eng"], marks["naq"], marks["kaz"]) == ("test", "test†", "test†")


def test_language_table_marks_packages_that_only_copy() -> None:
    """Only the builds of the halves of ``aaa`` kept their tables."""
    scored = [("aaa", "twofold", 3), ("bbb", "twofold", 2), ("ccc", "official", 3)]
    catalog = [
        {
            "iso639_3": iso,
            "language": "Toy",
            "distribution": f"udlex-dict-{iso}",
            "license": "MIT",
            "dictionary_version": "1.0.0",
            "evaluation": {"twofold": "two-fold", "official": "test"}[mode],
            "corpus": {"treebank": "UD_Toy", "splits": {"dev": {"tokens": 1}}},
            "build": {"variant": "identity" if mode == "twofold" else "full"},
            "wheel": {"size": 1},
        }
        for iso, mode, _ in scored
    ]
    evaluation = {
        "languages": [
            {"iso639_3": iso, "mode": mode, "tokens": 4, "new": hits, "copy": 2}
            for iso, mode, hits in scored
        ],
        "summary": {
            "official": {"languages": 1, "macro": {"new": 75.0}},
            "two-fold": {"languages": 2, "macro": {"new": 62.5}},
        },
    }
    page = pages.languages_page(catalog, evaluation)
    assert "| 75.00 | 50.00 | 4 | 2-fold‡ | MIT | `udlex-dict-aaa` |" in page
    assert "| 50.00 | 50.00 | 4 | 2-fold | MIT | `udlex-dict-bbb` |" in page
    assert "**2-fold‡** (1 languages)" in page
    catalog[0]["build"] = {"variant": "full"}
    assert "‡" not in pages.languages_page(catalog, evaluation)
