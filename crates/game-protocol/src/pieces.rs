use std::collections::HashMap;

use crate::{ServerMessage, encode};

pub const PIECE_BYTES: usize = 128 * 1024;

pub const MAX_PIECED_BYTES: usize = 256 * 1024 * 1024;

pub fn split(payload: Vec<u8>, lane: u8) -> Vec<Vec<u8>> {
    if payload.len() <= PIECE_BYTES {
        return vec![payload];
    }
    let count = payload.len().div_ceil(PIECE_BYTES) as u32;
    payload
        .chunks(PIECE_BYTES)
        .enumerate()
        .filter_map(|(index, bytes)| {
            encode(&ServerMessage::Piece {
                lane,
                index: index as u32,
                count,
                bytes: bytes.to_vec(),
            })
            .ok()
        })
        .collect()
}

#[derive(Debug, Default)]
pub struct Pieces {
    lanes: HashMap<u8, Partial>,
}

#[derive(Debug)]
struct Partial {
    next: u32,
    count: u32,
    bytes: Vec<u8>,
}

impl Pieces {
    pub fn accept(
        &mut self,
        lane: u8,
        index: u32,
        count: u32,
        bytes: Vec<u8>,
    ) -> Result<Option<Vec<u8>>, &'static str> {
        if count == 0 || index >= count {
            self.lanes.remove(&lane);
            return Err("a message piece is out of its range");
        }
        if index == 0 {
            self.lanes.insert(
                lane,
                Partial {
                    next: 0,
                    count,
                    bytes: Vec::new(),
                },
            );
        }
        let Some(partial) = self.lanes.get_mut(&lane) else {
            return Err("a message piece arrived without its first");
        };
        if partial.next != index || partial.count != count {
            self.lanes.remove(&lane);
            return Err("a message's pieces arrived out of order");
        }
        if partial.bytes.len() + bytes.len() > MAX_PIECED_BYTES {
            self.lanes.remove(&lane);
            return Err("a pieced message is larger than a message can be");
        }
        partial.bytes.extend_from_slice(&bytes);
        partial.next += 1;
        if partial.next < partial.count {
            return Ok(None);
        }
        Ok(self.lanes.remove(&lane).map(|partial| partial.bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode;

    fn reassemble(pieces: &mut Pieces, payloads: Vec<Vec<u8>>) -> Option<Vec<u8>> {
        let mut whole = None;
        for payload in payloads {
            let Ok(ServerMessage::Piece {
                lane,
                index,
                count,
                bytes,
            }) = decode(&payload)
            else {
                return Some(payload);
            };
            whole = pieces.accept(lane, index, count, bytes).unwrap();
        }
        whole
    }

    #[test]
    fn small_message_skips_fragmentation() {
        let payload = vec![7u8; PIECE_BYTES];
        assert_eq!(split(payload.clone(), 3), vec![payload]);
    }

    #[test]
    fn fragments_fit_sealed_message_limit() {
        let payload: Vec<u8> = (0..PIECE_BYTES * 3 + 17).map(|i| i as u8).collect();
        let pieces = split(payload.clone(), 3);
        assert_eq!(pieces.len(), 4);
        assert!(
            pieces
                .iter()
                .all(|piece| piece.len() < crate::SECURE_MAX_PAYLOAD_BYTES)
        );
        assert_eq!(reassemble(&mut Pieces::default(), pieces), Some(payload));
    }

    #[test]
    fn lanes_interleave_without_mixing() {
        let a: Vec<u8> = vec![1; PIECE_BYTES * 2];
        let b: Vec<u8> = vec![2; PIECE_BYTES * 2];
        let (a_pieces, b_pieces) = (split(a.clone(), 1), split(b.clone(), 2));
        let mut pieces = Pieces::default();
        assert_eq!(reassemble(&mut pieces, vec![a_pieces[0].clone()]), None);
        assert_eq!(reassemble(&mut pieces, vec![b_pieces[0].clone()]), None);
        assert_eq!(reassemble(&mut pieces, vec![a_pieces[1].clone()]), Some(a));
        assert_eq!(reassemble(&mut pieces, vec![b_pieces[1].clone()]), Some(b));
    }

    #[test]
    fn out_of_order_fragment_is_rejected() {
        let mut pieces = Pieces::default();
        assert!(pieces.accept(0, 1, 2, vec![0]).is_err());
        assert!(pieces.accept(0, 0, 3, vec![0]).unwrap().is_none());
        assert!(pieces.accept(0, 2, 3, vec![0]).is_err());
        assert!(pieces.accept(0, 1, 3, vec![0]).is_err());
    }
}
