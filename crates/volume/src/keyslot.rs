use sha2::{Digest, Sha256};

use crate::{Error, Key, Result};

pub const SLOT_LEN: usize = 128;
const MARKER_LEN: usize = 32;
const VERSION: u8 = 1;

pub const FLAG_LOCKED: u8 = 1;

const MARKER_A: [u8; MARKER_LEN] = *b"\x8a\x13\x5c\xe7\x01\x9f\x44\xd2\x6b\x30\xa8\x7e\xc5\x12\x99\x0f\x3d\xb4\x61\xee\x07\x58\xca\x23\x9b\x76\x10\xfd\x42\x8e\x35\xa1";
const MARKER_B: [u8; MARKER_LEN] = *b"\xcb\x40\x08\xa2\x53\xca\x0a\x97\x44\x7b\xed\x27\x96\x46\xd8\x43\x76\xe1\x26\xbb\x4f\x0d\x89\x66\xd2\x22\x4f\xaa\x01\xc1\x60\xe0";

const fn marker() -> [u8; MARKER_LEN] {
    let mut out = [0u8; MARKER_LEN];
    let mut index = 0;
    while index < MARKER_LEN {
        out[index] = MARKER_A[index] ^ MARKER_B[index];
        index += 1;
    }
    out
}

pub const EMPTY: [u8; SLOT_LEN] = {
    let marker = marker();
    let mut slot = [0u8; SLOT_LEN];
    let mut index = 0;
    while index < MARKER_LEN {
        slot[index] = marker[index];
        index += 1;
    }
    slot
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filled {
    pub key: Key,
    pub flags: u8,
}

impl Filled {
    pub fn locked(&self) -> bool {
        self.flags & FLAG_LOCKED != 0
    }
}

fn unmask(mask: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"asterune-key-slot-mask")
        .chain_update(mask)
        .finalize()
        .into()
}

fn check(key: &[u8; 32], mask: &[u8]) -> [u8; 16] {
    let digest = Sha256::new()
        .chain_update(b"asterune-key-slot-check")
        .chain_update(key)
        .chain_update(mask)
        .finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

pub fn read(slot: &[u8; SLOT_LEN]) -> Option<Filled> {
    let mut bytes = [0u8; SLOT_LEN];
    for (index, byte) in bytes.iter_mut().enumerate() {
        // SAFETY: `index` is inside `slot`, which lives as long as the call.
        *byte = unsafe { std::ptr::read_volatile(slot.as_ptr().add(index)) };
    }
    if bytes[MARKER_LEN] != VERSION {
        return None;
    }
    let flags = bytes[MARKER_LEN + 1];
    let masked = &bytes[36..68];
    let mask = &bytes[68..100];
    let pad = unmask(mask);
    let mut key = [0u8; 32];
    for index in 0..32 {
        key[index] = masked[index] ^ pad[index];
    }
    (check(&key, mask) == bytes[100..116]).then(|| Filled {
        key: Key::from_bytes(key),
        flags,
    })
}

pub fn fill(key: &Key, flags: u8) -> Result<[u8; SLOT_LEN]> {
    let mut mask = [0u8; 32];
    getrandom::fill(&mut mask)
        .map_err(|error| Error::Key(format!("no random source for the key slot: {error}")))?;
    let pad = unmask(&mask);
    let mut slot = [0u8; SLOT_LEN];
    slot[..MARKER_LEN].copy_from_slice(&marker());
    slot[MARKER_LEN] = VERSION;
    slot[MARKER_LEN + 1] = flags;
    for index in 0..32 {
        slot[36 + index] = key.as_bytes()[index] ^ pad[index];
    }
    slot[68..100].copy_from_slice(&mask);
    slot[100..116].copy_from_slice(&check(key.as_bytes(), &mask));
    Ok(slot)
}

pub fn locate(program: &[u8]) -> Result<usize> {
    let marker = marker();
    let mut found = None;
    let mut from = 0;
    while let Some(at) = find(&program[from..], &marker) {
        let at = from + at;
        if found.is_some() {
            return Err(Error::Slot(
                "this player has more than one key slot; rebuild its template".to_owned(),
            ));
        }
        found = Some(at);
        from = at + 1;
    }
    let at = found.ok_or_else(|| {
        Error::Slot(
            "this player has no key slot, so it cannot play a sealed game; rebuild its template \
             with this engine"
                .to_owned(),
        )
    })?;
    if program.len() < at + SLOT_LEN {
        return Err(Error::Slot("the key slot is cut short".to_owned()));
    }
    if program[at + MARKER_LEN..at + SLOT_LEN]
        .iter()
        .any(|byte| *byte != 0)
    {
        return Err(Error::Slot(
            "this player's key slot is already filled".to_owned(),
        ));
    }
    Ok(at)
}

pub fn patch(program: &mut [u8], key: &Key, flags: u8) -> Result<()> {
    let at = locate(program)?;
    program[at..at + SLOT_LEN].copy_from_slice(&fill(key, flags)?);
    Ok(())
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let first = needle[0];
    let mut from = 0;
    while let Some(offset) = haystack[from..].iter().position(|byte| *byte == first) {
        let at = from + offset;
        if haystack.len() - at < needle.len() {
            return None;
        }
        if &haystack[at..at + needle.len()] == needle {
            return Some(at);
        }
        from = at + 1;
    }
    None
}
