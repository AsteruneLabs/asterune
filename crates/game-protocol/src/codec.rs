use serde::{Deserialize, Serialize};

use crate::constants;

pub fn encode<T: Serialize>(message: &T) -> Result<Vec<u8>, bincode::Error> {
    bincode::serialize(message)
}

pub fn encoded_size<T: Serialize>(value: &T) -> usize {
    bincode::serialized_size(value).unwrap_or(u64::MAX) as usize
}

const PHYSICS_ENVELOPE_BYTES: usize = 96;

pub const PHYSICS_BATCH_BUDGET: usize = constants::MAX_FRAGMENT - PHYSICS_ENVELOPE_BYTES;

pub struct DatagramBatches<'a, T> {
    pub batches: Vec<&'a [T]>,
    pub oversize: Vec<&'a T>,
}

pub fn batch_within_datagram<T: Serialize>(items: &[T]) -> DatagramBatches<'_, T> {
    let mut batches = Vec::new();
    let mut oversize = Vec::new();
    let mut start = 0;
    let mut used = 0usize;
    for (index, item) in items.iter().enumerate() {
        let size = encoded_size(item);
        if size > PHYSICS_BATCH_BUDGET {
            if start < index {
                batches.push(&items[start..index]);
            }
            oversize.push(item);
            start = index + 1;
            used = 0;
            continue;
        }
        if used > 0 && used + size > PHYSICS_BATCH_BUDGET {
            batches.push(&items[start..index]);
            start = index;
            used = 0;
        }
        used += size;
    }
    if start < items.len() {
        batches.push(&items[start..]);
    }
    DatagramBatches { batches, oversize }
}

pub fn decode<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, bincode::Error> {
    bincode::deserialize(bytes)
}
