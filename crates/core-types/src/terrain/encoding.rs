use super::TerrainDecodeError;

pub(super) fn read_byte(bytes: &[u8], offset: &mut usize) -> Result<u8, TerrainDecodeError> {
    let value = *bytes.get(*offset).ok_or(TerrainDecodeError::Truncated)?;
    *offset += 1;
    Ok(value)
}

pub(super) fn read_u32(bytes: &[u8], offset: &mut usize) -> Result<u32, TerrainDecodeError> {
    let raw = bytes
        .get(*offset..*offset + 4)
        .ok_or(TerrainDecodeError::Truncated)?;
    *offset += 4;
    Ok(u32::from_le_bytes(raw.try_into().expect("four bytes")))
}

#[inline]
pub(super) fn read_varint(bytes: &[u8], offset: &mut usize) -> Result<usize, TerrainDecodeError> {
    let mut value = 0usize;
    for shift in (0..35).step_by(7) {
        let byte = read_byte(bytes, offset)?;
        value |= usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(TerrainDecodeError::Truncated)
}

pub(super) fn push_varint(mut value: usize, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

pub(super) const BASE64: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode_public(bytes: &[u8]) -> String {
    base64_encode(bytes)
}

pub fn base64_decode_public(text: &str) -> Option<Vec<u8>> {
    base64_decode(text)
}

pub(super) fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let packed = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(BASE64[(packed >> 18) as usize & 63] as char);
        out.push(BASE64[(packed >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            BASE64[(packed >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            BASE64[packed as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub(super) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut lookup = [u8::MAX; 256];
    for (value, symbol) in BASE64.iter().enumerate() {
        lookup[usize::from(*symbol)] = value as u8;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        if byte == b'=' || byte.is_ascii_whitespace() {
            continue;
        }
        let value = lookup[usize::from(byte)];
        if value == u8::MAX {
            return None;
        }
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}
