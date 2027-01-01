use std::collections::HashMap;

use rustc_hash::FxHashMap;

use super::EditableMesh;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct EdgeKey(pub u32, pub u32);

impl EdgeKey {
    pub fn new(first: u32, second: u32) -> Self {
        if first <= second {
            Self(first, second)
        } else {
            Self(second, first)
        }
    }

    pub fn other(self, vertex: u32) -> u32 {
        if vertex == self.0 { self.1 } else { self.0 }
    }

    pub fn contains(self, vertex: u32) -> bool {
        self.0 == vertex || self.1 == vertex
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EdgeUse {
    pub face: u32,
    pub corner: u32,
    pub forward: bool,
}

#[derive(Clone, Debug, Default)]
pub struct EdgeMap {
    at: FxHashMap<EdgeKey, u32>,
    spans: Vec<(EdgeKey, u32, u32)>,
    uses: Vec<EdgeUse>,
}

impl EdgeMap {
    pub fn build(mesh: &EditableMesh) -> Self {
        let corners: usize = mesh.faces.iter().map(|face| face.corners.len()).sum();
        let mut at: FxHashMap<EdgeKey, u32> =
            FxHashMap::with_capacity_and_hasher(corners / 2 + 1, Default::default());
        let mut spans: Vec<(EdgeKey, u32, u32)> = Vec::with_capacity(corners / 2 + 1);
        let mut slots = Vec::with_capacity(corners);
        let each = |visit: &mut dyn FnMut(u32, u32, u32, u32)| {
            for (face_index, face) in mesh.faces.iter().enumerate() {
                let count = face.corners.len();
                for corner in 0..count {
                    let from = face.corners[corner].vertex;
                    let to = face.corners[(corner + 1) % count].vertex;
                    visit(face_index as u32, corner as u32, from, to);
                }
            }
        };
        each(&mut |_, _, from, to| {
            let key = EdgeKey::new(from, to);
            let slot = *at.entry(key).or_insert_with(|| {
                spans.push((key, 0, 0));
                (spans.len() - 1) as u32
            });
            spans[slot as usize].2 += 1;
            slots.push(slot);
        });
        let mut start = 0;
        for span in &mut spans {
            span.1 = start;
            start += span.2;
            span.2 = 0;
        }
        let blank = EdgeUse {
            face: 0,
            corner: 0,
            forward: false,
        };
        let mut uses = vec![blank; start as usize];
        let mut slot = slots.into_iter();
        each(&mut |face, corner, from, _| {
            let span = &mut spans[slot.next().unwrap_or_default() as usize];
            uses[(span.1 + span.2) as usize] = EdgeUse {
                face,
                corner,
                forward: from == span.0.0,
            };
            span.2 += 1;
        });
        Self { at, spans, uses }
    }

    pub fn len(&self) -> usize {
        self.spans.len()
    }

    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    pub fn keys(&self) -> impl Iterator<Item = EdgeKey> + '_ {
        self.spans.iter().map(|(key, _, _)| *key)
    }

    pub fn iter(&self) -> impl Iterator<Item = (EdgeKey, &[EdgeUse])> {
        self.spans
            .iter()
            .map(|&(key, start, count)| (key, &self.uses[start as usize..(start + count) as usize]))
    }

    pub fn uses(&self, edge: EdgeKey) -> &[EdgeUse] {
        self.at.get(&edge).map_or(&[], |&slot| {
            let (_, start, count) = self.spans[slot as usize];
            &self.uses[start as usize..(start + count) as usize]
        })
    }

    pub fn across(&self, edge: EdgeKey, from: u32) -> Option<u32> {
        let uses = self.uses(edge);
        if uses.len() != 2 {
            return None;
        }
        uses.iter()
            .map(|entry| entry.face)
            .find(|face| *face != from)
    }

    pub fn boundary_edges(&self) -> impl Iterator<Item = EdgeKey> + '_ {
        self.iter()
            .filter(|(_, uses)| uses.len() == 1)
            .map(|(key, _)| key)
    }

    pub fn is_consistent(&self) -> bool {
        self.iter().all(|(_, uses)| match uses.len() {
            2 => uses[0].forward != uses[1].forward,
            _ => true,
        })
    }

    pub fn is_closed(&self) -> bool {
        self.iter().all(|(_, uses)| uses.len() == 2) && self.is_consistent()
    }

    pub fn boundary_loops(&self) -> Vec<Vec<u32>> {
        let mut onwards: HashMap<u32, Vec<u32>> = HashMap::new();
        for (key, uses) in self.iter() {
            if uses.len() != 1 {
                continue;
            }
            let (from, to) = if uses[0].forward {
                (key.0, key.1)
            } else {
                (key.1, key.0)
            };
            onwards.entry(from).or_default().push(to);
        }
        let mut loops = Vec::new();
        while let Some(start) = onwards
            .iter()
            .filter(|(_, next)| !next.is_empty())
            .map(|(vertex, _)| *vertex)
            .min()
        {
            let mut ring = vec![start];
            let mut current = start;
            while let Some(next) = onwards.get_mut(&current).and_then(Vec::pop) {
                if next == start {
                    break;
                }
                ring.push(next);
                current = next;
            }
            if ring.len() >= 3 {
                loops.push(ring);
            }
        }
        loops
    }
}
