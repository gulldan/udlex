//! What an `fst` automaton holds, read with a decoder of our own.
//!
//! `fst` believes the number of keys in the footer and panics on a malformed
//! node and on a number that does not fit a 32-bit address. All of it is
//! settled when a table opens, so that no lookup meets it.

use std::slice::RChunksExact;

use super::Bytes;

/// A node with more transitions than this carries an index of its input bytes.
const INDEXED_ABOVE: usize = 32;

/// One node, its numbers still packed.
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

/// Whether `Fst::new` can take the bytes: of the current version, with a root
/// inside them and a number of keys that fits this system.
pub(in crate::lexicon) fn has_footer(bytes: &[u8]) -> bool {
    if let Some((rest, _checksum)) = bytes.split_last_chunk::<4>()
        && let Some((rest, root)) = rest.split_last_chunk()
        && let Some((_, keys)) = rest.split_last_chunk()
    {
        bytes.first_chunk() == Some(&fst::raw::VERSION.to_le_bytes())
            && usize::try_from(u64::from_le_bytes(*root)).is_ok_and(|root| root < bytes.len())
            && usize::try_from(u64::from_le_bytes(*keys)).is_ok()
    } else {
        false
    }
}

/// How many keys an automaton holds and the largest value of one, or `None` if
/// a node that a key can reach is malformed.
///
/// A node is written after the nodes it leads to, so one pass from the end
/// meets every parent first.
pub(in crate::lexicon) fn measure(fsa: &fst::raw::Fst<Bytes>) -> Option<(usize, u64)> {
    let bytes = fsa.as_bytes();
    // The file ends with the address of the root and a checksum.
    let (root, _) = bytes.last_chunk::<12>()?.split_first_chunk()?;
    let root = usize::try_from(u64::from_le_bytes(*root)).ok()?;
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
