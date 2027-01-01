use std::collections::HashMap;

use crate::profiler::model::{Epoch, Frame};

pub(super) struct Sample {
    pub(super) epoch: u16,
    pub(super) node: u32,
    pub(super) micros: f64,
    pub(super) count: u64,
}

pub(super) struct Samples {
    pub(super) frames: usize,
    pub(super) nodes: Vec<Sample>,
}

impl Samples {
    pub(super) fn collect<'a>(frames: impl Iterator<Item = &'a Frame>) -> Self {
        let mut out = Self {
            frames: 0,
            nodes: Vec::new(),
        };
        let mut slots = HashMap::new();
        for frame in frames {
            out.frames += 1;
            for &(node, micros, count) in &frame.wire.s {
                let key = (frame.epoch, node);
                let at = *slots.entry(key).or_insert_with(|| {
                    out.nodes.push(Sample {
                        epoch: frame.epoch,
                        node,
                        micros: 0.0,
                        count: 0,
                    });
                    out.nodes.len() - 1
                });
                out.nodes[at].micros += f64::from(micros);
                out.nodes[at].count += u64::from(count);
            }
        }
        out
    }
}

pub(super) fn functions_on_path(epoch: &Epoch, mut node: u32) -> impl Iterator<Item = u32> + '_ {
    let mut depth = 0;
    std::iter::from_fn(move || {
        if node == 0 || depth >= 256 {
            return None;
        }
        let [parent, function] = epoch.node(node)?;
        node = parent;
        depth += 1;
        Some(function)
    })
}
