use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Acc([u64; 4]);

impl Acc {
    fn lanes(digest: &[u8; 32]) -> [u64; 4] {
        let (chunks, _) = digest.as_chunks::<8>();
        std::array::from_fn(|index| u64::from_le_bytes(chunks[index]))
    }

    pub fn add(&mut self, digest: &[u8; 32]) {
        for (lane, item) in self.0.iter_mut().zip(Self::lanes(digest)) {
            *lane = lane.wrapping_add(item);
        }
    }

    pub fn remove(&mut self, digest: &[u8; 32]) {
        for (lane, item) in self.0.iter_mut().zip(Self::lanes(digest)) {
            *lane = lane.wrapping_sub(item);
        }
    }

    pub fn bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (chunk, lane) in out.as_chunks_mut::<8>().0.iter_mut().zip(self.0) {
            *chunk = lane.to_le_bytes();
        }
        out
    }
}

impl fmt::Debug for Acc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Acc({})", hex(&self.bytes()[..8]))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StateHash(pub [u8; 32]);

impl StateHash {
    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    pub fn from_hex(text: &str) -> Option<Self> {
        if text.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (index, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
        }
        Some(Self(out))
    }
}

impl fmt::Debug for StateHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "StateHash({})", &self.to_hex()[..16])
    }
}

impl fmt::Display for StateHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 15)] as char);
    }
    out
}

pub fn digest(tag: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key(tag);
    for part in parts {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    *hasher.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acc_ignores_order_and_undoes_removal() {
        let (a, b, c) = (
            digest("t", &[b"a"]),
            digest("t", &[b"b"]),
            digest("t", &[b"c"]),
        );
        let mut one = Acc::default();
        one.add(&a);
        one.add(&b);
        let mut two = Acc::default();
        two.add(&b);
        two.add(&c);
        two.add(&a);
        two.remove(&c);
        assert_eq!(one, two);
    }

    #[test]
    fn state_hash_hex_round_trips() {
        let hash = StateHash(digest("t", &[b"x"]));
        assert_eq!(StateHash::from_hex(&hash.to_hex()), Some(hash));
    }
}
