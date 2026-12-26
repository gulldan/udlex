//! Writes an acceptor byte for byte as `fst` 0.4 does, but with all equal nodes
//! joined: the builder of the crate knows only the last 20,000 of them again.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    reason = "a file has fewer than 2^32 bytes and a node 256 transitions; places are masked"
)]

use super::{COMMON, Edges, INDEXED_ABOVE, VERSION};
use crate::sections::mix;

/// Takes the keys of an acceptor in their order.
pub struct AcceptorWriter {
    nodes: Nodes,
    /// The last key, and the nodes along it, which may still get transitions.
    key: Vec<u8>,
    open: Vec<Open>,
    keys: u64,
}

/// A node that is not written yet: whether a key ends there, and its transitions.
#[derive(Default)]
struct Open {
    ends: bool,
    transitions: Vec<(u8, usize)>,
}

/// The nodes written so far.
struct Nodes {
    file: Vec<u8>,
    /// The addresses of all of them by their hashes, zero where there is none.
    register: Vec<u32>,
    count: usize,
}

impl Default for AcceptorWriter {
    fn default() -> Self {
        // The version, and a type that is free to use.
        let file = [VERSION, 0].map(u64::to_le_bytes).concat();
        Self {
            nodes: Nodes {
                file,
                register: vec![0; 1 << 10],
                count: 0,
            },
            key: Vec::new(),
            open: vec![Open::default()],
            keys: 0,
        }
    }
}

impl AcceptorWriter {
    pub fn insert(&mut self, key: &[u8]) -> Result<(), String> {
        if self.keys > 0 && key <= self.key.as_slice() {
            return Err(format!("key {key:?} does not follow {:?}", self.key));
        }
        let shared = key.iter().zip(&self.key).take_while(|(a, b)| a == b);
        let shared = shared.count();
        self.close(shared)?;
        self.key.extend_from_slice(&key[shared..]);
        self.open
            .resize_with(self.open.len().max(key.len() + 1), Open::default);
        self.open[key.len()].ends = true;
        self.keys += 1;
        Ok(())
    }

    /// Writes the nodes behind so many bytes of the last key.
    fn close(&mut self, kept: usize) -> Result<(), String> {
        while self.key.len() > kept {
            let node = &mut self.open[self.key.len()];
            let address = self.nodes.address(node)?;
            node.ends = false;
            node.transitions.clear();
            if let Some(byte) = self.key.pop() {
                self.open[self.key.len()].transitions.push((byte, address));
            }
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<u8>, String> {
        self.close(0)?;
        let root = self.nodes.address(&self.open[0])?;
        let mut file = self.nodes.file;
        file.extend(self.keys.to_le_bytes());
        file.extend((root as u64).to_le_bytes());
        let sum = crc32c(&file);
        file.extend(sum.rotate_right(15).wrapping_add(0xA282_EAD8).to_le_bytes());
        Ok(file)
    }
}

impl Nodes {
    /// Where a node is, which is written unless an equal one was before.
    fn address(&mut self, node: &Open) -> Result<usize, String> {
        if node.ends && node.transitions.is_empty() {
            return Ok(0);
        }
        if self.count * 4 >= self.register.len() * 3 {
            self.grow();
        }
        let transitions = || node.transitions.iter().copied().map(Some);
        let mut place = hash(node.ends, transitions()) as usize;
        loop {
            place &= self.register.len() - 1;
            let address = self.register[place] as usize;
            if address == 0 {
                break;
            }
            let equal =
                |other: Edges| other.ends == node.ends && other.all(&self.file).eq(transitions());
            if Edges::decode(&self.file, address).is_some_and(equal) {
                return Ok(address);
            }
            place += 1;
        }
        self.write(node);
        let address = self.file.len() - 1;
        self.register[place] = u32::try_from(address).map_err(|_| "over four gigabytes")?;
        self.count += 1;
        Ok(address)
    }

    /// Doubles the register. The nodes themselves tell their hashes.
    fn grow(&mut self) {
        let mut register = vec![0; self.register.len() * 2];
        let last = register.len() - 1;
        for &address in self.register.iter().filter(|&&address| address != 0) {
            let Some(node) = Edges::decode(&self.file, address as usize) else {
                continue;
            };
            let mut place = hash(node.ends, node.all(&self.file)) as usize;
            while register[place & last] != 0 {
                place += 1;
            }
            register[place & last] = address;
        }
        self.register = register;
    }

    fn write(&mut self, node: &Open) {
        let start = self.file.len();
        let distance = |&(_, to): &(u8, usize)| if to == 0 { 0 } else { start - to };
        // Zero takes a byte too.
        let bytes = |distance: usize| (distance.max(1).ilog2() / 8 + 1) as usize;
        let transitions = &node.transitions;
        if let ([only], false) = (transitions.as_slice(), node.ends) {
            let mut state = 0xC0;
            if only.1 != start - 1 {
                state = 0x80;
                let size = bytes(distance(only));
                self.file.extend(&distance(only).to_le_bytes()[..size]);
                self.file.push((size as u8) << 4);
            }
            match COMMON.iter().skip(1).position(|&byte| byte == only.0) {
                Some(number) => state |= number as u8 + 1,
                None => self.file.push(only.0),
            }
            self.file.push(state);
            return;
        }
        let size = transitions.iter().map(|to| bytes(distance(to))).max();
        let size = size.unwrap_or(0);
        for to in transitions.iter().rev() {
            self.file.extend(&distance(to).to_le_bytes()[..size]);
        }
        self.file.extend(transitions.iter().rev().map(|to| to.0));
        if transitions.len() > INDEXED_ABOVE {
            let mut index = [u8::MAX; 256];
            for (number, to) in transitions.iter().enumerate() {
                index[usize::from(to.0)] = number as u8;
            }
            self.file.extend(index);
        }
        self.file.push((size as u8) << 4);
        let state = u8::from(node.ends) << 6;
        match transitions.len() {
            number @ 1..64 => self.file.push(state | number as u8),
            256 => self.file.extend([1, state]),
            number => self.file.extend([number as u8, state]),
        }
    }
}

fn hash(ends: bool, transitions: impl Iterator<Item = Option<(u8, usize)>>) -> u64 {
    transitions
        .flatten()
        .fold(u64::from(ends), |state, (byte, to)| {
            mix(state, ((to as u64) << 8) | u64::from(byte))
        })
}

/// The checksum of Castagnoli.
fn crc32c(bytes: &[u8]) -> u32 {
    let table: [u32; 256] = std::array::from_fn(|byte| {
        (0..8).fold(byte as u32, |sum, _| {
            sum >> 1 ^ (sum & 1).wrapping_neg() & 0x82F6_3B78
        })
    });
    !bytes.iter().fold(u32::MAX, |sum, &byte| {
        table[usize::from(sum as u8 ^ byte)] ^ sum >> 8
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::AcceptorWriter;
    use crate::lexicon::table::automaton::tests::sets_of_keys;
    use fst::Streamer as _;

    #[test]
    fn the_bytes_are_those_of_the_crate() {
        for keys in sets_of_keys() {
            let mut writer = AcceptorWriter::default();
            for key in &keys {
                writer.insert(key).unwrap();
            }
            let fsa = fst::raw::Fst::new(writer.finish().unwrap()).unwrap();
            fsa.verify().unwrap();
            assert_eq!(fsa.len(), keys.len());
            let mut read = fsa.stream();
            for key in &keys {
                assert_eq!(read.next().unwrap().0, key);
            }
            assert!(read.next().is_none());
            let written = fst::raw::Fst::from_iter_set(&keys).unwrap();
            // Of more nodes the crate knows only the last ones again.
            if keys.len() <= 300 {
                assert!(fsa.as_bytes() == written.as_bytes(), "{keys:?}");
            }
            assert!(fsa.as_bytes().len() <= written.as_bytes().len());
        }
    }

    #[test]
    fn keys_out_of_order_are_refused() {
        for keys in [["b", "a"], ["a", "a"], ["ab", "a"], ["a", ""]] {
            let mut writer = AcceptorWriter::default();
            writer.insert(keys[0].as_bytes()).unwrap();
            assert!(writer.insert(keys[1].as_bytes()).is_err());
        }
    }
}
