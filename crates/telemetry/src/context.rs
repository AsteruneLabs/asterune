use asterune_platform::time::{Duration, SystemTime};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::schema::{BREADCRUMBS, Breadcrumb, Context, Language, is_catalog_key};

const FORGOTTEN_AFTER: Duration = Duration::from_secs(7 * 86_400);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    #[serde(default)]
    pub recent: VecDeque<(String, u64)>,
}

impl Trail {
    pub fn command(&mut self, id: &str, at_ms: u64) -> bool {
        if !is_catalog_key(id) {
            return false;
        }
        if self.recent.len() >= BREADCRUMBS {
            self.recent.pop_front();
        }
        self.recent.push_back((id.to_owned(), at_ms));
        true
    }

    pub fn context(&self, at_ms: u64) -> Context {
        Context {
            activity: self.activity.clone(),
            recent: self
                .recent
                .iter()
                .map(|(id, ran)| Breadcrumb {
                    id: id.clone(),
                    ago: (at_ms.saturating_sub(*ran) as f64 / 100.0).round() / 10.0,
                })
                .collect(),
        }
    }
}

pub fn directory(telemetry: &Path) -> PathBuf {
    telemetry.join("context")
}

pub fn path(telemetry: &Path, session: &str) -> PathBuf {
    directory(telemetry).join(format!("{session}.json"))
}

pub fn take(telemetry: &Path, session: &str) -> Option<Trail> {
    let path = path(telemetry, session);
    let trail = serde_json::from_slice(&asterune_platform::fs::read(&path).ok()?).ok();
    let _ = asterune_platform::fs::remove_file(path);
    trail
}

pub fn prune(telemetry: &Path) {
    let Ok(entries) = asterune_platform::fs::read_dir(directory(telemetry)) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let old = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_some_and(|age| age >= FORGOTTEN_AFTER);
        if old {
            let _ = asterune_platform::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_history_includes_elapsed_time() {
        let mut trail = Trail::default();
        for index in 0..12 {
            assert!(trail.command(&format!("command:c{index}"), 1_000 * index));
        }
        assert!(!trail.command("a name with spaces", 20_000));
        trail.activity = Some("saving".into());
        let context = trail.context(12_000);
        assert_eq!(context.recent.len(), BREADCRUMBS);
        assert_eq!(context.recent[0].id, "command:c2");
        assert_eq!(context.recent[0].ago, 10.0);
        assert_eq!(context.recent.last().unwrap().ago, 1.0);
        assert_eq!(context.activity.as_deref(), Some("saving"));
    }
}
