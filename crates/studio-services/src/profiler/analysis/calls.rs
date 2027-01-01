use std::collections::HashMap;

use super::samples::{Samples, functions_on_path};
use crate::profiler::model::Source;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::profiler) enum Direction {
    TopDown,
    BottomUp,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::profiler) struct FunctionKey {
    pub(in crate::profiler) name: String,
    pub(in crate::profiler) source: String,
    pub(in crate::profiler) line: i32,
    pub(in crate::profiler) kind: String,
}

fn key_hash(parent: u64, key: &FunctionKey) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    parent.hash(&mut hasher);
    key.hash(&mut hasher);
    hasher.finish()
}

#[derive(Debug)]
pub(in crate::profiler) struct Node {
    pub(in crate::profiler) key: u32,
    pub(in crate::profiler) parent: usize,
    pub(in crate::profiler) hash: u64,
    pub(in crate::profiler) children: HashMap<u32, usize>,
    pub(in crate::profiler) total: f64,
    pub(in crate::profiler) own: f64,
    pub(in crate::profiler) samples: u64,
}

pub(in crate::profiler) struct CallTree {
    pub(in crate::profiler) keys: Vec<FunctionKey>,
    pub(in crate::profiler) nodes: Vec<Node>,
    pub(in crate::profiler) frames: usize,
}

impl CallTree {
    fn new() -> Self {
        Self {
            keys: Vec::new(),
            nodes: vec![Node {
                key: 0,
                parent: 0,
                hash: 0,
                children: HashMap::new(),
                total: 0.0,
                own: 0.0,
                samples: 0,
            }],
            frames: 0,
        }
    }

    fn child(&mut self, parent: usize, key: u32) -> usize {
        if let Some(&child) = self.nodes[parent].children.get(&key) {
            return child;
        }
        let hash = key_hash(self.nodes[parent].hash, &self.keys[key as usize]);
        let at = self.nodes.len();
        self.nodes.push(Node {
            key,
            parent,
            hash,
            children: HashMap::new(),
            total: 0.0,
            own: 0.0,
            samples: 0,
        });
        self.nodes[parent].children.insert(key, at);
        at
    }

    pub(super) fn from_samples(source: &Source, samples: &Samples, direction: Direction) -> Self {
        let inverted = direction == Direction::BottomUp;
        let mut tree = Self::new();
        let mut interned: HashMap<FunctionKey, u32> = HashMap::new();
        let mut functions: HashMap<(u16, u32), u32> = HashMap::new();
        tree.frames = samples.frames;
        for sample in &samples.nodes {
            let (epoch_id, node, micros, count) =
                (sample.epoch, sample.node, sample.micros, sample.count);
            let Some(epoch) = source.epochs.get(epoch_id as usize) else {
                continue;
            };
            let mut path = Vec::new();
            for function in functions_on_path(epoch, node) {
                let key = *functions.entry((epoch_id, function)).or_insert_with(|| {
                    let key = match epoch.function(function) {
                        Some(entry) => FunctionKey {
                            name: entry.name.clone(),
                            source: entry.source.clone(),
                            line: entry.line,
                            kind: entry.kind.clone(),
                        },
                        None => FunctionKey {
                            name: "?".into(),
                            source: String::new(),
                            line: -1,
                            kind: "other".into(),
                        },
                    };
                    let next = tree.keys.len() as u32;
                    *interned.entry(key.clone()).or_insert_with(|| {
                        tree.keys.push(key);
                        next
                    })
                });
                path.push(key);
            }
            if !inverted {
                path.reverse();
            }
            let mut at = 0;
            tree.nodes[0].total += micros;
            for &key in &path {
                at = tree.child(at, key);
                tree.nodes[at].total += micros;
            }
            if inverted {
                if let Some(first) = path.first() {
                    let leaf = tree.nodes[0].children[first];
                    tree.nodes[leaf].own += micros;
                    tree.nodes[leaf].samples += count;
                }
            } else {
                tree.nodes[at].own += micros;
                tree.nodes[at].samples += count;
            }
        }
        tree
    }

    pub(in crate::profiler) fn sorted_children(&self, at: usize) -> Vec<usize> {
        let mut children: Vec<usize> = self.nodes[at].children.values().copied().collect();
        children.sort_by(|left, right| {
            self.nodes[*right]
                .total
                .total_cmp(&self.nodes[*left].total)
                .then_with(|| {
                    self.keys[self.nodes[*left].key as usize]
                        .cmp(&self.keys[self.nodes[*right].key as usize])
                })
        });
        children
    }

    pub(in crate::profiler) fn find(&self, hash: &str) -> Option<usize> {
        let wanted = u64::from_str_radix(hash, 16).ok()?;
        self.nodes
            .iter()
            .position(|node| node.hash == wanted && wanted != 0)
    }

    pub(in crate::profiler) fn matches(&self, at: usize, query: &str) -> bool {
        let key = &self.keys[self.nodes[at].key as usize];
        key.name.to_lowercase().contains(query) || key.source.to_lowercase().contains(query)
    }

    pub(in crate::profiler) fn function_totals(&self, limit: usize) -> Vec<FunctionTotal<'_>> {
        #[derive(Default)]
        struct Cost {
            own: f64,
            total: f64,
            samples: u64,
        }
        let mut by_key: HashMap<u32, Cost> = HashMap::new();
        for node in self.nodes.iter().skip(1) {
            let slot = by_key.entry(node.key).or_default();
            slot.own += node.own;
            slot.samples += node.samples;
            let mut up = node.parent;
            let mut recursive = false;
            while up != 0 {
                if self.nodes[up].key == node.key {
                    recursive = true;
                    break;
                }
                up = self.nodes[up].parent;
            }
            if !recursive {
                slot.total += node.total;
            }
        }
        let mut rows: Vec<_> = by_key.into_iter().collect();
        rows.sort_by(|left, right| {
            right
                .1
                .own
                .total_cmp(&left.1.own)
                .then_with(|| self.keys[left.0 as usize].cmp(&self.keys[right.0 as usize]))
        });
        rows.truncate(limit);
        rows.into_iter()
            .map(|(key, cost)| FunctionTotal {
                function: &self.keys[key as usize],
                own: cost.own,
                total: cost.total,
                samples: cost.samples,
            })
            .collect()
    }
}

pub(in crate::profiler) struct FunctionTotal<'a> {
    pub(in crate::profiler) function: &'a FunctionKey,
    pub(in crate::profiler) own: f64,
    pub(in crate::profiler) total: f64,
    pub(in crate::profiler) samples: u64,
}
