"""Public API, token casing, context keys and diagnostics."""

from __future__ import annotations

import copy
import itertools
import json
import operator
import random
import re
import subprocess
import sys
import sysconfig
import threading
import time
import warnings
from functools import partial
from pathlib import Path
from typing import TYPE_CHECKING, Any

import pytest

import udlex

if TYPE_CHECKING:
    from collections.abc import Callable, Iterator, Sequence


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


def test_the_building_example_runs_twice(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    guide = Path(__file__).parents[1] / "docs" / "building-dictionaries.md"
    (example,) = re.findall(
        r"```python\n(.*?)```", guide.read_text(encoding="utf-8"), re.DOTALL
    )
    monkeypatch.chdir(tmp_path)
    for _ in range(2):
        exec(compile(example, guide, "exec"), {})  # noqa: S102 - our own guide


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


class _Word(str):
    """A token whose class may say anything about its text."""

    __slots__ = ()


def test_a_str_of_any_kind_is_read_letter_by_letter(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    """Python keeps one, two or four bytes to a letter, by the widest one."""
    alphabets = (
        "abyz019-'",
        "az\x80éßÿ",
        "ž\u0100жщ\u07ff",
        "azéžж",
        "\u0800漢語ไ\uffffza é",
        "\U00010000𐌲\U0010ffff語жa",
    )
    generator = random.Random(1)  # noqa: S311 - no secret
    words = {
        "".join(generator.choices(alphabet, k=length)).strip()
        for alphabet in alphabets
        for length in [*range(1, 20), *range(30, 36), 64, 65, 300] * 3
    }
    forms = {word: f"{word}*" for word in sorted(words - {""})}
    write_lexicon(
        tmp_path / "xx_kinds",
        name="xx_kinds",
        iso639_3="xxa",
        language="Kinds",
        forms=forms,
    )
    lexicon = udlex.load(tmp_path, "xxa")
    lemmas = list(forms.values())
    for kind in (str, _Word, str):
        tokens = [kind("".join(word)) for word in forms]
        infos = lexicon.lemmatize(tokens, info=True)
        assert lexicon.lemmatize(tokens) == lemmas
        assert [info.lemma for info in infos] == lemmas
        assert [lexicon.lemma(token) for token in tokens] == lemmas
        assert lexicon.lemmatize_many([[token] for token in tokens]) == [
            [lemma] for lemma in lemmas
        ]
    assert lexicon.lemmatize(["", _Word(), "\0"]) == ["", "", "\0"]
    long = ["ж", "ж" * 5_000, "ж"]
    assert lexicon.lemmatize(long, protected=[True] * 3) == long


def test_a_token_that_is_no_text_is_refused_wherever_it_stands(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    """The error is Python's own; the list, and the strings in it, stay as they were."""
    lexicon = udlex.load(_bundle(tmp_path, write_lexicon), "rus")
    refused: list[tuple[Any, type[Exception]]] = [
        (None, TypeError),
        (b"cats", TypeError),
        ("\ud800", UnicodeEncodeError),
        ("жук\udfff", UnicodeEncodeError),
        ("𐌲\ud83d\ude00", UnicodeEncodeError),
        (_Word("\ud800"), UnicodeEncodeError),
    ]
    for token, error in refused:
        with pytest.raises(error):
            lexicon.lemma(token)
        for length, place in ((1, 0), (200, 100), (17_000, 16_384), (17_000, 16_999)):
            tokens: Any = ["Котами".lower() for _ in range(length)]
            tokens[place] = token
            before, held = list(tokens), sys.getrefcount(tokens[place // 2])
            for ask in (lexicon.lemmatize, lambda row: lexicon.lemmatize_many([row])):
                with pytest.raises(error):
                    ask(tokens)
            assert all(map(operator.is_, tokens, before))
            now = sys.getrefcount(tokens[place // 2])
            assert length == 1 or now == held


@pytest.mark.skipif(
    sys.platform != "linux" or bool(sysconfig.get_config_var("Py_GIL_DISABLED")),
    reason="limits the address space, of which Python without a GIL reserves 1 GB",
)
def test_a_word_without_the_memory_for_it_is_an_error(
    tmp_path: Path, write_lexicon: Callable[..., None]
) -> None:
    """The process goes on, and so does the lexicon."""
    bundle = _bundle(tmp_path, write_lexicon)
    code = """
import resource, sys
import udlex
lexicon = udlex.load(sys.argv[1], "rus")
word, limit = "ж" * 60_000_000, resource.getrlimit(resource.RLIMIT_AS)
with open("/proc/self/statm") as pages:
    used = int(pages.read().split()[0]) * resource.getpagesize()
resource.setrlimit(resource.RLIMIT_AS, (used + 60_000_000, limit[1]))
for ask in (lexicon.lemma, lambda one: lexicon.lemmatize([one])):
    try:
        ask(word)
    except MemoryError:
        print("no memory")
resource.setrlimit(resource.RLIMIT_AS, limit)
print(lexicon.lemma("котами"))
"""
    done = subprocess.run(  # noqa: S603 - this Python
        [sys.executable, "-c", code, str(bundle)],
        capture_output=True,
        text=True,
        check=False,
    )
    assert (done.returncode, done.stdout) == (0, "no memory\nno memory\nкот\n"), done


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


def learned_russian(
    path: Path,
    *words: dict[str, list[str]],
    paradigms: Sequence[tuple[str, Path, bool, bool]] = (),
) -> Path:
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
    rows = [verb, verb, verb, noun, noun, *words]
    train = path.with_suffix(".jsonl")
    train.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
    udlex.build_lexicon(
        path,
        train=train,
        dev=None,
        test=None,
        paradigms=paradigms,
        name=path.name,
        language="Russian",
        iso639_3="rus",
        context_keys=True,
    )
    return path


@pytest.fixture
def ambiguous(tmp_path: Path) -> Path:
    return learned_russian(tmp_path / "ru_context")


def test_a_long_text_gets_the_answers_that_its_words_get_alone(tmp_path: Path) -> None:
    """Large enough tables remember the last words and look others up together."""
    letters = "бвгдклмнпрст"
    parts = itertools.product(letters, letters, letters, "ку")
    stems = [f"{a}о{b}а{c}{d}" for a, b, c, d in parts]
    words = [stem + ending for stem in stems for ending in ("", "ами", "овавшими")]
    lemmas = [stem for stem in stems for _ in range(3)]
    outside = tmp_path / "outside.tsv"
    outside.write_text("".join(f"{word}ющий\t{word}ить\n" for word in words), "utf-8")
    path = learned_russian(
        tmp_path / "ru_large",
        {"tokens": words, "lemmas": lemmas, "upos": ["NOUN"] * len(words)},
        paradigms=[("outside", outside, False, False)],
    )
    text = []
    for index, word in enumerate(words):
        # A soft hyphen: the corpus table has the word in another spelling.
        ambiguous = ("стали", "СТАЛИ", "ста\u00adли")[index % 4 % 3]
        text += [("Из", "Они", "и")[index % 3], ambiguous]
        text += [word, word.capitalize(), words[index // 7]]
        text += [f"{word}ющийся", f"{words[index // 5]}ющий"]
    mask = [index % 11 == 0 for index in range(len(text))]
    kept = [index % 13 == 0 for index in range(len(text))]
    udlex.UserDictionary(tmp_path / "user", "rus").set(words[3], "своё", reason="test")
    for opened in (
        partial(udlex.Lexicon, path),
        partial(udlex.Lexicon, path, token_case="surface"),  # noqa: S106 - no password
        partial(udlex.Lexicon, path, user_bundle=tmp_path / "user"),
        partial(udlex.Lexicon, path, use_external=False, use_lower=False),
    ):
        lexicon = opened()
        infos = lexicon.lemmatize(
            text, sentence_initial=mask, protected=kept, info=True
        )
        expected = [info.lemma for info in infos]
        assert {"сталь", "стать", words[0]} <= set(expected)
        rows = list(zip(text, mask, kept, infos, strict=True))
        answer = operator.attrgetter("lemma", "source")
        for word, start, keep, info in rows[::101]:
            place = {"sentence_initial": start, "protected": keep}
            # One that remembers nothing.
            alone = answer(opened().lemma(word, info=True, **place))
            assert answer(info) == alone or info.source is udlex.Source.CONTEXT
            assert answer(lexicon.lemma(word, info=True, **place)) == alone
            assert lexicon.lemma(word, **place) == alone[0]
        for _ in range(3):
            lemmas = lexicon.lemmatize(text, sentence_initial=mask, protected=kept)
            assert lemmas == expected
    assert udlex.Lexicon(path).lemma(f"{words[0]}ющий") == f"{words[0]}ить"


def test_neighbours_and_tags_choose_between_lemmas(ambiguous: Path) -> None:
    lexicon = udlex.Lexicon(ambiguous)
    tokens = ["Из", "стали"]
    assert lexicon.lemma("стали") == "стать"
    assert lexicon.lemmatize(["стали"]) == ["стать"]
    assert lexicon.lemmatize(tokens) == ["из", "сталь"]
    assert lexicon.lemmatize(tokens, context=True) == ["из", "сталь"]
    assert lexicon.lemmatize(tokens, context=False) == ["из", "стать"]
    # It is remembered from here on, and that nobody has asked its neighbours.
    assert lexicon.lemma("СТАЛИ") == "стать"
    assert lexicon.lemmatize(["Из", "СТАЛИ"]) == ["из", "сталь"]
    assert lexicon.lemmatize_many([tokens, ["Они", *tokens[1:]]]) == [
        ["из", "сталь"],
        ["они", "стать"],
    ]
    assert lexicon.lemmatize_many([tokens], context=False) == [["из", "стать"]]
    tags = ["ADP", "NOUN"]
    assert lexicon.lemmatize(tokens, upos=tags, context=False) == ["из", "сталь"]
    assert lexicon.lemmatize(tokens, upos=["ADP", ""], context=False)[1] == "стать"
    for infos in (
        lexicon.lemmatize(tokens, info=True),
        lexicon.lemmatize(tokens, info=True, upos=tags, context=False),
        *lexicon.lemmatize_many([tokens], info=True),
    ):
        assert [info.source.value for info in infos] == ["exact", "context"]
    # Their lemma takes the capital of a token that the corpus has in lower case only.
    surface = udlex.Lexicon(ambiguous, token_case="surface")  # noqa: S106 - no password
    assert surface.lemmatize(["Из", "Стали"]) == ["из", "Сталь"]
    # Граница предложения из маски — край и для соседей.
    assert lexicon.lemmatize(tokens, sentence_initial=[True, True])[1] == "стать"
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
    lexicon = udlex.Lexicon(ambiguous, user_bundle=tmp_path / "user", use_user=False)
    assert lexicon.lemmatize(tokens) == ["из", "сталь"]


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


def test_the_word_but_one_counts_across_the_pieces_of_a_long_batch(
    tmp_path: Path,
) -> None:
    text, lemmas, starts, rows = [], [], [], []
    for tokens, lemma, upos in (
        (["она", "же", "пила"], "пить", ["PRON", "PART", "VERB"]),
        (["эта", "же", "пила"], "пила", ["DET", "PART", "NOUN"]),
        (["пила", "же", "чай"], "пить", ["VERB", "PART", "NOUN"]),
        (["пила", "же", "остра"], "пила", ["NOUN", "PART", "ADJ"]),
        # The lemma of this neighbour would choose the other one.
        (["дома", "пила"], "пить", ["ADV", "VERB"]),
        (["дом", "пила"], "пила", ["ADJ", "NOUN"]),
    ):
        answers = [{"пила": lemma, "дома": "дом"}.get(word, word) for word in tokens]
        rows.append({"tokens": tokens, "lemmas": answers, "upos": upos})
        text += tokens
        lemmas += answers
        starts += [True, *[False] * (len(tokens) - 1)]
    lexicon = udlex.Lexicon(learned_russian(tmp_path / "ru", *rows * 20))
    # Every token of the text once stands at the border of a piece.
    for shift in range(len(text)):
        fill, times = ["же"] * shift, 1_100
        mask = [True] * shift + starts * times
        found = lexicon.lemmatize(fill + text * times, sentence_initial=mask)
        assert found == fill + lemmas * times


@pytest.mark.skipif(sys.version_info < (3, 15), reason="needs lazy imports")
def test_the_import_leaves_user_dictionaries_for_their_first_use() -> None:
    code = (
        "import sys, udlex\n"
        "assert not {'udlex.user_dictionary', 'json', 'tempfile'} & set(sys.modules)\n"
        "assert udlex.user_dictionary.UserEntry is udlex.UserEntry\n"
    )
    subprocess.run([sys.executable, "-c", code], check=True)  # noqa: S603 - fixed argv
