use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use serde_json::{Value, json};

pub(super) fn key<T: Hash>(rows: &[T]) -> String {
    let mut hasher = Quick::default();
    rows.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[derive(Default)]
struct Quick(u64);

impl Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for chunk in chunks {
            self.write_u64(u64::from_le_bytes(*chunk));
        }
        for &byte in rest {
            self.write_u64(u64::from(byte));
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    fn write_u8(&mut self, value: u8) {
        self.write_u64(u64::from(value));
    }

    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
}

type QuickMap<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<Quick>>;

pub(super) fn plan<T: PartialEq>(
    previous: &[T],
    rows: &[T],
    id: impl Fn(&T) -> u64,
    json: impl Fn(&T) -> Value,
) -> Vec<Value> {
    plan_steps(
        previous,
        rows,
        id,
        keep,
        |row| json!({ "kind": "row", "row": json(row) }),
    )
}

pub(super) fn plan_steps<T: PartialEq, S>(
    previous: &[T],
    rows: &[T],
    id: impl Fn(&T) -> u64,
    keep: impl Fn(usize, usize) -> S,
    row_step: impl Fn(&T) -> S,
) -> Vec<S> {
    let at: QuickMap<u64, usize> = previous
        .iter()
        .enumerate()
        .map(|(index, row)| (id(row), index))
        .collect();
    let mut plan = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    for row in rows {
        let next = run.map(|(from, count)| from + count);
        let kept = next
            .filter(|&index| previous.get(index).is_some_and(|held| held == row))
            .or_else(|| {
                at.get(&id(row))
                    .copied()
                    .filter(|&index| previous[index] == *row)
            });
        match (kept, &mut run) {
            (Some(index), Some((from, count))) if *from + *count == index => *count += 1,
            (Some(index), _) => {
                if let Some((from, count)) = run.take() {
                    plan.push(keep(from + 1, count));
                }
                run = Some((index, 1));
            }
            (None, _) => {
                if let Some((from, count)) = run.take() {
                    plan.push(keep(from + 1, count));
                }
                plan.push(row_step(row));
            }
        }
    }
    if let Some((from, count)) = run {
        plan.push(keep(from + 1, count));
    }
    plan
}

fn keep(from: usize, count: usize) -> Value {
    json!({ "kind": "keep", "from": from, "count": count })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_keeps_runs_and_sends_changed_rows() {
        let previous = [(1, "a"), (2, "b"), (3, "c"), (4, "d")];
        let rows = [(1, "A"), (2, "b"), (3, "c"), (9, "new"), (4, "d")];
        let plan = plan(&previous, &rows, |row| row.0, |row| json!(row.1));
        let row = |text: &str| json!({ "kind": "row", "row": text });
        assert_eq!(plan, vec![row("A"), keep(2, 2), row("new"), keep(4, 1)]);
        let same = super::plan(&previous, &previous, |row| row.0, |row| json!(row.1));
        assert_eq!(same, vec![keep(1, 4)]);
        let moved = super::plan(
            &previous,
            &[(3, "c"), (1, "a")],
            |row| row.0,
            |row| json!(row.1),
        );
        assert_eq!(moved, vec![keep(3, 1), keep(1, 1)]);
    }
}
