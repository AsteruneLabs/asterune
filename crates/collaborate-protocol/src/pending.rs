use asterune_platform::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::op::Batch;

const MAGIC: &[u8; 8] = b"ATPQ\x01\n\0\0";
const BATCH: u8 = 1;
const ACKED: u8 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    Batch(Batch),
    Acked(u64),
}

fn check(payload: &[u8]) -> [u8; 4] {
    let hash = blake3::hash(payload);
    hash.as_bytes()[..4].try_into().expect("4 bytes")
}

pub fn encode(record: &Record) -> Vec<u8> {
    let (kind, payload) = match record {
        Record::Batch(batch) => (BATCH, bincode::serialize(batch).expect("batches encode")),
        Record::Acked(number) => (ACKED, number.to_le_bytes().to_vec()),
    };
    let mut out = Vec::with_capacity(payload.len() + 9);
    out.push(kind);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(&check(&payload));
    out
}

pub fn decode(bytes: &[u8]) -> (Vec<Record>, usize) {
    let mut out = Vec::new();
    let mut at = 0;
    while bytes.len() >= at + 5 {
        let kind = bytes[at];
        let len = u32::from_le_bytes(bytes[at + 1..at + 5].try_into().expect("4 bytes")) as usize;
        let end = at + 5 + len + 4;
        if bytes.len() < end {
            break;
        }
        let payload = &bytes[at + 5..at + 5 + len];
        if bytes[at + 5 + len..end] != check(payload) {
            break;
        }
        let record = match kind {
            BATCH => match bincode::deserialize(payload) {
                Ok(batch) => Record::Batch(batch),
                Err(_) => break,
            },
            ACKED if len == 8 => {
                Record::Acked(u64::from_le_bytes(payload.try_into().expect("8 bytes")))
            }
            _ => break,
        };
        out.push(record);
        at = end;
    }
    (out, at)
}

pub fn waiting(records: &[Record]) -> (Vec<Batch>, u64) {
    let mut batches: Vec<Batch> = Vec::new();
    let mut last = 0;
    for record in records {
        match record {
            Record::Batch(batch) => {
                last = last.max(batch.number);
                batches.push(batch.clone());
            }
            Record::Acked(number) => {
                last = last.max(*number);
                batches.retain(|batch| batch.number > *number);
            }
        }
    }
    (batches, last)
}

pub struct PendingLog {
    file: File,
    path: PathBuf,
    pub sync: bool,
}

impl PendingLog {
    pub fn open(path: &Path) -> io::Result<(Self, Vec<Batch>, u64)> {
        if let Some(parent) = path.parent() {
            asterune_platform::fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let (records, valid) = if bytes.len() >= MAGIC.len() && &bytes[..MAGIC.len()] == MAGIC {
            let (records, used) = decode(&bytes[MAGIC.len()..]);
            (records, MAGIC.len() + used)
        } else {
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            file.write_all(MAGIC)?;
            (Vec::new(), MAGIC.len())
        };
        file.set_len(valid as u64)?;
        file.seek(SeekFrom::End(0))?;
        let (batches, last) = waiting(&records);
        Ok((
            Self {
                file,
                path: path.to_owned(),
                sync: true,
            },
            batches,
            last,
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&mut self, record: &Record) -> io::Result<()> {
        let before = self.file.stream_position()?;
        let written = self.file.write_all(&encode(record)).and_then(|()| {
            if self.sync && matches!(record, Record::Batch(_)) {
                self.file.sync_data()
            } else {
                Ok(())
            }
        });
        if written.is_err() {
            let _ = self.file.set_len(before);
            let _ = self.file.seek(SeekFrom::Start(before));
        }
        written
    }

    pub fn compact(&mut self, waiting: &[Batch], last: u64) -> io::Result<()> {
        let temp = self.path.with_extension("log.tmp");
        {
            let mut out = File::create(&temp)?;
            out.write_all(MAGIC)?;
            out.write_all(&encode(&Record::Acked(
                waiting.first().map_or(last, |batch| batch.number - 1),
            )))?;
            for batch in waiting {
                out.write_all(&encode(&Record::Batch(batch.clone())))?;
            }
            out.sync_all()?;
        }
        asterune_platform::fs::rename(&temp, &self.path)?;
        self.file = OpenOptions::new().read(true).write(true).open(&self.path)?;
        self.file.seek(SeekFrom::End(0))?;
        Ok(())
    }

    pub fn len(&self) -> u64 {
        self.file.metadata().map(|meta| meta.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() <= MAGIC.len() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Field;
    use crate::op::Op;
    use crate::value::Value;

    fn batch(number: u64) -> Batch {
        Batch {
            number,
            base_seq: 3,
            offline: true,
            agent: None,
            label: "Edit".into(),
            ops: vec![Op::set(number, Field::Name, Value::string("x"))],
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = asterune_platform::fs::temp_dir().join(format!(
            "asterune-collaborate-protocol-pending-{}-{name}",
            asterune_platform::process_id()
        ));
        let _ = asterune_platform::fs::remove_dir_all(&dir);
        dir.join("pending.log")
    }

    #[test]
    fn reopen_returns_unacked_batches() {
        let path = temp("reopen");
        {
            let (mut log, waiting, last) = PendingLog::open(&path).unwrap();
            assert!(waiting.is_empty());
            assert_eq!(last, 0);
            for number in 1..=3 {
                log.append(&Record::Batch(batch(number))).unwrap();
            }
            log.append(&Record::Acked(1)).unwrap();
        }
        let (_, waiting, last) = PendingLog::open(&path).unwrap();
        assert_eq!(waiting, vec![batch(2), batch(3)]);
        assert_eq!(last, 3);
    }

    #[test]
    fn torn_tail_is_cut_and_earlier_records_kept() {
        let path = temp("torn");
        {
            let (mut log, _, _) = PendingLog::open(&path).unwrap();
            log.append(&Record::Batch(batch(1))).unwrap();
            log.append(&Record::Batch(batch(2))).unwrap();
        }
        let len = asterune_platform::fs::metadata(&path).unwrap().len();
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(len - 3).unwrap();
        drop(file);
        let (mut log, waiting, _) = PendingLog::open(&path).unwrap();
        assert_eq!(waiting, vec![batch(1)]);
        log.append(&Record::Batch(batch(5))).unwrap();
        drop(log);
        let (_, waiting, last) = PendingLog::open(&path).unwrap();
        assert_eq!(waiting, vec![batch(1), batch(5)]);
        assert_eq!(last, 5);
    }

    #[test]
    fn compact_keeps_waiting_and_numbering() {
        let path = temp("compact");
        let (mut log, _, _) = PendingLog::open(&path).unwrap();
        for number in 1..=4 {
            log.append(&Record::Batch(batch(number))).unwrap();
        }
        log.append(&Record::Acked(3)).unwrap();
        log.compact(&[batch(4)], 4).unwrap();
        drop(log);
        let (_, waiting, last) = PendingLog::open(&path).unwrap();
        assert_eq!(waiting, vec![batch(4)]);
        assert_eq!(last, 4);
    }

    /// A full disk must not tear the log.
    #[test]
    fn disk_full_preserves_log() {
        let Some(dir) = small_disk::enter("pending::tests::disk_full_preserves_log") else {
            return;
        };
        let ballast = dir.join("ballast");
        asterune_platform::fs::write(&ballast, vec![0u8; 256 << 10]).unwrap();
        let path = dir.join("pending.log");
        let (mut log, _, _) = PendingLog::open(&path).unwrap();
        let big = |number: u64| Batch {
            ops: vec![Op::set(
                number,
                Field::Name,
                Value::string(&"n".repeat(20_000)),
            )],
            ..batch(number)
        };
        let mut kept = 0;
        while log.append(&Record::Batch(big(kept + 1))).is_ok() {
            kept += 1;
        }
        assert!(kept > 0);
        asterune_platform::fs::remove_file(&ballast).unwrap();
        log.append(&Record::Batch(big(kept + 1))).unwrap();
        drop(log);
        let (_, waiting, last) = PendingLog::open(&path).unwrap();
        assert_eq!(waiting.len() as u64, kept + 1);
        assert_eq!(last, kept + 1);
    }
}

#[cfg(test)]
pub(crate) mod small_disk {
    use std::path::PathBuf;

    const DIR: &str = "COLLABORATE_SMALL_DISK";

    pub(crate) fn enter(test: &str) -> Option<PathBuf> {
        if let Ok(dir) = std::env::var(DIR) {
            return Some(PathBuf::from(dir));
        }
        let namespaces = std::process::Command::new("unshare")
            .args(["--user", "--map-root-user", "--mount", "true"])
            .status()
            .is_ok_and(|status| status.success());
        if !namespaces {
            eprintln!("skipped: no unprivileged user namespaces here");
            return None;
        }
        let dir = asterune_platform::fs::temp_dir().join(format!(
            "collaborate-small-disk-{}-{}",
            asterune_platform::process_id(),
            test.replace(':', "_")
        ));
        asterune_platform::fs::create_dir_all(&dir).unwrap();
        let status = std::process::Command::new("unshare")
            .args(["--user", "--map-root-user", "--mount", "sh", "-c"])
            .arg(r#"mount -t tmpfs -o size=1m tmpfs "$1" && shift && exec "$@""#)
            .arg("sh")
            .arg(&dir)
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture", "--test-threads=1"])
            .env(DIR, &dir)
            .status();
        let _ = asterune_platform::fs::remove_dir_all(&dir);
        assert!(status.unwrap().success(), "{test} failed on the small disk");
        None
    }
}
