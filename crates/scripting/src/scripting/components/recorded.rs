use std::cell::{Cell, RefCell};

use crate::instance::ecs::{ComponentKey, FieldValue};
use crate::instance::{InstanceArena, InstanceId};

#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct Writer {
    tier: u8,
    position: u32,
}

impl Writer {
    pub(crate) const fn group(rank: u32) -> Self {
        Self {
            tier: 0,
            position: rank,
        }
    }

    pub(crate) const fn system(position: u32) -> Self {
        Self { tier: 1, position }
    }

    pub(crate) fn is_system(self) -> bool {
        self.tier == 1
    }

    pub(crate) fn position(self) -> u32 {
        self.position
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RecordedWrite {
    pub(crate) writer: Writer,
    pub(crate) seq: u64,
    pub(crate) id: InstanceId,
    pub(crate) key: ComponentKey,
    pub(crate) row: u32,
    pub(crate) field: u8,
    pub(crate) value: FieldValue,
}

struct Overlay {
    writer: Writer,
    key: ComponentKey,
    field: u8,
    rows: Vec<u32>,
}

#[derive(Default)]
struct Log {
    seq: u64,
    writes: Vec<RecordedWrite>,
    overlays: Vec<Overlay>,
}

impl Log {
    fn overlay(&self, writer: Writer, key: ComponentKey, field: u8) -> Option<&Overlay> {
        self.overlays.iter().find(|overlay| {
            overlay.writer == writer && overlay.key == key && overlay.field == field
        })
    }
}

thread_local! {
    static WRITER: Cell<Writer> = const { Cell::new(Writer { tier: 0, position: 0 }) };
    static LOG: RefCell<Log> = RefCell::new(Log::default());
}

pub(crate) fn as_writer<R>(writer: Writer, f: impl FnOnce() -> R) -> R {
    let previous = WRITER.with(|cell| cell.replace(writer));
    struct Restore(Writer);
    impl Drop for Restore {
        fn drop(&mut self) {
            WRITER.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(previous);
    f()
}

pub(crate) fn record(id: InstanceId, key: ComponentKey, row: u32, field: u8, value: FieldValue) {
    let writer = WRITER.with(Cell::get);
    LOG.with(|log| {
        let mut log = log.borrow_mut();
        log.seq += 1;
        let seq = log.seq;
        let at = match log.overlays.iter().position(|overlay| {
            overlay.writer == writer && overlay.key == key && overlay.field == field
        }) {
            Some(at) => at,
            None => {
                log.overlays.push(Overlay {
                    writer,
                    key,
                    field,
                    rows: Vec::new(),
                });
                log.overlays.len() - 1
            }
        };
        let rows = &mut log.overlays[at].rows;
        if rows.len() <= row as usize {
            rows.resize(row as usize + 1, 0);
        }
        let existing = rows[row as usize];
        if existing != 0 {
            let write = &mut log.writes[existing as usize - 1];
            write.value = value;
            write.seq = seq;
            return;
        }
        log.writes.push(RecordedWrite {
            writer,
            seq,
            id,
            key,
            row,
            field,
            value,
        });
        let index = log.writes.len() as u32;
        log.overlays[at].rows[row as usize] = index;
    });
}

pub(crate) fn recorded_value(key: ComponentKey, row: u32, field: u8) -> Option<FieldValue> {
    let writer = WRITER.with(Cell::get);
    LOG.with(|log| {
        let log = log.borrow();
        let overlay = log.overlay(writer, key, field)?;
        let index = *overlay.rows.get(row as usize)?;
        (index != 0).then(|| log.writes[index as usize - 1].value.clone())
    })
}

pub(crate) fn drain() -> Vec<RecordedWrite> {
    LOG.with(|log| {
        let mut log = log.borrow_mut();
        log.overlays.clear();
        log.seq = 0;
        std::mem::take(&mut log.writes)
    })
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WriteConflict {
    pub(crate) id: InstanceId,
    pub(crate) key: ComponentKey,
    pub(crate) field: u8,
    pub(crate) writers: Vec<Writer>,
}

#[derive(Default)]
pub(crate) struct Applied {
    pub(crate) written: usize,
    pub(crate) conflicts: Vec<WriteConflict>,
    pub(crate) refused: Vec<String>,
}

pub(crate) fn apply(arena: &mut InstanceArena, mut writes: Vec<RecordedWrite>) -> Applied {
    let mut applied = Applied::default();
    if writes.is_empty() {
        return applied;
    }
    writes.sort_by_key(|write| (write.writer, write.seq));
    struct Written {
        key: ComponentKey,
        field: u8,
        rows: Vec<Option<(Writer, u32)>>,
    }
    let mut written: Vec<Written> = Vec::new();
    let mut conflicts: Vec<WriteConflict> = Vec::new();
    for write in &writes {
        let at = match written
            .iter()
            .position(|entry| entry.key == write.key && entry.field == write.field)
        {
            Some(at) => at,
            None => {
                let rows = if write.key.index() < arena.components().key_count() {
                    arena.components().row_count(write.key)
                } else {
                    0
                };
                written.push(Written {
                    key: write.key,
                    field: write.field,
                    rows: vec![None; rows],
                });
                written.len() - 1
            }
        };
        let rows = &mut written[at].rows;
        if rows.len() <= write.row as usize {
            rows.resize(write.row as usize + 1, None);
        }
        match &mut rows[write.row as usize] {
            slot @ None => *slot = Some((write.writer, 0)),
            Some((first, _)) if *first == write.writer => {}
            Some((first, conflict)) => {
                if *conflict == 0 {
                    conflicts.push(WriteConflict {
                        id: write.id,
                        key: write.key,
                        field: write.field,
                        writers: vec![*first, write.writer],
                    });
                    *conflict = conflicts.len() as u32;
                } else {
                    let writers = &mut conflicts[*conflict as usize - 1].writers;
                    if !writers.contains(&write.writer) {
                        writers.push(write.writer);
                    }
                }
            }
        }
    }
    for write in writes {
        match arena.apply_recorded_component_write(
            write.id,
            write.key,
            write.row,
            usize::from(write.field),
            &write.value,
        ) {
            Ok(_) => applied.written += 1,
            Err(error) => applied.refused.push(error.to_string()),
        }
    }
    conflicts.sort_by_key(|conflict| (conflict.id, conflict.key, conflict.field));
    applied.conflicts = conflicts;
    applied
}
