//! What an `fst` automaton holds, read with decoders of our own.
//!
//! `fst` believes the number of keys in the footer and panics on a malformed
//! node and on a number that does not fit a 32-bit address. For a map, which the
//! crate reads, all of it is settled when the table opens. The walk through an
//! acceptor checks each read instead, and a node leads only below itself, so that
//! a damaged file ends a walk and never holds it.

use std::slice::RChunksExact;

#[cfg(feature = "train")]
mod write;

#[cfg(feature = "train")]
pub use write::AcceptorWriter;

/// The version of the layout that this module knows; a file begins with it.
const VERSION: u64 = 3;

/// A node with more transitions than this carries an index of its input bytes.
const INDEXED_ABOVE: usize = 32;

/// The input bytes that fit the state of a node, by their numbers; zero says that
/// the byte below has it.
static COMMON: [u8; 64] = *b"\0te/oasripcnw.hlm-du012g=:bf3y5&_4v9678k%?xCDASFIBEjPTzRNM+LOqHG";

/// The eight bytes up to an address, the last one on top.
#[inline]
fn up_to(bytes: &[u8], address: usize) -> Option<u64> {
    let bytes = bytes.get(address.wrapping_sub(7)..)?.first_chunk()?;
    Some(u64::from_le_bytes(*bytes))
}

/// The transitions of a node. Outputs, which an acceptor has none of, are not
/// looked at.
struct Edges {
    /// Whether a key ends here.
    ends: bool,
    number: usize,
    /// The input bytes of the first six, the very first on top.
    inputs: u64,
    /// Where all input bytes end, below an index if there is one, and where the
    /// distances of the targets do, below those.
    inputs_end: usize,
    distances_end: usize,
    /// How many bytes a distance takes; none if the target is right below the node.
    size: usize,
}

#[allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    reason = "no address is below seven, and a node has at most 256 transitions"
)]
impl Edges {
    #[inline]
    fn decode(bytes: &[u8], address: usize) -> Option<Self> {
        let state = up_to(bytes, address)?;
        let field = (state >> 56) as usize & 0x3F;
        // What lies below the state, and below the byte that a zero refers to.
        let apart = usize::from(field == 0);
        let (rest, end) = (state << (8 + 8 * apart), address - apart);
        let size = (rest >> 60) as usize;
        if state >> 63 == 1 {
            let next = state >> 62 == 3;
            let common = u64::from(COMMON[field]) << 56;
            return Some(Self {
                ends: false,
                number: 1,
                inputs: if apart == 1 { state << 8 } else { common },
                inputs_end: end,
                distances_end: if next { end } else { end - 1 },
                size: if next { 0 } else { size },
            });
        }
        let number = match (field, (state >> 48) as u8) {
            (0, 1) => 256,
            (0, number) => usize::from(number),
            _ => field,
        };
        let index = if number > INDEXED_ABOVE { 256 } else { 0 };
        let inputs_end = (end - 1).checked_sub(index)?;
        Some(Self {
            ends: state >> 62 == 1,
            number,
            inputs: rest << 8,
            inputs_end,
            distances_end: inputs_end.checked_sub(number)?,
            size,
        })
    }

    /// The input bytes and the targets in the order of the bytes.
    #[cfg(feature = "train")]
    fn all<'a>(&'a self, bytes: &'a [u8]) -> impl Iterator<Item = Option<(u8, usize)>> + 'a {
        (0..self.number).map(|transition| {
            let input = if self.number <= 6 {
                self.inputs.to_be_bytes()[transition]
            } else {
                *bytes.get(self.inputs_end - 1 - transition)?
            };
            Some((input, self.target(bytes, transition)?))
        })
    }

    /// The target of a transition.
    #[inline]
    fn target(&self, bytes: &[u8], transition: usize) -> Option<usize> {
        let start = self.distances_end.checked_sub(self.number * self.size)?;
        if self.size == 0 {
            return start.checked_sub(1);
        }
        let last = self.distances_end - transition * self.size - 1;
        let unused = u32::try_from(64_usize.checked_sub(8 * self.size)?).ok()?;
        match up_to(bytes, last)? >> unused {
            // The node where a key ends and none goes on is not written.
            0 => Some(0),
            distance => start.checked_sub(usize::try_from(distance).ok()?),
        }
    }

    /// Which transition has an input byte; no less than their number if none has.
    #[inline]
    fn find(&self, bytes: &[u8], input: u8) -> Option<usize> {
        let wanted = u64::from_ne_bytes([input; 8]);
        if self.number <= 6 {
            return Some(first_zero(self.inputs ^ wanted));
        }
        if self.number > INDEXED_ABOVE {
            let place = self.inputs_end + usize::from(input);
            return bytes.get(place).map(|&place| usize::from(place));
        }
        let mut passed = 0;
        while passed < self.number {
            let inputs = up_to(bytes, self.inputs_end.checked_sub(passed + 1)?)?;
            let found = first_zero(inputs ^ wanted);
            passed += found;
            if found < 8 {
                break;
            }
        }
        Some(passed)
    }
}

/// How many bytes lie above the highest one that is zero.
#[inline]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "seven bits and seven bits fit eight"
)]
const fn first_zero(bytes: u64) -> usize {
    const LOW: u64 = u64::from_ne_bytes([0x7F; 8]);
    let zero = !(((bytes & LOW) + LOW) | bytes | LOW);
    zero.leading_zeros() as usize / 8
}

/// Where an input byte leads from a node, if anywhere: always below it.
#[expect(
    clippy::inline_always,
    reason = "behind a call, a look costs up to half as many instructions more"
)]
#[inline(always)]
pub(super) fn step(bytes: &[u8], address: usize, input: u8) -> Option<usize> {
    let edges = Edges::decode(bytes, address)?;
    let transition = edges.find(bytes, input)?;
    if transition >= edges.number {
        return None;
    }
    edges.target(bytes, transition)
}

/// The input byte and the target of a node where no key ends and that has one
/// transition.
#[inline]
pub(super) fn only(bytes: &[u8], address: usize) -> Option<(u8, usize)> {
    let edges = Edges::decode(bytes, address)?;
    if edges.number != 1 || edges.ends {
        return None;
    }
    Some((edges.inputs.to_be_bytes()[0], edges.target(bytes, 0)?))
}

/// One node of a map with the outputs, which [`Edges`] passes over; its numbers are
/// still packed.
struct Node<'a> {
    /// The lowest address of the node; its targets are given as distances from it.
    start: usize,
    distances: RChunksExact<'a, u8>,
    /// The outputs in the order of the distances, or nothing if all are zero.
    outputs: RChunksExact<'a, u8>,
    /// What a key that ends here adds, if one may.
    last: Option<&'a [u8]>,
}

impl<'a> Node<'a> {
    fn decode(bytes: &'a [u8], address: usize) -> Option<Self> {
        if address == 0 {
            return Some(Self {
                start: 0,
                distances: [].rchunks_exact(1),
                outputs: [].rchunks_exact(1),
                last: Some(&[]),
            });
        }
        // The fields lie below the address, the first one on top.
        let mut fields = bytes.get(..=address)?;
        let mut take = |count: usize| {
            let below = fields.len().checked_sub(count)?;
            fields.split_off(below..)
        };
        let state = *take(1)?.first()?;
        // A frequent input byte or a small number of transitions fits the
        // state; zero says that the next byte has it.
        let mut number = usize::from(state & 0x3F);
        if number == 0 {
            number = match *take(1)?.first()? {
                1 => 256,
                byte => usize::from(byte),
            };
        }
        if state >= 0xC0 {
            // One transition without an output, to the node right below.
            return Some(Self {
                start: fields.len(),
                distances: [1].rchunks_exact(1),
                outputs: [].rchunks_exact(1),
                last: None,
            });
        }
        let sizes = *take(1)?.first()?;
        let (distance, output) = (usize::from(sizes >> 4), usize::from(sizes & 0xF));
        let transitions = if state < 0x80 { number } else { 1 };
        if distance > 8 || output > 8 || (distance == 0 && transitions > 0) {
            return None;
        }
        if state < 0x80 {
            let index = take(if transitions > INDEXED_ABOVE { 256 } else { 0 })?;
            let inputs = take(transitions)?;
            if !index.is_empty() && !indexes(index, inputs) {
                return None;
            }
        }
        let distances = take(transitions.saturating_mul(distance))?;
        let outputs = take(transitions.saturating_mul(output))?;
        let last = if (0x40..0x80).contains(&state) {
            Some(take(output)?)
        } else {
            None
        };
        Some(Self {
            start: fields.len(),
            distances: distances.rchunks_exact(distance.max(1)),
            outputs: outputs.rchunks_exact(output.max(1)),
            last,
        })
    }
}

/// Whether an index leads each input byte to its own transition and every other
/// byte to none; one more entry would answer for a key that no walk counts.
fn indexes(index: &[u8], inputs: &[u8]) -> bool {
    let at = |input: u8| index.get(usize::from(input)).copied().map(usize::from);
    inputs
        .iter()
        .rev()
        .enumerate()
        .all(|(transition, &input)| at(input) == Some(transition))
        && index
            .iter()
            .filter(|&&transition| usize::from(transition) < inputs.len())
            .count()
            == inputs.len()
}

/// Reads a packed number of at most eight bytes.
fn unpack(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .rev()
        .fold(0, |number, &byte| (number << 8) | u64::from(byte))
}

/// The address of the root and the number of keys that the end of a file tells, if
/// it is an automaton of the current version.
pub(in crate::lexicon) fn footer(bytes: &[u8]) -> Option<(usize, usize)> {
    let (rest, _checksum) = bytes.split_last_chunk::<4>()?;
    let (rest, root) = rest.split_last_chunk()?;
    let (nodes, keys) = rest.split_last_chunk()?;
    let number = |bytes| usize::try_from(u64::from_le_bytes(bytes)).ok();
    let (root, keys) = (number(*root)?, number(*keys)?);
    let version = u64::from_le_bytes(*nodes.first_chunk()?);
    (version == VERSION && root < nodes.len()).then_some((root, keys))
}

/// How many keys an automaton holds and the largest value of one, or `None` if
/// a node that a key can reach is malformed.
///
/// A node is written after the nodes it leads to, so one pass from the end
/// meets every parent first.
pub(in crate::lexicon) fn measure(fsa: &fst::raw::Fst<impl AsRef<[u8]>>) -> Option<(usize, u64)> {
    let bytes = fsa.as_bytes();
    let (root, _) = footer(bytes)?;
    // For every address, how many ways lead there from the root and the
    // largest sum of outputs on one. No table comes near the end of 32 bits.
    let mut reached = vec![(0_u32, 0_u32); bytes.get(..=root)?.len()];
    *reached.last_mut()? = (1, 0);
    let plus = |sum: u32, output: &[u8]| sum.checked_add(u32::try_from(unpack(output)).ok()?);
    let (mut keys, mut largest) = (0_u32, 0_u32);
    while let Some((ways, sum)) = reached.pop() {
        if ways == 0 {
            continue;
        }
        let mut node = Node::decode(bytes, reached.len())?;
        if let Some(output) = node.last {
            keys = keys.checked_add(ways)?;
            largest = largest.max(plus(sum, output)?);
        }
        for distance in node.distances {
            let address = match usize::try_from(unpack(distance)).ok()? {
                0 => 0,
                distance => node.start.checked_sub(distance)?,
            };
            let target = reached.get_mut(address)?;
            target.0 = target.0.checked_add(ways)?;
            target.1 = target
                .1
                .max(plus(sum, node.outputs.next().unwrap_or_default())?);
        }
    }
    Some((usize::try_from(keys).ok()?, u64::from(largest)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]
mod tests {
    use super::{only, step};
    use crate::sections::mix;
    use std::collections::BTreeSet;

    /// Sets of keys whose automata have nodes of every kind and width.
    pub(super) fn sets_of_keys() -> Vec<BTreeSet<Vec<u8>>> {
        let mut random = 1;
        let mut below = move |count: u64| {
            random = mix(random, 1);
            (random >> 32) % count
        };
        let mut sets = vec![
            BTreeSet::new(),
            BTreeSet::from([Vec::new()]),
            BTreeSet::from([Vec::new(), vec![0]]),
        ];
        for letters in [1, 2, 3, 8, 32, 33, 64, 255, 256] {
            for longest in [1, 2, 3, 9] {
                for keys in [1, 9, 300, 3000] {
                    let mut byte = || u8::try_from(below(letters)).unwrap() ^ b't';
                    let lengths = (0..keys).map(|key| key % (longest + 1));
                    sets.push(
                        lengths
                            .map(|len| (0..len).map(|_| byte()).collect())
                            .collect(),
                    );
                }
            }
        }
        sets
    }

    #[test]
    fn every_step_is_the_one_of_the_crate() {
        for keys in sets_of_keys() {
            let fsa = fst::raw::Fst::from_iter_set(&keys).unwrap();
            let bytes = fsa.as_bytes();
            let mut pending = BTreeSet::from([fsa.root().addr()]);
            while let Some(address) = pending.pop_last() {
                let node = fsa.node(address);
                for byte in 0..=u8::MAX {
                    let found = node.find_input(byte);
                    let target = found.map(|found| node.transition_addr(found));
                    assert_eq!(step(bytes, address, byte), target);
                }
                let one = (node.len() == 1 && !node.is_final()).then(|| node.transition(0));
                assert_eq!(only(bytes, address), one.map(|one| (one.inp, one.addr)));
                pending.extend(node.transitions().map(|transition| transition.addr));
            }
        }
    }
}
