use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::schema::{Level, Ping, SCHEMA, month_number, week_of, year_month};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    last_year: i64,
    last_month: u32,
}

#[derive(Clone, Debug)]
pub struct Base {
    pub version: String,
    pub os: String,
    pub arch: String,
    pub level: Level,
}

fn state_path(directory: &Path) -> PathBuf {
    directory.join("count.json")
}

fn markers(directory: &Path) -> PathBuf {
    directory.join("count")
}

pub fn due(directory: &Path, base: &Base, now: u64, id: String) -> Option<Ping> {
    let week = week_of(now);
    let markers = markers(directory);
    asterune_platform::fs::create_dir_all(&markers).ok()?;
    let marker = markers.join(format!("week-{week}"));
    match asterune_platform::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
    {
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::AlreadyExists => return None,
        Err(_) => return None,
    }
    if let Ok(entries) = asterune_platform::fs::read_dir(&markers) {
        for entry in entries.filter_map(Result::ok) {
            if entry.path() != marker {
                let _ = asterune_platform::fs::remove_file(entry.path());
            }
        }
    }
    let path = state_path(directory);
    let previous: Option<State> = asterune_platform::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let (year, month) = year_month(now);
    let state = State {
        last_year: year,
        last_month: month,
    };
    let ping = Ping {
        schema: SCHEMA,
        id,
        version: base.version.clone(),
        os: base.os.clone(),
        arch: base.arch.clone(),
        week,
        month: month_number(now),
        first_of_month: previous
            .as_ref()
            .is_none_or(|last| (last.last_year, last.last_month) != (year, month)),
        first_of_year: previous.as_ref().is_none_or(|last| last.last_year != year),
    };
    let bytes = serde_json::to_vec(&state).ok()?;
    let temporary = path.with_extension("json.part");
    asterune_platform::fs::write(&temporary, bytes).ok()?;
    asterune_platform::fs::rename(&temporary, &path).ok()?;
    Some(ping)
}

pub fn forget(directory: &Path) {
    let _ = asterune_platform::fs::remove_file(state_path(directory));
    let _ = asterune_platform::fs::remove_dir_all(markers(directory));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::week_start;

    fn base() -> Base {
        Base {
            version: "0.5.0".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            level: Level::Count,
        }
    }

    #[test]
    fn weekly_count_includes_first_run_flags() {
        let directory = asterune_testkit::scratch_path("telemetry-count");
        let week = week_of(1_796_428_800);
        let monday = week_start(week) + 3600;
        let first = due(&directory, &base(), monday, "a".into()).expect("the first week counts");
        assert!(first.first_of_month && first.first_of_year);
        assert!(
            due(&directory, &base(), monday + 3600, "b".into()).is_none(),
            "once a week, whichever process asks"
        );
        let next = due(&directory, &base(), monday + 7 * 86_400, "c".into()).unwrap();
        assert!(next.first_of_month && !next.first_of_year);
        let after = due(&directory, &base(), monday + 14 * 86_400, "d".into()).unwrap();
        assert!(!after.first_of_month, "the second ping of December");
        let year_on = due(&directory, &base(), monday + 60 * 7 * 86_400, "e".into()).unwrap();
        assert!(year_on.first_of_year);
        forget(&directory);
        let again = due(&directory, &base(), monday + 61 * 7 * 86_400, "f".into()).unwrap();
        assert!(
            again.first_of_month && again.first_of_year,
            "after Off, nothing remembers it"
        );
        asterune_platform::fs::remove_dir_all(&directory).unwrap();
    }
}
