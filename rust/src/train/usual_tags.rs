//! Counts which part of speech each word of a text has most often.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use super::text::{Text, Word};
use crate::lexicon::Bytes;
use crate::neighbours::Neighbours;
use crate::sections::join;
use crate::usual_tags::{LINE, Tag, UsualTags, answer, endings, place};

/// Words that the text has oftener do not show what unknown ones are like.
const RARE: u32 = 3;
/// How many parts of the text get the tags that the rest of it would give them.
const PARTS: usize = 3;
/// Answers in a line, and how many it gets on average.
const ROOM: usize = LINE / 2;
const FILLED: usize = 28;

/// How often each part of speech was seen.
pub type Counts = [u32; Tag::COUNT];

/// The parts of speech of the words of some text.
#[derive(Default)]
struct Counted {
    words: HashMap<u32, Counts>,
    endings: HashMap<u64, Counts>,
}

impl Counted {
    fn of<'a>(text: &Text, words: impl Iterator<Item = &'a Word>) -> Self {
        let mut counted = Self::default();
        for word in words {
            let counts = counted.words.entry(word.text).or_default();
            add(counts, word.tag, 1);
        }
        for (&word, counts) in &counted.words {
            if counts.iter().sum::<u32>() > RARE {
                continue;
            }
            for ending in endings(text.string(word).unwrap_or_default()) {
                let sums = counted.endings.entry(ending).or_default();
                for (sum, count) in sums.iter_mut().zip(counts) {
                    *sum = sum.saturating_add(*count);
                }
            }
        }
        counted
    }

    fn by_ending(&self, word: &str) -> Tag {
        let known = |ending| self.endings.get(&ending).map(most);
        endings(word).map_while(known).last().unwrap_or_default()
    }

    fn tag(&self, text: &Text, word: u32) -> Tag {
        let whole = self.words.get(&word).map(most);
        whole.unwrap_or_else(|| self.by_ending(text.string(word).unwrap_or_default()))
    }

    /// The tables of [`UsualTags`].
    fn table(&self, text: &Text) -> Option<UsualTags> {
        let words = self.words.iter().filter_map(|(&word, counts)| {
            let (word, tag) = (text.string(word)?, most(counts));
            let spare = tag == self.by_ending(word);
            let seen = counts.iter().sum::<u32>();
            Some((spare, Reverse(seen), Neighbours::form_key(word), tag))
        });
        let endings = self.telling(text).into_iter().filter_map(|ending| {
            let tag = most(self.endings.get(&ending)?);
            Some((false, Reverse(0), ending, tag))
        });
        let header = join(&[&[], &[], &[]]).len();
        let padding = vec![0; header.next_multiple_of(LINE).saturating_sub(header)];
        let file = join(&[&padding, &lines(words.collect()), &lines(endings.collect())]);
        UsualTags::open(Bytes::Owned(file))
    }

    /// The endings that have another tag than the next shorter one, and those on the
    /// way to them.
    fn telling(&self, text: &Text) -> HashSet<u64> {
        let mut telling = HashSet::new();
        for &word in self.words.keys() {
            let (mut on_the_way, mut shorter) = (Vec::new(), None);
            for ending in endings(text.string(word).unwrap_or_default()) {
                let Some(tag) = self.endings.get(&ending).map(most) else {
                    break;
                };
                on_the_way.push(ending);
                if shorter != Some(tag) {
                    telling.extend(std::mem::take(&mut on_the_way));
                }
                shorter = Some(tag);
            }
        }
        telling
    }
}

/// Learns the usual tags of the words of a text, and tags it as an unseen one would
/// be, each part by the others. `None` if the text has no tags.
pub fn learn(text: &Text) -> Option<(UsualTags, Vec<Tag>)> {
    let words = text.words();
    if words.iter().all(|word| word.tag == Tag::OTHER) {
        return None;
    }
    let size = words.len().div_ceil(PARTS);
    let mut tags = Vec::with_capacity(words.len());
    for (number, part) in words.chunks(size).enumerate() {
        let others = words.chunks(size).enumerate();
        let others = others.filter(|&(other, _)| other != number);
        let counted = Counted::of(text, others.flat_map(|(_, part)| part));
        let mut known = HashMap::new();
        tags.extend(part.iter().map(|word| {
            let tag = known.entry(word.text);
            *tag.or_insert_with(|| counted.tag(text, word.text))
        }));
    }
    Some((Counted::of(text, words.iter()).table(text)?, tags))
}

pub fn add(counts: &mut Counts, tag: Tag, more: u32) {
    if let Some(count) = counts.get_mut(usize::from(tag.number())) {
        *count = count.saturating_add(more);
    }
}

/// The most frequent tag, the first of several.
pub fn most(counts: &Counts) -> Tag {
    let highest = counts.iter().copied().max().unwrap_or_default();
    let mut tags = (0..).zip(counts);
    let found = tags.find(|&(_, &count)| count == highest);
    found.map_or(Tag::OTHER, |(number, _)| Tag::in_bits(number))
}

/// Whether an answer can be done without, how often the word was seen, its key and
/// its tag.
type Answer = (bool, Reverse<u32>, u64, Tag);

/// Fills lines with answers. The first find room, and the lines do not depend on the
/// order of a hash map.
fn lines(mut answers: Vec<Answer>) -> Vec<u8> {
    answers.sort_unstable_by_key(|&(spare, seen, key, tag)| (spare, seen, key, tag.number()));
    let mut lines = vec![Vec::new(); answers.len().div_ceil(FILLED)];
    let count = lines.len();
    for (_, _, key, tag) in answers {
        let wanted = answer(key, Tag::OTHER);
        if let Some(line) = lines.get_mut(place(key, count))
            && line.len() < ROOM
            && line.iter().all(|held| (held ^ wanted) >> 4 != 0)
        {
            line.push(answer(key, tag));
        }
    }
    let padded = lines.into_iter().flat_map(|mut line| {
        line.resize(ROOM, 0);
        line
    });
    padded.flat_map(u16::to_le_bytes).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::normalization::Casing;

    fn of(usual: &UsualTags, word: &str) -> Tag {
        usual.of(word, Neighbours::form_key(word))
    }

    #[test]
    fn a_word_has_its_usual_tag_and_an_unknown_one_that_of_its_ending() {
        let mut text = Text::new(Casing::Root);
        let words: Vec<(String, &str)> = (0..900)
            .flat_map(|number| [(number, "ость", "NOUN"), (number, "ать", "VERB")])
            .map(|(number, ending, tag)| (format!("{number}{ending}"), tag))
            .collect();
        for (word, tag) in &words {
            text.add([(&**word, None, Some(*tag)), ("в", None, Some("ADP"))].into_iter());
        }
        // Once another tag than its ending has, and once one of its own.
        text.add([("Знать", None, Some("NOUN")), ("в", None, Some("X"))].into_iter());
        let (usual, tags) = learn(&text).unwrap();
        let right = |(word, tag): &&(String, &str)| of(&usual, word) == Tag::named(tag);
        assert!(words.iter().filter(right).count() * 100 > words.len() * 99);
        for (word, tag) in [
            ("знать", "NOUN"),
            ("в", "ADP"),
            ("новость", "NOUN"),
            ("играть", "VERB"),
        ] {
            assert_eq!(of(&usual, word), Tag::named(tag), "{word}");
        }
        assert_eq!(tags.len(), text.words().len());
        assert_eq!(tags.get(1), Some(&Tag::named("ADP")));
        // As an unseen text would have it: the word itself stands nowhere else.
        let once = tags.iter().rev().nth(1);
        assert_eq!(once, Some(&Tag::named("VERB")));

        let mut untagged = Text::new(Casing::Root);
        untagged.add(std::iter::once(("a", None, None)));
        assert!(learn(&untagged).is_none());
    }

    #[test]
    fn a_damaged_file_is_refused_or_gives_some_tag() {
        let mut text = Text::new(Casing::Root);
        text.add([("a", None, Some("DET")), ("b", None, Some("NOUN"))].into_iter());
        let (usual, _) = learn(&text).unwrap();
        let file = usual.file();
        let open = |bytes: &[u8]| UsualTags::open(Bytes::Owned(bytes.to_vec()));
        assert_eq!(of(&open(file).unwrap(), "a"), Tag::named("DET"));
        assert!((0..file.len()).all(|length| open(file.get(..length).unwrap()).is_none()));
        for at in 0..file.len() {
            let mut bytes = file.to_vec();
            *bytes.get_mut(at).unwrap() ^= 0xFF;
            if let Some(usual) = open(&bytes) {
                let _ = of(&usual, "ab");
            }
        }
    }
}
