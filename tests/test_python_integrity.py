"""Fail-closed readers and native builder inputs."""

from __future__ import annotations

import gc
import hashlib
import json
import os
import re
import time
import weakref
from enum import Enum
from typing import TYPE_CHECKING, cast

import pytest

import udlex
from udlex import _udlex, bundle
from udlex._io import _stable_descriptor, read_bounded_regular, strict_json_loads
from udlex.cli import main

if TYPE_CHECKING:
    from collections.abc import Callable
    from pathlib import Path
    from typing import Any

_ENGLISH_FORMS = (
    ("cars", "car"),
    ("walks", "walk"),
    ("talks", "talk"),
    ("parks", "park"),
    ("marks", "mark"),
    ("Known", "Known"),
)


def _entity_lexicon(
    destination: Path,
    forms: tuple[tuple[str, str], ...] = _ENGLISH_FORMS,
    entities: tuple[tuple[str, str], ...] = (
        ("OpenAI", "OpenAI"),
        ("New York", "New York"),
    ),
    **meta: object,
) -> udlex.Lexicon:
    """Build a source fixture with entities and seal it through the compiler."""
    tables = udlex.build(
        [(form, lemma, False) for form, lemma in forms],
        [("outside", "external")],
        list(entities),
    )
    entries = dict(tables.write_sources(str(destination), "full", (0.0, 0.0)))
    (destination / "meta.json").write_text(
        json.dumps(
            {
                "name": destination.name,
                "language": "English",
                "iso639_3": "eng",
                "source": "test",
                "training_tokens": 1,
                "variant": "full",
                "selected_on": None,
                "max_suffix": 6,
                "format_version": udlex.FORMAT_VERSION,
                "entity_encoding": udlex.ENTITY_ENCODING,
                "entries": entries,
                "traffic": {},
                "gold_tokens": None,
                "accuracy": None,
                "baseline": None,
                "beats_baseline": None,
                **meta,
            }
        ),
        encoding="utf-8",
    )
    udlex.compile_bundle(destination)
    return udlex.Lexicon(str(destination))


def test_source_is_one_exhaustive_enum() -> None:
    expected = [
        (udlex.Source.ENTITY, "entity", True, True),
        (udlex.Source.ENTITY_LOWER, "entity_lower", True, True),
        (udlex.Source.EXACT, "exact", True, True),
        (udlex.Source.LOWER, "lower", True, True),
        (udlex.Source.EXACT_LOWER, "exact_lower", True, True),
        (udlex.Source.EXTERNAL, "external", True, True),
        (udlex.Source.EXTERNAL_LOWER, "external_lower", True, True),
        (udlex.Source.RULE, "rule", False, True),
        (udlex.Source.IDENTITY, "identity", False, False),
        (udlex.Source.PROTECTED, "protected", False, False),
        (udlex.Source.COMPOSED, "composed", False, True),
        (udlex.Source.PHRASE, "phrase", False, True),
        (udlex.Source.USER, "user", True, True),
        (udlex.Source.USER_LOWER, "user_lower", True, True),
        (udlex.Source.CONTEXT, "context", True, True),
    ]

    assert issubclass(udlex.Source, Enum)
    assert list(udlex.Source) == [source for source, *_ in expected]
    for source, value, known, lemmatized in expected:
        assert source.value == value
        assert str(source) == value
        assert udlex.Source(value) is source
        assert source != value
        assert source.is_known() is known
        assert source.is_lemmatized() is lemmatized
    with pytest.raises(ValueError, match="unknown"):
        udlex.Source("unknown")


def test_rich_batch_distinguishes_every_token_fallback_class(tmp_path: Path) -> None:
    _entity_lexicon(tmp_path / "en_provenance")
    lexicon = udlex.Lexicon(str(tmp_path / "en_provenance"), use_entities_lower=True)
    tokens = [
        "cars",
        "CARS",
        "Known",
        "KNOWN",
        "outside",
        "OUTSIDE",
        "zooms",
        "§§§",
        "cars",
        "OpenAI",
        "OPENAI",
    ]
    protected = [False] * len(tokens)
    protected[8] = True
    entities = [False] * len(tokens)
    entities[9:] = [True, True]

    infos = lexicon.lemmatize(tokens, protected=protected, entities=entities, info=True)
    assert [(info.lemma, info.source) for info in infos] == [
        ("car", udlex.Source.EXACT),
        ("car", udlex.Source.EXACT_LOWER),
        ("Known", udlex.Source.EXACT),
        ("Known", udlex.Source.LOWER),
        ("external", udlex.Source.EXTERNAL),
        ("external", udlex.Source.EXTERNAL_LOWER),
        ("zoom", udlex.Source.RULE),
        ("§§§", udlex.Source.IDENTITY),
        ("cars", udlex.Source.PROTECTED),
        ("OpenAI", udlex.Source.ENTITY),
        ("OpenAI", udlex.Source.ENTITY_LOWER),
    ]
    assert [info.lemma for info in infos] == lexicon.lemmatize(
        tokens, protected=protected, entities=entities
    )
    assert infos[7].lemma is tokens[7]
    assert repr(infos[0]) == 'LemmaInfo(lemma="car", source=Source.EXACT)'
    assert all(
        not hasattr(infos[0], field) for field in ("lemmatized", "known", "changed")
    )
    assert lexicon.lemmatize([], info=True) == []

    for name in ("sentence_initial", "protected", "entities"):
        masks: dict[str, Any] = {name: [False]}
        with pytest.raises(ValueError, match=rf"{name} has 1 items, expected 2"):
            lexicon.lemmatize(["cars", "outside"], **masks, info=True)


class _Token(str):
    __slots__ = ("__weakref__", "answer")
    answer: udlex.LemmaInfo | list[str]


def test_a_token_that_keeps_its_answer_is_freed(tmp_path: Path) -> None:
    lexicon = _entity_lexicon(tmp_path / "en_test")
    one, row, listed = (_Token("§§§") for _ in range(3))
    one.answer = lexicon.lemma(one, info=True)
    (row.answer,) = lexicon.lemmatize([row], info=True)
    listed.answer = lexicon.lemmatize([listed])
    seen = [weakref.ref(one), weakref.ref(row), weakref.ref(listed)]
    del one, row, listed
    gc.collect()
    assert [token() for token in seen] == [None, None, None]


def test_entity_protection_provenance_and_batch_masks(tmp_path: Path) -> None:
    lexicon = _entity_lexicon(tmp_path / "en_test")
    lower_entities = udlex.Lexicon(str(tmp_path / "en_test"), use_entities_lower=True)

    assert lexicon.lemma("OpenAI", info=True).source is udlex.Source.IDENTITY
    entity = lexicon.lemma("OpenAI", entity=True, info=True)
    assert (entity.lemma, entity.source) == ("OpenAI", udlex.Source.ENTITY)
    assert lexicon.lemma("OPENAI", entity=True) == "OPENAI"
    ordinary_lower = lower_entities.lemma("OPENAI", info=True)
    assert (ordinary_lower.lemma, ordinary_lower.source) == (
        "OPENAI",
        udlex.Source.IDENTITY,
    )
    assert lower_entities.lemma("OPENAI", entity=True) == "OpenAI"
    assert lower_entities.knows("OPENAI", entity=True)
    assert lexicon.lemma("cars", protected=True) == "cars"
    assert (
        lexicon.lemma("cars", protected=True, info=True).source
        is udlex.Source.PROTECTED
    )
    assert lower_entities.lemmatize(
        ["cars", "OPENAI"], entities=[False, True], protected=[False, False]
    ) == ["car", "OpenAI"]
    assert lower_entities.lemmatize(["OPENAI", "OPENAI"], entities=[False, True]) == [
        "OPENAI",
        "OpenAI",
    ]
    with pytest.raises(ValueError, match="entities has 1 items, expected 2"):
        lexicon.lemmatize(["cars", "OpenAI"], entities=[True])
    with pytest.raises(AttributeError):
        cast("Any", entity).lemma = "changed"


def test_verify_refuses_a_damaged_entity_table(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    root = tmp_path / "en_test"
    _entity_lexicon(root)
    _udlex.prune_bundle(str(root))
    table = bundle.active_directory(root) / "entities.da"
    table.write_bytes(bytes(table.stat().st_size))

    assert main(["--bundle", str(tmp_path), "verify"]) == 1
    assert "entities.da" in capsys.readouterr().out


def test_span_lookup_probes_whole_span_then_token_chain_then_identity(
    tmp_path: Path,
) -> None:
    lexicon = _entity_lexicon(tmp_path / "en_span")

    span = lexicon.lemma_span(["New", "York"], info=True)
    assert (span.lemma, span.source) == ("New York", udlex.Source.ENTITY)
    assert lexicon.lemma_span(["went", "to", "New", "York"], 2, 4) == "New York"

    # The lowercased key needs the same opt-in as `entity=True`.
    lower_entities = udlex.Lexicon(str(tmp_path / "en_span"), use_entities_lower=True)
    assert lower_entities.lemma_span(["NEW", "YORK"]) == "New York"
    assert lexicon.lemma_span(["NEW", "YORK"]) == "NEW YORK"

    # One word falls to the token chain; an unknown multiword span is verbatim.
    single = lexicon.lemma_span(["cars"], info=True)
    assert (single.lemma, single.source) == ("car", udlex.Source.EXACT)
    unknown = lexicon.lemma_span(["Instituto", "Cervantes"], info=True)
    assert (unknown.lemma, unknown.source) == (
        "Instituto Cervantes",
        udlex.Source.IDENTITY,
    )
    assert (
        lexicon.lemma_span(["Rimskij", "Korsakov"], separators=["-"])
        == "Rimskij-Korsakov"
    )
    # A separator changes the probed key.
    assert lexicon.lemma_span(["New", "York"], separators=["  "]) == "New  York"

    guarded = lexicon.lemma_span(["New", "York"], protected=True, info=True)
    assert (guarded.lemma, guarded.source) == ("New York", udlex.Source.PROTECTED)

    with pytest.raises(ValueError, match="empty or out of bounds"):
        lexicon.lemma_span(["New", "York"], 1, 1)
    with pytest.raises(ValueError, match="empty or out of bounds"):
        lexicon.lemma_span(["New", "York"], 0, 3)
    with pytest.raises(ValueError, match="separators has 2 items, expected 1"):
        lexicon.lemma_span(["New", "York"], separators=[" ", " "])
    with pytest.raises(ValueError, match="span surface is empty"):
        lexicon.lemma_span([""])


def test_span_conventions_come_from_metadata_and_overrides_are_gated(
    tmp_path: Path,
) -> None:
    destination = tmp_path / "tr_conventions"
    lexicon = _entity_lexicon(
        destination,
        forms=(("cars", "car"),),
        entities=(("CNN'de", "cnn"), ("Ankara'da", "ankara")),
        language="Turkish",
        iso639_3="tur",
        span_case="verbatim",
        span_multiword="compose",
    )

    # Stamped conventions: verbatim case, and a missed span composed per token.
    verbatim = lexicon.lemma_span(["CNN'de"], info=True)
    assert (verbatim.lemma, verbatim.source) == ("cnn", udlex.Source.ENTITY)
    composed = lexicon.lemma_span(["CNN'de", "Ankara'da"], info=True)
    assert (composed.lemma, composed.source) == ("cnn ankara", udlex.Source.COMPOSED)

    defaults = udlex.Lexicon(
        str(destination), span_case="transfer", span_multiword="identity"
    )
    assert defaults.lemma_span(["CNN'de"]) == "Cnn"
    assert defaults.lemma_span(["CNN'de", "Ankara'da"]) == "CNN'de Ankara'da"

    with pytest.raises(ValueError, match="span_case"):
        udlex.Lexicon(str(destination), span_case="bogus")
    with pytest.raises(ValueError, match="span_multiword"):
        udlex.Lexicon(str(destination), span_multiword="bogus")


def test_strict_json_rejects_duplicates_and_nonfinite_numbers() -> None:
    with pytest.raises(ValueError, match="duplicate JSON key"):
        strict_json_loads('{"outer":{"x":1,"x":2}}', "control.json")
    # `1e400` is well-formed JSON that silently decodes to infinity.
    for payload in ('{"value":NaN}', '{"p": 1e400}', '{"p": -1e400}'):
        with pytest.raises(ValueError, match="non-finite JSON number"):
            strict_json_loads(payload, "control.json")
    assert strict_json_loads('{"p": 1e-400}', "underflow") == {"p": 0.0}
    with pytest.raises(ValueError, match="invalid JSON"):
        strict_json_loads("[" * 100_000, "control.json")


def test_bounded_control_file_reader_rejects_links_and_oversize(
    tmp_path: Path,
) -> None:
    target = tmp_path / "target.json"
    target.write_text("{}", encoding="utf-8")
    linked = tmp_path / "linked.json"
    linked.symlink_to(target)
    with pytest.raises(OSError, match="unsafe"):
        read_bounded_regular(linked, 1024, description="test manifest")
    with pytest.raises(OSError, match="oversized"):
        read_bounded_regular(target, 1, description="test manifest")


@pytest.mark.skipif(os.name == "nt", reason="an open file cannot be replaced there")
@pytest.mark.parametrize("moment", ["open", "read"])
def test_a_control_file_replaced_by_rename_meanwhile_is_read(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, moment: str
) -> None:
    path = tmp_path / "current"
    path.write_text("whole", encoding="utf-8")
    real = getattr(os, moment)

    def replace_first(*arguments: object) -> object:
        staged = tmp_path / "staged"
        staged.write_text("whole", encoding="utf-8")
        staged.replace(path)
        return real(*arguments)

    monkeypatch.setattr(os, moment, replace_first)
    assert read_bounded_regular(path, 1024) == b"whole"


def test_a_link_swapped_in_before_opening_is_refused_without_o_nofollow(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    path = tmp_path / "current"
    path.write_text("whole", encoding="utf-8")
    target = tmp_path / "target"
    target.write_text("other", encoding="utf-8")
    real = os.open

    def swap_first(name: Path, flags: int) -> int:
        path.unlink()
        path.symlink_to(target)
        return real(name, flags)

    monkeypatch.delattr(os, "O_NOFOLLOW", raising=False)  # as on Windows
    monkeypatch.setattr(os, "open", swap_first)
    with pytest.raises(OSError, match="unsafe"):
        read_bounded_regular(path, 1024)


def test_a_hard_link_made_during_a_read_is_not_a_change(tmp_path: Path) -> None:
    target = tmp_path / "target.json"
    target.write_text("{}", encoding="utf-8")
    with _stable_descriptor(target, 1024, "test manifest"):
        time.sleep(0.02)  # longer than one tick of the clock that stamps files
        (tmp_path / "link").hardlink_to(target)


def test_generation_resolver_rejects_whitespace_and_follows_links(
    tmp_path: Path,
) -> None:
    root = tmp_path / "lexicon"
    generation = root / ".generations" / "good"
    generation.mkdir(parents=True)
    (root / "current").write_text(" good\n", encoding="utf-8")
    with pytest.raises(bundle.BundleMetadataError, match="invalid generation"):
        bundle.active_directory(root)

    (root / "current").unlink()
    (root / "current").symlink_to(tmp_path / "pointer")
    with pytest.raises(FileNotFoundError):
        bundle.active_directory(root)

    (tmp_path / "pointer").write_text("linked\n", encoding="utf-8")
    linked = root / ".generations" / "linked"
    linked.symlink_to(generation, target_is_directory=True)
    assert bundle.active_directory(root) == linked


_MEASURED = {
    "gold_tokens": 10,
    "accuracy": 0.8,
    "baseline": 0.7,
    "beats_baseline": True,
}


@pytest.fixture
def active_meta(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> tuple[Path, Path, dict[str, Any]]:
    """A compiled lexicon, its active `meta.json` and that file's payload."""
    lexicon = tmp_path / "xx_meta"
    write_lexicon(
        lexicon,
        name="xx_meta",
        iso639_3="xxa",
        language="Metaish",
        forms={"cats": "cat"},
    )
    path = bundle.active_directory(lexicon) / "meta.json"
    return lexicon, path, json.loads(path.read_text(encoding="utf-8"))


@pytest.mark.parametrize(
    ("mutate", "field", "expected"),
    [
        (lambda meta: meta.update(selected_on="train-cv"), "selected_on", "train-cv"),
        (lambda meta: meta.pop("variant"), "variant", "full"),
        (lambda meta: meta.update(_MEASURED), "beats_baseline", True),
    ],
    ids=["train-cv-selection", "rust-default-variant", "measured"],
)
def test_active_metadata_accepts(
    active_meta: tuple[Path, Path, dict[str, Any]],
    mutate: Callable[[dict[str, Any]], object],
    field: str,
    expected: object,
) -> None:
    lexicon, path, payload = active_meta
    mutate(payload)
    path.write_text(json.dumps(payload), encoding="utf-8")
    assert getattr(bundle.read_meta(lexicon), field) == expected


@pytest.mark.parametrize(
    ("mutate", "message"),
    [
        (lambda meta: meta.update(selected_on="test"), "train-cv"),
        (lambda meta: meta.update(selected_on=[]), "train-cv"),
        (lambda meta: meta["codecs"].update(exact=[]), "invalid codec"),
        (lambda meta: meta.update(traffic={"lower": 10**400}), "invalid traffic"),
        (lambda meta: meta.update(_MEASURED, accuracy=10**400), "between 0 and 1"),
        (lambda meta: meta.update(source=""), "non-empty string"),
        (lambda meta: meta.update(models=[]), "models must be an object"),
        (
            lambda meta: meta.update(models={"guesser.bin": {"size": 1}}),
            "exactly size/sha256",
        ),
        (
            lambda meta: meta["entries"].update(exact=2**64 - 1, lower=1),
            r"aggregate.*u64",
        ),
        (lambda meta: meta.update(_MEASURED, gold_tokens=0), "positive u64"),
        (lambda meta: meta.update(_MEASURED, beats_baseline=None), "present exactly"),
        (lambda meta: meta.update(beats_baseline=False), "present exactly"),
        (lambda meta: meta.update(_MEASURED, beats_baseline=False), "contradicts"),
        (lambda meta: meta.pop("entity_encoding"), r"entity_encoding.*must be rebuilt"),
        (
            lambda meta: meta.update(entity_encoding="legacy-unprefixed-v0"),
            r"entity_encoding.*must be rebuilt",
        ),
    ],
    ids=[
        "test-selection",
        "list-selection",
        "list-codec",
        "huge-traffic",
        "huge-accuracy",
        "empty-source",
        "list-models",
        "undigested-model",
        "u64-aggregate",
        "zero-gold-tokens",
        "half-measured",
        "unmeasured-verdict",
        "contradicted-verdict",
        "no-entity-encoding",
        "legacy-entity-encoding",
    ],
)
def test_active_metadata_rejects(
    active_meta: tuple[Path, Path, dict[str, Any]],
    mutate: Callable[[dict[str, Any]], object],
    message: str,
) -> None:
    lexicon, path, payload = active_meta
    mutate(payload)
    path.write_text(json.dumps(payload), encoding="utf-8")
    with pytest.raises(bundle.BundleMetadataError, match=message):
        bundle.read_meta(lexicon)


def _corpus(path: Path, tokens: list[str], lemmas: list[str], upos: list[str]) -> Path:
    path.write_text(
        json.dumps({"tokens": tokens, "lemmas": lemmas, "upos": upos}) + "\n",
        encoding="utf-8",
    )
    return path


def _build(
    destination: Path,
    **options: Any,  # noqa: ANN401 - forwarded keyword options of build_lexicon
) -> _udlex.Outcome:
    """Build a lexicon from the inputs a test names and nothing else."""
    defaults: dict[str, Any] = {
        "train": None,
        "dev": None,
        "test": None,
        "paradigms": [],
        "name": destination.name,
        "language": "Testish",
        "iso639_3": "xxa",
    }
    return _udlex.build_lexicon(str(destination), **(defaults | options))


def test_no_dev_build_selects_nothing(tmp_path: Path) -> None:
    training = _corpus(
        tmp_path / "train.jsonl",
        [f"stem{index:03d}ies" for index in range(300)],
        [f"stem{index:03d}y" for index in range(300)],
        ["NOUN"] * 300,
    )
    destination = tmp_path / "xx_no_dev"
    outcome = _udlex.build_lexicon(
        str(destination),
        train=str(training),
        dev=str(tmp_path / "absent.dev.jsonl"),
        test=str(tmp_path / "absent.test.jsonl"),
        paradigms=[],
        name="xx_no_dev",
        language="Nodevish",
        iso639_3="xxa",
    )

    assert outcome is not None
    assert (outcome.variant, outcome.selected_on) == ("full", None)
    assert not outcome.tuned_on_dev
    assert outcome.observed_inputs == [
        (
            "corpus",
            "xx_no_dev.train",
            training.stat().st_size,
            hashlib.sha256(training.read_bytes()).hexdigest(),
        )
    ]
    assert bundle.read_meta(destination).selected_on is None
    assert udlex.Lexicon(str(destination)).lemma("stem999ies") == "stem999y"


_PLAIN = {f"word{index:03d}": f"word{index:03d}" for index in range(300)}
_IRREGULAR = {"mice": "mouse", "geese": "goose", "feet": "foot"}


@pytest.mark.parametrize(
    ("text", "table"),
    [(_PLAIN | _IRREGULAR, {}), ({}, _PLAIN | _IRREGULAR), (_PLAIN, _IRREGULAR)],
    ids=["text", "table", "text-and-table"],
)
def test_build_without_dev_answers_every_word_it_was_given(
    tmp_path: Path, text: dict[str, str], table: dict[str, str]
) -> None:
    """Three irregular words are too few to pay off on held-out words."""
    train = _corpus(
        tmp_path / "train.jsonl", [*text], [*text.values()], ["NOUN"] * len(text)
    )
    words = tmp_path / "words.tsv"
    words.write_text(
        "".join(f"{form}\t{lemma}\n" for form, lemma in table.items()),
        encoding="utf-8",
    )
    _udlex.build_lexicon(
        str(tmp_path / "xx_given"),
        train=str(train),
        dev=None,
        test=None,
        paradigms=[("words", str(words), False, False)],
        name="xx_given",
        language="Nodevish",
        iso639_3="xxa",
    )

    lexicon = udlex.Lexicon(str(tmp_path / "xx_given"))
    assert lexicon.lemmatize([*_IRREGULAR]) == [*_IRREGULAR.values()]


def test_own_words_survive_a_dev_split_that_never_uses_them(tmp_path: Path) -> None:
    train = _corpus(
        tmp_path / "train.jsonl", ["cats", "dogs"], ["cat", "dog"], ["NOUN"] * 2
    )
    dev = _corpus(tmp_path / "dev.jsonl", ["cats"], ["cat"], ["NOUN"])
    words = tmp_path / "words.tsv"
    words.write_text("mice\tmouse\n", encoding="utf-8")
    outcome = _udlex.build_lexicon(
        str(tmp_path / "xx_own"),
        train=str(train),
        dev=str(dev),
        test=None,
        paradigms=[("words", str(words), False, False)],
        name="xx_own",
        language="Devish",
        iso639_3="xxa",
    )

    assert (outcome.variant, outcome.selected_on) == ("lookup", "dev")
    # udlex 1.0 would derive another variant from what this dev split measured.
    (stored,) = (tmp_path / "xx_own" / ".generations").glob("*/meta.json")
    meta = json.loads(stored.read_text(encoding="utf-8"))
    assert "selection" not in meta
    assert meta["measured"] == outcome.selection
    (listed,) = udlex.supported_languages(tmp_path)
    assert (listed.selection_accuracy, listed.selection_baseline) == (1.0, 0.0)
    assert listed.is_useful
    lexicon = udlex.Lexicon(str(tmp_path / "xx_own"))
    assert lexicon.lemmatize(["dogs", "mice"]) == ["dog", "mouse"]


def test_text_too_small_to_tune_keeps_the_given_threshold(tmp_path: Path) -> None:
    training = _corpus(tmp_path / "train.jsonl", ["cats"], ["cat"], ["NOUN"])
    outcome = _udlex.build_lexicon(
        str(tmp_path / "xx_small"),
        train=str(training),
        dev=None,
        test=None,
        paradigms=[],
        name="xx_small",
        language="Smallish",
        iso639_3="xxa",
        proper_noun_threshold=2.0,
    )
    assert outcome.thresholds == (0.0, 2.0)


@pytest.mark.parametrize("dev", ["", '{"tokens": ["this", "bus"]}\n'])
def test_word_table_alone_guesses_only_its_own_lemmas(tmp_path: Path, dev: str) -> None:
    unjudging = tmp_path / "dev.jsonl"
    unjudging.write_text(dev, encoding="utf-8")
    plurals = tmp_path / "plurals.tsv"
    plurals.write_text(
        "cats\tcat\ndogs\tdog\ncups\tcup\npens\tpen\nbeds\tbed\nsent\tsend\n",
        encoding="utf-8",
    )
    _udlex.build_lexicon(
        str(tmp_path / "xx_plurals"),
        train=None,
        dev=str(unjudging),
        test=None,
        paradigms=[("plurals", str(plurals), False, False)],
        name="xx_plurals",
        language="Nodevish",
        iso639_3="xxa",
    )

    lexicon = udlex.Lexicon(str(tmp_path / "xx_plurals"))
    assert lexicon.lemmatize(["cats", "sends", "this", "is", "bus"]) == [
        "cat",
        "send",
        "this",
        "is",
        "bus",
    ]


def test_spaces_around_a_table_cell_are_not_part_of_the_word(tmp_path: Path) -> None:
    words = tmp_path / "words.tsv"
    words.write_text(" mice \tmouse \ngeese\u00a0\tgoose\n", encoding="utf-8")
    names = tmp_path / "names.tsv"
    names.write_text(" Parises\tParis \tinflection \n", encoding="utf-8")
    _build(
        tmp_path / "xx_spaces",
        paradigms=[("words", str(words), False, False)],
        entities=[("names", str(names), False)],
    )
    lexicon = udlex.Lexicon(str(tmp_path / "xx_spaces"))
    assert lexicon.lemmatize(["mice", "geese"]) == ["mouse", "goose"]
    assert lexicon.lemma("Parises", entity=True) == "Paris"


@pytest.mark.parametrize(("case", "accuracy"), [("keep", 0.0), ("surface", 1.0)])
def test_reported_accuracy_is_that_of_the_shipped_token_case(
    tmp_path: Path, case: str, accuracy: float
) -> None:
    table = tmp_path / "table.tsv"
    table.write_text("new-yorkers\tnew-yorker\n", encoding="utf-8")
    gold = tmp_path / "test.jsonl"
    gold.write_text(
        '{"tokens": ["two", "New-Yorkers"], "lemmas": [null, "New-Yorker"]}\n',
        encoding="utf-8",
    )
    outcome = _build(
        tmp_path / "xx_case",
        test=str(gold),
        paradigms=[("table", str(table), False, False)],
        token_case=case,
    )
    answers = udlex.Lexicon(str(tmp_path / "xx_case")).lemmatize(["two", "New-Yorkers"])
    assert outcome.accuracy == accuracy == (answers[1] == "New-Yorker")


@pytest.mark.parametrize(
    ("option", "value", "message"),
    [
        ("compound_marker", "xx", 'must be one character, got "xx"'),
        ("span_case", "x", 'must be "transfer" or "verbatim", got "x"'),
        ("span_multiword", "x", 'must be "identity", "compose" or "head", got "x"'),
        ("token_case", "x", 'must be "keep" or "surface", got "x"'),
        ("proper_noun_threshold", 3.5, "must lie in 0.0..=2.0, got 3.5"),
    ],
)
def test_a_wrong_build_option_names_the_accepted_values(
    tmp_path: Path, option: str, value: object, message: str
) -> None:
    with pytest.raises(ValueError, match=f"^{option} {re.escape(message)}$"):
        _build(tmp_path / "xx_option", **{option: value})


def test_an_unknown_variant_names_the_accepted_ones() -> None:
    tables = udlex.build([("cats", "cat", False)], [])
    with pytest.raises(ValueError, match=r'^variant must be "full", .*, got "fulll"$'):
        udlex.score(tables, (0.0, 0.0), "fulll", [])


def test_outcome_selection_mirrors_the_receipt_the_generation_stores(
    tmp_path: Path,
) -> None:
    """`Outcome.selection` equals the stored receipt: hits, NER hits, rivalry."""
    training = _corpus(
        tmp_path / "train.jsonl",
        [".", "walked", "talked", "jumped", "looked"],
        [".", "walk", "talk", "jump", "look"],
        ["PUNCT", "VERB", "VERB", "VERB", "VERB"],
    )
    dev = _corpus(
        tmp_path / "dev.jsonl",
        [".", *(["helped"] * 60)],
        [".", *(["help"] * 60)],
        ["X"] * 61,
    )
    destination = tmp_path / "xx_receipt"
    outcome = _udlex.build_lexicon(
        str(destination),
        train=str(training),
        dev=str(dev),
        test=None,
        paradigms=[],
        name="xx_receipt",
        language="Receiptish",
        iso639_3="xxa",
    )

    assert outcome.variant == "rules"
    receipt = cast("dict[str, Any]", outcome.selection)
    assert receipt is not None
    generation = (destination / "current").read_text(encoding="utf-8").strip()
    meta = json.loads(
        (destination / ".generations" / generation / "meta.json").read_text(
            encoding="utf-8"
        )
    )
    assert receipt == meta["selection"]
    rules_row = receipt["candidates"]["rules"]
    assert rules_row["hits"] == 61
    assert rules_row["discordant"] == 60
    assert rules_row["ner_hits"] == 1
    assert rules_row["rivals"] == {
        "identity": 60,
        "corpus": 60,
        "rules": 0,
        "lookup": 60,
        "full": 0,
    }
    # The extended block does not break opening the bundle.
    assert bundle.read_meta(destination).variant == "rules"
    assert udlex.Lexicon(str(destination)).lemma("helped") == "help"


@pytest.mark.parametrize(
    "mistyped",
    [
        {"train": "no-such-file"},
        {"paradigms": [("terms", "no-such-file", False, False)]},
        {"entities": [("names", "no-such-file", False)]},
    ],
    ids=["corpus", "table", "entities"],
)
def test_a_mistyped_input_is_an_error_not_an_empty_dictionary(
    tmp_path: Path, mistyped: dict[str, Any]
) -> None:
    with pytest.raises(OSError, match="no-such-file"):
        _build(tmp_path / "xxa", **mistyped)
    assert not (tmp_path / "xxa").exists()


@pytest.mark.parametrize(
    ("wrong", "message"),
    [
        ({"name": "xx_terms"}, "must be named like the lexicon"),
        ({"iso639_3": "en"}, "three ASCII lowercase letters"),
        ({"iso639_3": "ENG"}, "three ASCII lowercase letters"),
        ({"language": ""}, "language must be non-empty"),
    ],
)
def test_names_no_reader_would_open_are_refused_before_the_work(
    tmp_path: Path, wrong: dict[str, str], message: str
) -> None:
    with pytest.raises(OSError, match=message):
        _build(tmp_path / "xxa", train="never-opened", **wrong)
    assert not (tmp_path / "xxa").exists()


def test_a_missing_directory_is_reported_before_the_work(tmp_path: Path) -> None:
    with pytest.raises(OSError, match="absent: "):
        _build(tmp_path / "absent" / "xxa", train="never-opened")


@pytest.mark.parametrize("manifest", ["manifest.json", ".manifests"])
def test_a_build_leaves_a_bundle_with_a_manifest_alone(
    tmp_path: Path, manifest: str
) -> None:
    """Its manifest would not match, and every other language would stop loading."""
    (tmp_path / manifest).mkdir()
    with pytest.raises(OSError, match="build into another directory"):
        _build(tmp_path / "xxa", train="never-opened")
    assert not (tmp_path / "xxa").exists()


def test_the_current_directory_is_a_lexicon_like_any_other(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    table = tmp_path / "words.tsv"
    table.write_text("mice\tmouse\n", encoding="utf-8")
    words = [("mine", str(table), False, True)]
    _build(tmp_path / "xxa", paradigms=words)
    monkeypatch.chdir(tmp_path / "xxa")
    here = tmp_path.relative_to(tmp_path)
    assert udlex.Lexicon(here).lemma("mice") == "mouse"
    with pytest.raises(OSError, match="must be named like the lexicon"):
        _build(here, paradigms=words, name="xxb")
    (tmp_path / "manifest.json").mkdir()
    with pytest.raises(OSError, match="build into another directory"):
        _build(here, paradigms=words, name="xxa")
    with pytest.raises(ValueError, match="refusing to prune"):
        udlex.prune_bundle(here)


@pytest.mark.parametrize("content", ["cats\tcat\n", ""])
def test_native_builder_checks_manifest_hash_against_consumed_descriptor(
    tmp_path: Path, content: str
) -> None:
    table = tmp_path / "xxx.tsv"
    table.write_text(content, encoding="utf-8")
    destination = tmp_path / "xx_integrity"

    with pytest.raises(ValueError, match="observed input"):
        _udlex.build_lexicon(
            str(destination),
            train=None,
            dev=None,
            test=None,
            paradigms=[("authenticated", str(table), False, True)],
            name="xx_integrity",
            language="Integrityish",
            iso639_3="xxa",
            expected_inputs=[(str(table), table.stat().st_size, "0" * 64)],
        )

    assert not (destination / "current").exists()


def test_published_files_are_as_readable_as_any_new_file(tmp_path: Path) -> None:
    """Another account reads what this one published, as far as the umask lets it."""
    table = tmp_path / "terms.tsv"
    table.write_text("cats\tcat\ncategorically\tcategorical\n", encoding="utf-8")
    udlex.build_lexicon(
        str(tmp_path / "eng"),
        train=None,
        dev=None,
        test=None,
        paradigms=[("terms", str(table), False, False)],
        name="eng",
        language="English",
        iso639_3="eng",
    )
    udlex.UserDictionary(tmp_path / "user", "eng").init(reason="readable")

    modes = {path: path.stat().st_mode for path in tmp_path.rglob("*")}
    files = {path for path in modes if path.is_file()}
    assert {path for path in files if modes[path] != modes[table]} == set()


def test_a_build_needs_only_the_disk_of_its_bundle(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("TMPDIR", str(tmp_path / "missing"))

    _entity_lexicon(tmp_path / "eng")

    assert (tmp_path / "eng" / "current").exists()


def test_the_same_sources_always_give_the_same_generation(tmp_path: Path) -> None:
    for parent in (tmp_path / "first", tmp_path / "second"):
        parent.mkdir()
        _entity_lexicon(parent / "eng")

    names = {path.read_text(encoding="utf-8") for path in tmp_path.rglob("current")}
    assert len(names) == 1


def test_the_next_writer_clears_the_staging_of_killed_ones(tmp_path: Path) -> None:
    lexicon = tmp_path / "eng"
    _entity_lexicon(lexicon)
    overrides = udlex.UserDictionary(tmp_path / "user", "eng")
    overrides.init(reason="first")
    abandoned = [
        root / ".generations" / ".building-killed"
        for root in (lexicon, tmp_path / "user" / "eng")
    ]
    for staging in abandoned:
        staging.mkdir()
        (staging / "exact.tsv").write_text("half a ta", encoding="utf-8")

    udlex.compile_bundle(lexicon)
    overrides.set("cats", "cat", reason="second")

    kept = {path.name for staging in abandoned for path in staging.parent.iterdir()}
    assert not {name for name in kept if name.startswith(".")}
