use asterune_platform::time::Duration;
use std::path::Path;

use anyhow::Result;
use asterune_engine::diagnostics::utc_stamp;

pub use asterune_studio_services::session::lock::*;

pub enum Claim {
    Locked(ProjectLock),
    Unlocked,
    Declined,
}

pub fn claim_free(root: &Path) -> Option<Claim> {
    match acquire(root) {
        Ok(Some(Acquire::Acquired(lock))) => Some(Claim::Locked(lock)),
        Ok(Some(Acquire::Held(_))) | Err(_) => None,
        Ok(None) => Some(Claim::Unlocked),
    }
}

pub fn claim(root: &Path) -> Result<Claim> {
    use crate::i18n::tr;
    let holder = match acquire(root) {
        Ok(Some(Acquire::Acquired(lock))) => return Ok(Claim::Locked(lock)),
        Ok(None) => return Ok(Claim::Unlocked),
        Err(error) => {
            tracing::warn!("Could not lock the project ({error:#}). Opening it without a lock");
            return Ok(Claim::Unlocked);
        }
        Ok(Some(Acquire::Held(holder))) => holder,
    };
    use asterune_engine::prompt::{Button, Prompt, Tone, ask};
    let notice = |summary: String| Prompt {
        title: tr!("session.labels.project_already_open"),
        heading: tr!("session.labels.project_already_open"),
        summary,
        detail: Some(root.display().to_string()),
        tone: Tone::Info,
        buttons: vec![Button::answer("ok", tr!("common.actions.close"), "primary")],
        dismiss: "ok".to_owned(),
        ..Prompt::default()
    };
    let question = Prompt {
        title: tr!("session.labels.project_already_open"),
        heading: tr!("session.labels.project_already_open"),
        summary: tr!(
            "session.messages.project_open_elsewhere",
            pid = holder.pid,
            since = readable_utc(holder.since)
        ),
        note: Some(tr!("session.messages.take_over_explained")),
        detail: Some(root.display().to_string()),
        tone: Tone::Warning,
        buttons: vec![
            Button::answer("cancel", tr!("common.actions.cancel"), "secondary"),
            Button::answer("takeOver", tr!("session.actions.take_over"), "primary"),
        ],
        dismiss: "cancel".to_owned(),
        ..Prompt::default()
    };
    if ask(&question) != "takeOver" {
        return Ok(Claim::Declined);
    }
    tracing::info!("Asking Studio process {} to close the project", holder.pid);
    let outcome = match take_over(root, Duration::from_secs(300))? {
        Takeover::Acquired(lock) => return Ok(Claim::Locked(lock)),
        Takeover::Refused => tr!("session.messages.takeover_refused"),
        Takeover::TimedOut => tr!("session.messages.takeover_timed_out"),
    };
    ask(&notice(outcome));
    Ok(Claim::Declined)
}

pub(crate) fn readable_utc(seconds: u64) -> String {
    let stamp = utc_stamp(seconds);
    match (stamp.get(..10), stamp.get(11..13), stamp.get(13..15)) {
        (Some(day), Some(hour), Some(minute)) => format!("{day} {hour}:{minute}"),
        _ => stamp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_claim_fails_while_project_is_held() {
        let state = asterune_testkit::scratch("claim-state");
        let root = asterune_testkit::scratch("claim-project");
        crate::session::pin_state_for_test(Some(state.clone()));
        let Some(Claim::Locked(first)) = claim_free(&root) else {
            panic!("nobody has the project");
        };
        assert!(claim_free(&root).is_none());
        drop(first);
        assert!(matches!(claim_free(&root), Some(Claim::Locked(_))));
        crate::session::pin_state_for_test(None);
        asterune_platform::fs::remove_dir_all(state).unwrap();
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn times_read_as_dates() {
        assert_eq!(readable_utc(1_789_996_293), "2026-09-21 13:11");
    }
}
