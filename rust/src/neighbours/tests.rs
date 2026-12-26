#![allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]

use super::layout::{Layout, Spoken, Votes};
use super::*;
use crate::format::words_around;
use crate::normalization::Casing;
use crate::probe::{Batch, NoUser, Options, chosen_beside};
use crate::sections::{hash_table, join, put_number, put_text};
use crate::train::{Tables, Text, Thresholds, Variant, View, learn_neighbours};

/// Learns from words, each with its lemma and the words before and after it.
fn learned(occurrences: &[[&str; 4]]) -> Option<Neighbours> {
    let mut text = Text::new(Casing::Root);
    for &[form, lemma, previous, next] in occurrences {
        let sentence = [(previous, None), (form, Some(lemma)), (next, None)];
        text.add(
            sentence
                .map(|(form, lemma)| (form, lemma, None))
                .into_iter(),
        );
    }
    Some(learn_neighbours(&text, &Tables::default())?.0)
}

fn beside(word: &str, tag: Tag) -> Beside {
    Beside::of(word, Neighbours::form_key(word), tag)
}

fn chosen<'a>(
    model: &'a Neighbours,
    word: &str,
    (previous, next): (&str, &str),
) -> Option<&'a str> {
    let form = model.form(Neighbours::form_key(word))?;
    let question = model.by_slot(form, previous, next).unwrap_or_else(|| {
        let [start, end] = model.edges().unwrap();
        let [previous, next] = [previous, next].map(|word| beside(word, Tag::OTHER));
        Question::Lines([start, previous, next, end])
    });
    model.expect_votes(form, &question);
    model.lemma(form, &question)
}

/// The lemma of the last word of a sentence after one that only its tag is known of.
fn after_unknown<'a>(model: &'a Neighbours, word: &str, tag: &str) -> Option<&'a str> {
    let [start, end] = model.edges()?;
    let around = [start, beside("unknown", Tag::named(tag)), end, end];
    let form = model.form(Neighbours::form_key(word))?;
    model.lemma(form, &Question::Lines(around))
}

#[test]
fn a_file_gives_back_the_votes_it_was_made_of() {
    let names: Vec<String> = (0..400).map(|number| format!("{number:03}")).collect();
    let words = [("one", &["y"][..]), ("three", &["y", "z", "u"])];
    // Every neighbour, and there are enough for many lines, speaks for another
    // lemma or for none, and the start of the sentence for the last.
    let spoken_for = |at: usize, count: usize| (at % (count + 1)).checked_sub(1);
    let votes = |lemma| std::array::from_fn(|at| if lemma == Some(at) { 30 } else { 0 });
    let mut layout = Layout::default();
    for (word, lemmas) in words {
        let by_key = names.iter().enumerate().flat_map(|(at, name)| {
            let [before, _, after, _] = keys([beside(name, Tag::OTHER); 4]);
            [before, after].map(|key| (key, votes(spoken_for(at, lemmas.len()))))
        });
        let mut by_tag = [Votes::default(); LINE];
        *by_tag.get_mut(tag_place(1, Tag::EDGE)).unwrap() = votes(lemmas.len().checked_sub(1));
        let spoken = Spoken {
            lemmas: lemmas.iter().map(|&lemma| (lemma, -20)).collect(),
            by_key: by_key.collect(),
            by_tag,
        };
        layout.put(std::iter::once(word.to_owned()), spoken);
    }
    let model = Neighbours::open(Bytes::Owned(layout.file().unwrap())).unwrap();
    let [start, end] = model.edges().unwrap();
    for (word, lemmas) in words {
        for (at, name) in names.iter().enumerate() {
            let lemma = spoken_for(at, lemmas.len()).and_then(|at| lemmas.get(at));
            assert_eq!(chosen(&model, word, (name, "!")), lemma.copied());
            assert_eq!(chosen(&model, word, ("?", name)), lemma.copied());
        }
        let form = model.form(Neighbours::form_key(word)).unwrap();
        let first = Question::Lines([start, start, beside("!", Tag::OTHER), end]);
        assert_eq!(model.lemma(form, &first), lemmas.last().copied());
        assert_eq!(chosen(&model, word, ("never", "seen")), None);
    }
    assert!(model.form(Neighbours::form_key("two")).is_none());
}

#[test]
fn neighbours_that_differ_only_in_what_an_entry_leaves_out_are_told_apart() {
    let [one, other] = [0x1234_5610, 0x1234_5620];
    let spoken = Spoken {
        lemmas: vec![("y", -20)],
        // The other one only draws level with the usual lemma.
        by_key: vec![(one, [21, 0, 0, 0]), (other, [20, 0, 0, 0])],
        by_tag: [Votes::default(); LINE],
    };
    let mut layout = Layout::default();
    layout.put(std::iter::once("w".to_owned()), spoken);
    let model = Neighbours::open(Bytes::Owned(layout.file().unwrap())).unwrap();
    let form = model.form(Neighbours::form_key("w")).unwrap();
    let after = |key: Key| {
        let unknown = Beside::default();
        let previous = Beside(u64::from(key) << 32);
        model.lemma(
            form,
            &Question::Lines([unknown, previous, unknown, unknown]),
        )
    };
    assert_eq!([after(one), after(other)], [Some("y"), None]);
}

#[test]
fn a_word_that_no_neighbour_sways_is_left_out() {
    let mut met = vec![["w", "x", "a", "b"]; 5000];
    met.push(["w", "y", "a", "b"]);
    assert!(learned(&met).is_none());
    met.extend([["w", "z", "c", "d"]; 40]);
    let model = learned(&met).unwrap();
    assert_eq!(chosen(&model, "w", ("a", "b")), None);
    assert_eq!(chosen(&model, "w", ("c", "d")), Some("z"));
}

#[test]
fn a_word_says_one_thing_before_another_and_another_thing_after_it() {
    let met = [["w", "x", "a", "b"], ["w", "y", "b", "a"]].repeat(20);
    let model = learned(&met).unwrap();
    assert_eq!(chosen(&model, "w", ("a", "b")), None);
    assert_eq!(chosen(&model, "w", ("b", "a")), Some("y"));
}

#[test]
fn the_usual_tag_of_an_unknown_neighbour_chooses() {
    let mut text = Text::new(Casing::Root);
    for number in 0..200 {
        let before = format!("{number}{number}{number}");
        let (tag, lemma) = if number % 2 == 0 {
            ("DET", "x")
        } else {
            ("PRON", "y")
        };
        let sentence = [(&*before, None, Some(tag)), ("w", Some(lemma), None)];
        text.add(sentence.into_iter());
        text.add(
            [(&*before, None, Some(tag)), ("w", Some("x"), None)]
                .into_iter()
                .take(1),
        );
        text.add([(&*before, None, Some(tag)), ("!", None, None)].into_iter());
    }
    let (model, usual) = learn_neighbours(&text, &Tables::default()).unwrap();
    let usual = usual.unwrap();
    assert_eq!(
        usual.of("222", Neighbours::form_key("222")),
        Tag::named("DET")
    );
    let after = |tag| after_unknown(&model, "w", tag);
    assert_eq!([after("DET"), after("PRON")], [None, Some("y")]);
}

#[test]
fn a_rare_word_learns_from_others_that_are_the_same_parts_of_speech() {
    let mut text = Text::new(Casing::Root);
    let mut see = |before: &str, tag, word: &str, lemma: &str, upos| {
        let sentence = [(before, None, Some(tag)), (word, Some(lemma), Some(upos))];
        text.add(sentence.into_iter());
    };
    for number in 0..100 {
        let word = format!("w{number}");
        see("the", "DET", &word, &format!("{word}x"), "NOUN");
        see("we", "PRON", &word, &format!("{word}y"), "VERB");
        see("now", "ADV", &word, &format!("{word}y"), "VERB");
    }
    // It changes as no other word does, and never stood after a pronoun.
    see("the", "DET", "mice", "mouse", "NOUN");
    see("the", "DET", "mice", "mouse", "NOUN");
    see("now", "ADV", "mice", "moss", "VERB");
    let (model, _) = learn_neighbours(&text, &Tables::default()).unwrap();
    let after = |tag| after_unknown(&model, "mice", tag);
    assert_eq!([after("DET"), after("PRON")], [None, Some("moss")]);
}

#[test]
fn a_damaged_file_is_refused_or_says_nothing_wrong() {
    let model = learned(&[["w", "x", "a", "b"], ["w", "y", "c", "d"]]).unwrap();
    let file = model.file();
    let open = |bytes: &[u8]| Neighbours::open(Bytes::Owned(bytes.to_vec()));
    assert!((0..file.len()).all(|length| open(file.get(..length).unwrap()).is_none()));
    for at in 0..file.len() {
        let mut bytes = file.to_vec();
        *bytes.get_mut(at).unwrap() ^= 0xFF;
        if let Some(model) = open(&bytes) {
            let _ = chosen(&model, "w", ("c", "d"));
        }
    }
}

/// What a file of udlex 1.1 holds that knows one ambiguous word, `w`.
fn file_of_udlex_1_1() -> Neighbours {
    let mut forms = Vec::new();
    let form = u32::try_from(forms.len()).unwrap();
    put_number(&mut forms, 2);
    for start in [-20_i32, -30] {
        forms.extend(start.to_le_bytes());
    }
    for lemma in ["y", "z"] {
        put_text(&mut forms, lemma);
    }
    let [before, after, before_ending, after_ending] = by_slot::question(form, "der", "ist");
    let votes = |votes: [i8; 4]| u32::from_le_bytes(votes.map(i8::cast_unsigned));
    let mut said = [
        (before, votes([25, 0, 0, 0])),
        (after, votes([0, 60, 0, 0])),
        (before_ending, votes([-6, 0, 0, 0])),
        (after_ending, votes([0, 40, 0, 0])),
    ];
    let file = join(&[
        &hash_table(&mut [(Neighbours::form_key("w"), form)]),
        &forms,
        &hash_table(&mut said),
    ]);
    Neighbours::open(Bytes::Owned(file)).unwrap()
}

#[test]
fn a_file_of_udlex_1_1_goes_on_answering() {
    let model = file_of_udlex_1_1();
    assert!(model.edges().is_none());
    assert_eq!(chosen(&model, "w", ("der", "hat")), None);
    assert_eq!(chosen(&model, "w", ("die", "ist")), Some("z"));
    assert_eq!(chosen(&model, "w", ("die", "mist")), Some("z"));
    assert_eq!(chosen(&model, "w", ("oder", "war")), None);
}

/// What stands for the edge of a sentence or for an unknown word means the same as a
/// token of a text, whichever way the word beside it is asked.
#[test]
fn a_sentence_chooses_as_each_of_its_words_alone() {
    let mut text = Text::new(Casing::Root);
    for number in 0..200 {
        let name = format!("{number}{number}{number}");
        let the = (&*name, None, Some("DET"));
        text.add([the, ("w", Some("y"), Some("NOUN"))].into_iter());
        text.add([("w", Some("x"), Some("VERB")), the].into_iter());
        text.add([("!", None, Some("PUNCT")), ("w", Some("x"), Some("VERB"))].into_iter());
    }
    let (lines, tags) = learn_neighbours(&text, &Tables::default()).unwrap();
    let mut tables = Tables::default();
    tables.exact.insert("w".to_owned(), "x".to_owned());
    let view = |model, tags| {
        View::new(&tables, Thresholds::default(), Variant::Full).with_neighbours(Some(model), tags)
    };
    let slots = file_of_udlex_1_1();
    let words = ["", SENTENCE_START, SENTENCE_END, "der", "ist", "222", "!"];
    for (view, expected) in [
        (
            view(&lines, tags.as_ref()),
            [("222", "!", "y"), ("", "!", "x")],
        ),
        (
            view(&slots, None),
            [("die", "ist", "z"), ("ist", "die", "x")],
        ),
    ] {
        let both = |tokens: &[&str], at: usize| {
            let batch = Batch {
                tables: &view,
                user: &NoUser,
                recent: None,
                tokens,
                beside: true,
                surface: None,
                row: |index| (index == 0, Options::default()),
            };
            let around = || words_around(tokens, at, |index| index == 0);
            let alone = chosen_beside(&view, "w", around).unwrap_or("x");
            let lemma = batch.lemmas().get(at).map(ToString::to_string);
            assert_eq!(lemma.as_deref(), Some(alone), "{tokens:?}");
            alone.to_owned()
        };
        for (previous, next, lemma) in expected {
            assert_eq!(both(&[previous, "w", next], 1), lemma);
        }
        for beyond in words {
            for previous in words {
                for next in words {
                    both(&[beyond, previous, "w", next, beyond], 2);
                    both(&[previous, "w", next], 1);
                    both(&["w", next, beyond], 0);
                    both(&[beyond, previous, "w"], 2);
                }
            }
        }
    }
}
