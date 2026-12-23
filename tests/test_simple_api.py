"""Public API, token casing, context keys and diagnostics."""

from __future__ import annotations

import copy
import json
import re
import subprocess
import sys
import threading
import time
import warnings
from pathlib import Path
from typing import TYPE_CHECKING, Any

import pytest

import udlex

if TYPE_CHECKING:
    from collections.abc import Callable, Iterator


def _bundle(tmp_path: Path, write_lexicon: Callable[..., None]) -> Path:
    bundle = tmp_path / "bundle"
    write_lexicon(
        bundle / "ru_fixture",
        name="ru_fixture",
        iso639_3="rus",
        language="Russian",
        forms={"котами": "кот", "кошками": "кошка", "собаками": "собака"},
        external={"ладоге": "ладога"},
    )
    return bundle


def test_the_readme_example_runs_twice(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    readme = Path(__file__).resolve().parent.parent / "README.md"
    (example,) = re.findall(
        r"```python\n(.*?)```", readme.read_text(encoding="utf-8"), re.DOTALL
    )
    monkeypatch.chdir(tmp_path)
    for _ in range(2):
        exec(compile(example, readme, "exec"), {})  # noqa: S102 - our own README


def test_a_lexicon_is_its_own_copy(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    """scikit-learn copies a tokenizer, and the lexicon in it, for every fold."""
    lexicon = udlex.load(_bundle(tmp_path, write_lexicon), "rus")
    assert copy.copy(lexicon) is lexicon
    assert copy.deepcopy([lexicon])[0] is lexicon


def test_answers_reuse_string_objects(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    """An unchanged token keeps its object; a repeated table lemma shares one."""
    lexicon = udlex.load(_bundle(tmp_path, write_lexicon), "rus")
    tokens = ["котами", "неизвестное", "кошками", "котами"]
    first = lexicon.lemmatize(tokens)
    second = lexicon.lemmatize(tokens)
    assert first == second == ["кот", "неизвестное", "кошка", "кот"]
    assert lexicon.lemmatize(tuple(tokens)) == first
    assert first[1] is tokens[1]
    # Free-threaded, a shared lemma string would serialise threads on its lock.
    if getattr(sys, "_is_gil_enabled", lambda: True)():
        assert first[0] is first[3] is second[0] is lexicon.lemma("котами")
    assert lexicon.lemmatize(["Котами"], sentence_initial=[True]) == ["кот"]
    assert lexicon.lemma_span("ладоге") == "ладога"


def test_tokens_may_come_in_an_array_or_a_table_column(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    class Column:
        """As in numpy and pandas: not registered as a ``Sequence``."""

        def __init__(self, items: list[str]) -> None:
            self.items = items

        def __len__(self) -> int:
            return len(self.items)

        def __getitem__(self, index: int) -> str:
            return self.items[index]

    lexicon = udlex.load(_bundle(tmp_path, write_lexicon), "rus")
    tokens: Any = Column(["котами", "неизвестное"])
    assert lexicon.lemmatize(tokens) == ["кот", "неизвестное"]
    assert lexicon.lemmatize_many([tokens]) == [["кот", "неизвестное"]]

    class Listing(Column):
        def __getitem__(self, index: int) -> str:
            msg = "taken one by one although the column makes a list"
            raise AssertionError(msg)

    for method in ("tolist", "to_list"):
        listing: Any = Listing([])
        setattr(listing, method, lambda: ["котами", "неизвестное"])
        assert lexicon.lemmatize(listing) == ["кот", "неизвестное"]


def test_deprecated_names_warn_once_and_match_the_new_spelling(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    lexicon = udlex.load(_bundle(tmp_path, write_lexicon), "rus")
    pairs = [
        (
            lambda: lexicon.lemma_with_info("котами"),  # ty: ignore[deprecated]
            lambda: lexicon.lemma("котами", info=True),
        ),
        (
            lambda: lexicon.lemmatize_with_info(["котами"]),  # ty: ignore[deprecated]
            lambda: lexicon.lemmatize(["котами"], info=True),
        ),
        (
            lambda: lexicon.lemma_span_with_info(["котами"]),  # ty: ignore[deprecated]
            lambda: lexicon.lemma_span(["котами"], info=True),
        ),
        (
            lambda: lexicon.lemma_span_text_with_info("котами"),  # ty: ignore[deprecated]
            lambda: lexicon.lemma_span("котами", info=True),
        ),
        (
            lambda: lexicon.lemma_span_text("котами"),  # ty: ignore[deprecated]
            lambda: lexicon.lemma_span("котами"),
        ),
    ]
    for old, new in pairs:
        with warnings.catch_warnings(record=True) as caught:
            warnings.simplefilter("always")
            assert repr(old()) == repr(new())
        # The first call of a process may warn; the deprecated name must never
        # warn twice, because it sits in per-token loops.
        assert all(issubclass(w.category, DeprecationWarning) for w in caught)
        with warnings.catch_warnings(record=True) as again:
            warnings.simplefilter("always")
            old()
        assert again == []


def test_beginner_mistakes_get_actionable_errors(
    tmp_path: Path,
    write_lexicon: Callable[..., None],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    bundle = _bundle(tmp_path, write_lexicon)
    lexicon = udlex.load(bundle, "rus")

    with pytest.raises(TypeError, match="list of tokens, not a str"):
        lexicon.lemmatize("котами собаками")
    with pytest.raises(TypeError, match="apply to a token list"):
        lexicon.lemma_span("котами собаками", 1)
    assert lexicon.lemma_span("котами") == "кот"

    with pytest.raises(FileNotFoundError, match="arguments look swapped"):
        udlex.load("rus", bundle)  # ty: ignore[invalid-argument-type]
    with pytest.raises(OSError, match=r"no lexicon for 'ru' \(did you mean 'rus'\?\)"):
        udlex.load(bundle, "ru")

    monkeypatch.setenv("UDLEX_BUNDLE", str(bundle))
    assert udlex.load("rus").lemma("котами") == "кот"
    with pytest.raises(
        ValueError, match=r"did you mean 'rus'.*pass a bundle directory"
    ):
        udlex.load("Russian")
    with pytest.raises(ValueError, match="is a path, not a language"):
        udlex.load(str(bundle / "ru_fixture"))

    monkeypatch.setenv("UDLEX_USER_BUNDLE", str(tmp_path / "missing-user"))
    with pytest.raises(OSError, match="UDLEX_USER_BUNDLE="):
        udlex.load("rus")


def test_a_linked_dictionary_loads(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    stored = _bundle(tmp_path, write_lexicon) / "ru_fixture"
    linked = tmp_path / "linked"
    linked.mkdir()
    (linked / "ru_fixture").symlink_to(stored, target_is_directory=True)
    assert udlex.load(linked, "rus").lemma("котами") == "кот"


def test_a_missing_dictionary_is_answered_with_the_install_command(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.chdir(tmp_path)
    monkeypatch.delenv("UDLEX_BUNDLE", raising=False)
    with pytest.raises(ValueError, match="run 'udlex install' with an ISO 639-3 code"):
        udlex.load("en")
    # The variable wins over installed dictionaries, so the advice would not work.
    monkeypatch.setenv("UDLEX_BUNDLE", str(tmp_path))
    with pytest.raises(ValueError, match="Please pass a bundle directory"):
        udlex.load("en")


def test_without_external_disables_its_lowercase_retry_too(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    bundle = _bundle(tmp_path, write_lexicon)
    assert udlex.load(bundle, "rus").lemma("ЛАДОГЕ", info=True).source is (
        udlex.Source.EXTERNAL_LOWER
    )
    for without in (
        udlex.load(bundle, "rus", use_external=False),
        udlex.Lexicon(str(bundle / "ru_fixture"), use_external=False),
    ):
        for token in ("ЛАДОГЕ", "ладоге"):
            assert without.lemma(token, info=True).source is udlex.Source.IDENTITY


def test_lemmatize_many_equals_one_call_per_sentence(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    lexicon = udlex.load(_bundle(tmp_path, write_lexicon), "rus")
    sentences = [["Котами", "кошками"], [], ["ЛАДОГЕ", "собаками", "котами"]]
    assert lexicon.lemmatize_many(sentences) == [
        lexicon.lemmatize(sentence) for sentence in sentences
    ]
    assert [
        [repr(row) for row in rows]
        for rows in lexicon.lemmatize_many(sentences, info=True)
    ] == [
        [repr(row) for row in lexicon.lemmatize(sentence, info=True)]
        for sentence in sentences
    ]
    with pytest.raises(TypeError, match="list of tokens, not a str"):
        lexicon.lemmatize_many(["котами кошками"])
    span = ["в", "Ладоге", "и", "котами"]
    assert lexicon.lemma_span(span, 1, 2) == lexicon.lemma_span(["Ладоге"])
    for bounds in ((3, 9), (2, 2), (-1,), (0, -1)):
        with pytest.raises(ValueError, match="out of bounds"):
            lexicon.lemma_span(span, *bounds)


def test_a_long_batch_is_answered_piece_by_piece(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    lexicon = udlex.load(
        _bundle(tmp_path, write_lexicon),
        "rus",
        token_case="surface",  # noqa: S106 - не пароль
    )
    assert lexicon.lemmatize(["Котами"] * 40_000) == ["кот"] + ["Кот"] * 39_999
    starts = [row % 3 == 0 for row in range(40_000)]
    protected = [row % 5 == 0 for row in range(40_000)]
    assert lexicon.lemmatize(
        ["Котами"] * 40_000, sentence_initial=starts, protected=protected
    ) == [
        lexicon.lemma("Котами", sentence_initial=start, protected=kept)
        for start, kept in zip(starts, protected, strict=True)
    ]

    token, alive = "Котами".lower(), []

    def sentences() -> Iterator[list[str]]:
        for _ in range(4_000):
            alive.append(sys.getrefcount(token))
            yield [token] * 10

    corpus: Any = sentences()
    assert lexicon.lemmatize_many(corpus) == [["кот"] * 10] * 4_000
    assert max(alive) < 20_000


def test_a_long_batch_does_not_wait_for_a_busy_thread_at_every_piece(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    lexicon = udlex.load(_bundle(tmp_path, write_lexicon), "rus")
    tokens, busy = ["котами"] * 400_000, True

    def compute() -> None:
        while busy:
            pass

    other, interval = threading.Thread(target=compute), sys.getswitchinterval()
    # The other thread gives the interpreter back after 0.1 s; the batch has 25 pieces.
    sys.setswitchinterval(0.1)
    other.start()
    try:
        started = time.perf_counter()
        lexicon.lemmatize(tokens)
        taken = time.perf_counter() - started
    finally:
        busy = False
        sys.setswitchinterval(interval)
        other.join()
    assert taken < 1.5


def test_stamped_surface_recases_tokens_and_the_override_wins(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    lexicon = tmp_path / "uk_test"
    write_lexicon(
        lexicon,
        name="uk_test",
        iso639_3="ukr",
        language="Ukrainian",
        forms={"у": "у"},
        external={"рівненщини": "рівненщина"},
        token_case="surface",  # noqa: S106 - не пароль
    )
    tokens = ["у", "Рівненщини"]
    stamped = udlex.Lexicon(str(lexicon))
    assert stamped.lemmatize(tokens) == ["у", "Рівненщина"]
    # В начале предложения заглавная — не имя по позиции.
    assert stamped.lemmatize(tokens[1:]) == ["рівненщина"]
    for override, expected in (("keep", "рівненщина"), ("surface", "Рівненщина")):
        lemmas = udlex.Lexicon(str(lexicon), token_case=override).lemmatize(tokens)
        assert lemmas == ["у", expected]
    with pytest.raises(ValueError, match="token_case"):
        udlex.Lexicon(str(lexicon), token_case="title")  # noqa: S106 - не пароль


def test_path_objects_are_taken_wherever_a_path_is(tmp_path: Path) -> None:
    words = tmp_path / "words.tsv"
    words.write_text("cats\tcat\n", encoding="utf-8")
    udlex.build_lexicon(
        tmp_path / "eng",
        train=None,
        dev=tmp_path / "absent.jsonl",
        test=None,
        paradigms=[("words", words, False, False)],
        name="eng",
        language="English",
        iso639_3="eng",
    )
    udlex.UserDictionary(tmp_path / "user", "eng").set("mice", "mouse", reason="test")
    lexicon = udlex.Lexicon(tmp_path / "eng", user_bundle=tmp_path / "user")
    assert lexicon.lemmatize(["cats", "mice"]) == ["cat", "mouse"]


@pytest.fixture
def ambiguous(tmp_path: Path) -> Path:
    """A lexicon that has learned when `стали` is a verb and when a noun."""
    verb = {
        "tokens": ["Они", "стали", "ждать"],
        "lemmas": ["они", "стать", "ждать"],
        "upos": ["PRON", "VERB", "VERB"],
    }
    noun = {
        "tokens": ["Из", "стали"],
        "lemmas": ["из", "сталь"],
        "upos": ["ADP", "NOUN"],
    }
    train = tmp_path / "train.jsonl"
    train.write_text(
        "".join(json.dumps(row) + "\n" for row in [verb, verb, verb, noun, noun]),
        encoding="utf-8",
    )
    udlex.build_lexicon(
        tmp_path / "ru_context",
        train=train,
        dev=None,
        test=None,
        paradigms=[],
        name="ru_context",
        language="Russian",
        iso639_3="rus",
        context_keys=True,
    )
    return tmp_path / "ru_context"


def test_neighbours_and_tags_choose_between_lemmas(ambiguous: Path) -> None:
    lexicon = udlex.Lexicon(ambiguous)
    tokens = ["Из", "стали"]
    assert lexicon.lemma("стали") == "стать"
    assert lexicon.lemmatize(tokens) == ["из", "сталь"]
    assert lexicon.lemmatize(tokens, context=True) == ["из", "сталь"]
    assert lexicon.lemmatize(tokens, context=False) == ["из", "стать"]
    assert lexicon.lemmatize_many([tokens, ["Они", *tokens[1:]]]) == [
        ["из", "сталь"],
        ["они", "стать"],
    ]
    assert lexicon.lemmatize_many([tokens], context=False) == [["из", "стать"]]
    tagged = {"upos": ["ADP", "NOUN"], "context": False}
    assert lexicon.lemmatize(tokens, **tagged) == ["из", "сталь"]
    assert lexicon.lemmatize(tokens, upos=["ADP", ""], context=False)[1] == "стать"
    for infos in (
        lexicon.lemmatize(tokens, info=True),
        lexicon.lemmatize(tokens, info=True, **tagged),
        *lexicon.lemmatize_many([tokens], info=True),
    ):
        assert [info.source.value for info in infos] == ["exact", "context"]
    # Граница предложения из маски — край и для соседей.
    sentence = ["Они", "стали", "ждать"]
    assert lexicon.lemmatize(sentence)[1] == "стать"
    split = lexicon.lemmatize(sentence, sentence_initial=[True, False, True])
    assert split[1] == "сталь"
    with pytest.raises(ValueError, match="upos has 1 items, expected 2"):
        lexicon.lemmatize(tokens, upos=["NOUN"])


def test_neighbours_change_no_answer_that_somebody_asked_for(
    ambiguous: Path, tmp_path: Path
) -> None:
    tokens = ["Из", "стали"]
    lexicon = udlex.Lexicon(ambiguous)
    assert lexicon.lemmatize(tokens, protected=[False, True])[1] == "стали"
    udlex.UserDictionary(tmp_path / "user", "rus").set("стали", "ста", reason="test")
    lexicon = udlex.Lexicon(ambiguous, user_bundle=tmp_path / "user")
    assert lexicon.lemmatize(tokens) == ["из", "ста"]
    assert lexicon.lemmatize_many([tokens]) == [["из", "ста"]]


def test_neighbours_reach_over_the_pieces_of_a_long_batch(ambiguous: Path) -> None:
    lexicon = udlex.Lexicon(ambiguous)
    # An odd filler shifts the pair over every border between two pieces.
    tokens = ["Они", *["Из", "стали"] * 25_000]
    mask = [word != "стали" for word in tokens]
    assert (
        lexicon.lemmatize(tokens, sentence_initial=mask)[1:] == ["из", "сталь"] * 25_000
    )
    infos = lexicon.lemmatize(tokens, sentence_initial=mask, info=True)
    assert [info.lemma for info in infos[1:]] == ["из", "сталь"] * 25_000


@pytest.mark.skipif(sys.version_info < (3, 15), reason="needs lazy imports")
def test_the_import_leaves_user_dictionaries_for_their_first_use() -> None:
    code = (
        "import sys, udlex\n"
        "assert not {'udlex.user_dictionary', 'json', 'tempfile'} & set(sys.modules)\n"
        "assert udlex.user_dictionary.UserEntry is udlex.UserEntry\n"
    )
    subprocess.run([sys.executable, "-c", code], check=True)  # noqa: S603 - fixed argv
