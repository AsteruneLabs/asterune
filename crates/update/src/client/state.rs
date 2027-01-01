use std::io;
use std::path::{Path, PathBuf};

use asterune_version::Version;
use serde::{Deserialize, Serialize};

pub const FILE: &str = "updates.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_issued: Option<i64>,
    #[serde(default)]
    pub counted: Counted,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<Version>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged: Option<Staged>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<Version>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<Version>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Notes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<Health>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<Version>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Counted {
    pub day: Option<i64>,
    pub week: Option<i64>,
    pub month: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Staged {
    pub version: Version,
    pub path: PathBuf,
    #[serde(default)]
    pub rollback: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notes {
    pub version: Version,
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub version: Version,
    pub healthy: bool,
    pub attempts: u32,
}

impl Counted {
    pub fn flag(&self, now: i64) -> Option<&'static str> {
        let day = Some(crate::time::day(now));
        if self.day == day {
            return None;
        }
        let week = self.week != Some(crate::time::week(now));
        let month = self.month != Some(crate::time::month(now));
        Some(match (week, month) {
            (_, true) => "dwm",
            (true, false) => "dw",
            (false, false) => "d",
        })
    }

    pub fn record(&mut self, now: i64) {
        self.day = Some(crate::time::day(now));
        self.week = Some(crate::time::week(now));
        self.month = Some(crate::time::month(now));
    }
}

impl State {
    pub fn read(directory: &Path) -> Self {
        asterune_platform::fs::read(directory.join(FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write(&self, directory: &Path) -> io::Result<()> {
        let temporary = directory.join(format!("{FILE}.{}.tmp", asterune_platform::process_id()));
        let mut json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        json.push(b'\n');
        asterune_platform::fs::write(&temporary, json)?;
        asterune_platform::fs::rename(temporary, directory.join(FILE))
    }

    pub fn update<T>(directory: &Path, change: impl FnOnce(&mut State) -> T) -> io::Result<T> {
        asterune_platform::fs::create_dir_all(directory)?;
        let lock = asterune_platform::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(directory.join(format!("{FILE}.lock")))?;
        lock.lock()?;
        let mut state = Self::read(directory);
        let answer = change(&mut state);
        state.write(directory)?;
        Ok(answer)
    }

    pub fn bucket(&mut self) -> u8 {
        *self
            .bucket
            .get_or_insert_with(|| rand::random_range(0..100))
    }

    pub fn notes_for(&self, version: &Version) -> Option<&Notes> {
        self.notes.iter().find(|notes| &notes.version == version)
    }

    pub fn keep_notes(&mut self, notes: Notes) {
        self.notes.retain(|kept| kept.version != notes.version);
        self.notes.insert(0, notes);
        self.notes.truncate(5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::parse;

    #[test]
    fn first_check_counts_daily_weekly_and_monthly_intervals() {
        let mut counted = Counted::default();
        let monday = parse("2026-12-07T10:00:00Z").unwrap();
        assert_eq!(counted.flag(monday), Some("dwm"));
        counted.record(monday);
        assert_eq!(counted.flag(monday + 3600), None);
        assert_eq!(
            counted.flag(parse("2026-12-08T00:00:01Z").unwrap()),
            Some("d")
        );
        counted.record(parse("2026-12-13T23:00:00Z").unwrap());
        assert_eq!(
            counted.flag(parse("2026-12-14T00:00:00Z").unwrap()),
            Some("dw")
        );
        assert_eq!(
            counted.flag(parse("2027-01-01T00:00:00Z").unwrap()),
            Some("dwm")
        );
    }
}
