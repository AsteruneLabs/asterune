const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
pub const ID_LEN: usize = 13;

pub fn encode_id(id: u64) -> String {
    let mut out = [0u8; ID_LEN];
    for (index, slot) in out.iter_mut().enumerate() {
        let shift = 5 * (ID_LEN - 1 - index);
        *slot = ALPHABET[((id >> shift) & 31) as usize];
    }
    String::from_utf8(out.to_vec()).expect("the alphabet is ASCII")
}

pub fn decode_id(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() != ID_LEN {
        return None;
    }
    let mut id: u64 = 0;
    for (index, &byte) in bytes.iter().enumerate() {
        let value = match byte.to_ascii_lowercase() {
            b'i' | b'l' => 1,
            b'o' => 0,
            lower => ALPHABET.iter().position(|&c| c == lower)? as u64,
        };
        if index == 0 && value > 15 {
            return None;
        }
        id = (id << 5) | value;
    }
    (id != 0).then_some(id)
}

pub fn derived_id(project_id: &str, scope: &str, path: &str) -> u64 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(project_id.as_bytes());
    hasher.update(&[0]);
    hasher.update(scope.as_bytes());
    hasher.update(&[0]);
    hasher.update(path.as_bytes());
    let digest = hasher.finalize();
    let id = u64::from_le_bytes(digest.as_bytes()[..8].try_into().unwrap());
    if id == 0 || id == u64::MAX { 1 } else { id }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for id in [
            1u64,
            42,
            u64::MAX - 1,
            0x8000_0000_0000_0000,
            0x0123_4567_89ab_cdef,
        ] {
            let text = encode_id(id);
            assert_eq!(text.len(), ID_LEN);
            assert_eq!(decode_id(&text), Some(id), "{text}");
            assert_eq!(decode_id(&text.to_uppercase()), Some(id));
        }
        assert_eq!(encode_id(u64::MAX), "fzzzzzzzzzzzz");
        assert_eq!(decode_id("0000000000000"), None);
        assert_eq!(decode_id("g000000000000"), None, "past 64 bits");
        assert_eq!(decode_id("short"), None);
        assert_eq!(decode_id("000000000000u"), None, "u is not in the alphabet");
    }

    #[test]
    fn derived_ids_depend_on_every_part() {
        let a = derived_id("p", "lobby", "Server/Main");
        assert_eq!(a, derived_id("p", "lobby", "Server/Main"));
        assert_ne!(a, derived_id("q", "lobby", "Server/Main"));
        assert_ne!(a, derived_id("p", "shared", "Server/Main"));
        assert_ne!(a, derived_id("p", "lobby", "Server/Main2"));
        assert_ne!(derived_id("p", "ab", "c"), derived_id("p", "a", "bc"));
    }
}
