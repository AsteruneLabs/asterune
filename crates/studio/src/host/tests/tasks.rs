use crate::StudioDocument;
use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;
use asterune_game_core::gui::access::{AccessibleRole, Checked, Expanded};

use super::*;

struct Mounted {
    host: Rc<StudioHost>,
    probe: ShellProbe,
    _gpu: asterune_engine::GpuLease,
}

fn mount(project: StudioProject) -> Option<Mounted> {
    let gpu = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe =
        shell::probe(&config(), bridge, (1600, 900), 60, true).expect("mount the Studio interface");
    probe.rgba.as_ref()?;
    Some(Mounted {
        host,
        probe,
        _gpu: gpu,
    })
}

fn track(host: &StudioHost, title: &str) -> u64 {
    host.invoke("tasks.track", &json!({ "title": title, "icon": "terrain" }))
        .unwrap()
        .as_u64()
        .expect("a task id")
}

fn state(host: &StudioHost, id: u64) -> String {
    let list = host.invoke("tasks.list", &json!({})).unwrap();
    list["live"]
        .as_array()
        .into_iter()
        .chain(list["finished"].as_array())
        .flatten()
        .find(|task| task["id"] == id)
        .and_then(|task| task["state"].as_str())
        .unwrap_or("gone")
        .to_owned()
}

#[test]
fn task_flyout_lists_and_cancels_work() {
    let Some(Mounted {
        host,
        mut probe,
        _gpu,
    }) = mount(scratch_project("tasks-chip"))
    else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    assert!(
        !probe.shown("InboxChipLabel"),
        "a plain bell while nothing runs"
    );
    let id = track(&host, "Baking lights");
    host.invoke(
        "tasks.report",
        &json!({ "id": id, "progress": 0.4, "stage": "Probes" }),
    )
    .unwrap();
    probe.step(4);
    assert!(
        probe.shown("InboxChipRing"),
        "the button's ring fills while work runs"
    );
    assert_eq!(probe.content("InboxChipMeter").as_deref(), Some("40%"));
    assert_eq!(
        probe.content("InboxChipLabel").as_deref(),
        Some("Baking lights")
    );
    probe.step(20);
    let shell_redraws = probe.counter("Redraw_shell");
    host.invoke(
        "tasks.report",
        &json!({ "id": id, "progress": 0.6, "stage": "Probes" }),
    )
    .unwrap();
    assert!(probe.step_until(5.0, |probe| {
        probe.content("InboxChipMeter").as_deref() == Some("60%")
    }));
    assert_eq!(
        probe.counter("Redraw_shell"),
        shell_redraws,
        "progress updates the chip without rebuilding the shell"
    );

    assert!(probe.press("InboxChip", 4));
    assert!(probe.shown("InboxFlyout"), "the button opens the inbox");
    let stage = probe.text_under(&format!("InboxLive_task-{id}"));
    assert!(stage.iter().any(|line| line == "Probes"), "{stage:?}");
    assert!(
        stage.iter().any(|line| line.starts_with("60%")),
        "{stage:?}"
    );
    assert!(probe.hover(&format!("InboxLive_task-{id}"), (1200.0, 140.0), 4));
    assert!(probe.press(&format!("InboxCancel_task-{id}"), 4));
    assert_eq!(state(&host, id), "cancelling", "its owner is asked to stop");
    host.invoke("tasks.end", &json!({ "id": id, "state": "cancelled" }))
        .unwrap();
    probe.step(4);
    assert!(probe.shown(&format!("InboxRow_task-{id}")));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn open_update_row(probe: &mut ShellProbe) -> String {
    probe.step(10);
    assert!(probe.press("InboxChip", 4));
    let row = probe
        .elements
        .iter()
        .map(|(name, _)| name.clone())
        .find(|name| name.starts_with("InboxRow_"))
        .expect("the update's row");
    assert!(probe.press(&row, 6));
    for _ in 0..4 {
        probe.step(4);
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    let slug = row.trim_start_matches("InboxRow_").to_string();
    assert!(
        probe.shown(&format!("InboxNotes_{slug}")),
        "the notes open under the row"
    );
    slug
}

#[test]
fn long_notes_open_in_dialog() {
    crate::updates::pin_startup_for_test(Some(crate::home::tests::updated_with(
        crate::home::tests::RICH_NOTES,
    )));
    let Some(Mounted { mut probe, .. }) = mount(scratch_project("inbox-read-all")) else {
        crate::updates::pin_startup_for_test(None);
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let slug = open_update_row(&mut probe);
    assert!(probe.press(&format!("InboxReadAll_{slug}"), 6));
    assert!(
        probe.holds("InboxNotesDialog"),
        "the notes open in a dialog"
    );
    assert!(probe.holds("InboxNotesMarkdown"));
    assert!(
        probe.holds("MarkdownFootnotes"),
        "whole, to their footnotes"
    );
    assert!(
        !probe.shown(&format!("InboxRow_{slug}")),
        "the inbox closed behind it"
    );
    assert!(probe.press("InboxNotesClose", 4));
    assert!(!probe.holds("InboxNotesDialog"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    crate::updates::pin_startup_for_test(None);
}

#[test]
#[ignore]
fn inbox_notes_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the inbox capture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    crate::updates::pin_startup_for_test(Some(crate::home::tests::updated_with(
        crate::home::tests::RICH_NOTES,
    )));
    let Some(Mounted { mut probe, .. }) = mount(scratch_project("inbox-notes")) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let slug = open_update_row(&mut probe);
    let shot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        let rgba = probe.rgba.take().expect("a capture");
        let path = dir.join(name);
        image::RgbaImage::from_raw(1600, 900, rgba)
            .unwrap()
            .save(&path)
            .unwrap();
        eprintln!("wrote {}", path.display());
    };
    shot(&mut probe, "inbox-notes.png");
    assert!(probe.press(&format!("InboxReadAll_{slug}"), 6));
    for _ in 0..6 {
        probe.step(4);
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    shot(&mut probe, "inbox-notes-dialog.png");
    crate::updates::pin_startup_for_test(None);
}

#[test]
fn failed_task_leaves_toast_with_reason() {
    let Some(Mounted {
        host,
        mut probe,
        _gpu,
    }) = mount(scratch_project("tasks-toast"))
    else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let id = track(&host, "Exporting Lobby");
    probe.step(2);
    host.invoke(
        "tasks.end",
        &json!({ "id": id, "state": "failed", "message": "The disk is full." }),
    )
    .unwrap();
    probe.step(4);
    let toast = format!("TaskToast_{id}");
    assert!(probe.shown(&toast), "a failure stays as a toast");
    assert!(
        probe
            .text_under(&toast)
            .iter()
            .any(|line| line == "The disk is full."),
        "{:?}",
        probe.text_under(&toast)
    );
    let offers = probe.text_under(&toast);
    let details = offers.iter().filter(|line| *line == "Details").count();
    assert_eq!(details, 1, "{offers:?}");
    assert!(!probe.holds("TaskInspect"), "Inspect is in the inbox's row");
    assert_eq!(
        probe.content("InboxCountText").as_deref(),
        Some("1"),
        "the inbox counts the failure as unread"
    );
    assert!(probe.press(&format!("ToastDetails_task-{id}"), 6));
    assert!(probe.shown("InboxFlyout"), "Details opens the inbox");
    assert!(
        probe.shown(&format!("InboxDetail_task-{id}")),
        "at the task"
    );
    probe.step(30);
    assert!(!probe.shown(&toast), "and its toast went back in");
    assert_eq!(
        probe.content("InboxCountText").as_deref(),
        Some(""),
        "seen, it is no longer counted"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn inbox_supports_keyboard_and_screen_reader() {
    let Some(Mounted {
        host,
        mut probe,
        _gpu,
    }) = mount(scratch_project("tasks-access"))
    else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let id = track(&host, "Exporting Lobby");
    probe.step(2);
    host.invoke(
        "tasks.end",
        &json!({ "id": id, "state": "failed", "message": "The disk is full." }),
    )
    .unwrap();
    probe.step(4);
    let said = probe.announced();
    assert!(
        said.iter().any(|line| line.contains("The disk is full.")),
        "a screen reader hears the failure the corner shows: {said:?}"
    );

    let tree = probe.accessibility();
    let chip = tree.named("InboxChip").expect("the inbox button");
    assert_eq!(chip.name, "Inbox");
    assert!(
        chip.description.contains('1'),
        "it says what is unread: {:?}",
        chip.description
    );
    assert_eq!(chip.expanded, Expanded::Collapsed);

    assert!(probe.press("InboxChip", 6));
    assert!(probe.shown("InboxFlyout"));
    let tree = probe.accessibility();
    let all = tree.named("InboxFilter_all").expect("the All filter");
    assert_eq!((all.role, all.selected), (AccessibleRole::Tab, true));
    let quiet = tree.named("InboxQuiet").expect("Do Not Disturb");
    assert_eq!(
        (quiet.role, quiet.checked),
        (AccessibleRole::Switch, Checked::Off)
    );

    let row = format!("InboxRow_task-{id}");
    for _ in 0..30 {
        if probe.keyboard_focus().as_deref() == Some(row.as_str()) {
            break;
        }
        probe.press_key("Tab", false, false, false, None, 3);
    }
    assert_eq!(
        probe.keyboard_focus().as_deref(),
        Some(row.as_str()),
        "Tab reaches the row"
    );
    let tree = probe.accessibility();
    let spoken = tree.named(&row).unwrap();
    assert_eq!(spoken.role, AccessibleRole::ListItem);
    assert_eq!(spoken.name, "Exporting Lobby");
    let remove = format!("InboxRemove_task-{id}");
    assert_eq!(
        tree.named(&remove).map(|node| node.name.as_str()),
        Some("Remove from inbox"),
        "its buttons show, named, with the keyboard on the row"
    );
    probe.press_key("Tab", false, false, false, None, 3);
    let on = probe.keyboard_focus().unwrap_or_default();
    assert!(
        on.starts_with("Inbox") && on.contains(&format!("task-{id}")) && on != row,
        "the next Tab is on its buttons: {on}"
    );
    assert!(
        probe.shown(&remove),
        "they stay while the keyboard is among them"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn ctrl_s_saves_in_background() {
    let mut project = scratch_project("tasks-save");
    project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("an edit to save");
    assert!(project.is_dirty());
    let Some(Mounted {
        host,
        mut probe,
        _gpu,
    }) = mount(project)
    else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    probe.press_key("KeyS", true, false, false, None, 2);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while host.project.borrow().is_dirty() {
        assert!(std::time::Instant::now() < until, "the save never finished");
        probe.step(2);
    }
    let list = host.invoke("tasks.list", &json!({})).unwrap();
    assert_eq!(list["finished"][0]["kind"], "project.save", "{list}");
    assert_eq!(list["finished"][0]["state"], "done", "{list}");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn close_can_wait_for_running_tasks() {
    let Some(Mounted {
        host,
        mut probe,
        _gpu,
    }) = mount(scratch_project("tasks-close"))
    else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let id = track(&host, "Importing Bistro");
    probe.step(2);
    probe.request_close(6);
    assert!(probe.shown("UnsavedChangesDialog"), "Studio asks first");
    assert!(probe.shown("SessionFinish"));
    assert!(probe.press("SessionFinish", 4));
    assert!(!probe.window_closed(), "it waits for the work");
    assert!(probe.shown("RunningTasks"), "and shows what it waits for");
    host.invoke("tasks.end", &json!({ "id": id, "state": "done" }))
        .unwrap();
    probe.step(6);
    assert!(probe.window_closed(), "then closes by itself");
}

#[test]
fn immediate_quit_cancels_tasks_but_waits_for_save() {
    let Some(Mounted {
        host,
        mut probe,
        _gpu,
    }) = mount(scratch_project("tasks-quit"))
    else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let id = track(&host, "Generating terrain");
    probe.step(2);
    probe.request_close(6);
    assert!(probe.press("SessionQuitNow", 6));
    assert_eq!(state(&host, id), "cancelling");
    assert!(probe.window_closed());
}

#[test]
#[ignore]
fn tasks_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let Some(Mounted {
        host,
        mut probe,
        _gpu,
    }) = mount(scratch_project("tasks-capture"))
    else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let write = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    let center = |probe: &ShellProbe, name: &str| -> (f32, f32) {
        probe
            .rect(name)
            .map_or((1200.0, 300.0), |r| (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0))
    };
    let end = |id: u64, state: &str, message: &str| {
        host.invoke(
            "tasks.end",
            &json!({ "id": id, "state": state, "message": message }),
        )
        .unwrap();
    };
    let mut failures = Vec::new();
    for (title, icon, state, message) in [
        (
            "Union 4 parts",
            "combine",
            "failed",
            "The parts changed while they were being combined.",
        ),
        ("Adding 12 assets", "folder", "done", "Imported 12 assets"),
        ("Saving Lobby", "save", "done", "Wrote 2 files"),
        (
            "Generating terrain",
            "terrain",
            "done",
            "41,210 cells changed",
        ),
        ("Saving Lobby", "save", "done", "Wrote 2 files"),
        ("Saving Lobby", "save", "done", "Wrote 1 file"),
        ("Opening Arena", "folder", "done", ""),
        ("Saving Lobby", "save", "done", "Wrote 3 files"),
        (
            "Exporting a Chrome trace",
            "gauge",
            "done",
            "Exported Client as a Chrome trace",
        ),
    ] {
        let id = host
            .invoke("tasks.track", &json!({ "title": title, "icon": icon }))
            .unwrap()
            .as_u64()
            .expect("a task id");
        end(id, state, message);
        if state == "failed" {
            failures.push(id);
        }
    }
    probe.step(30);
    host.push(json!({
        "kind": "toast",
        "tone": "success",
        "text": "Placed 24 spawn points along the track.",
        "source": { "kind": "plugin", "label": "Level Tools", "icon": "toolbox" },
    }));
    probe.step(20);
    let saving = track(&host, "Saving Lobby");
    let failed = track(&host, "Exporting Lobby");
    probe.step(30);
    end(saving, "done", "Wrote 3 files");
    end(
        failed,
        "failed",
        "Android signing failed: the keystore password was not accepted.",
    );
    probe.step(10);
    host.toast(
        "success",
        ("Devices", "devices"),
        "Pixel 8 paired",
        "It connects to Studio by itself from now on.",
    );
    let generating = track(&host, "Generating terrain");
    host.invoke(
        "tasks.report",
        &json!({ "id": generating, "progress": 0.62, "stage": "Shaping terrain" }),
    )
    .unwrap();
    let reading = track(&host, "Reading Bistro.fbx");
    host.invoke(
        "tasks.report",
        &json!({ "id": reading, "stage": "Reading meshes, materials and textures" }),
    )
    .unwrap();
    probe.step(40);
    write(&mut probe, "studio-inbox-toasts.png");
    probe.press("InboxChip", 20);
    write(&mut probe, "studio-inbox.png");
    probe.press(&format!("InboxRow_task-{failed}"), 20);
    write(&mut probe, "studio-inbox-details.png");
    probe.press(&format!("InboxRow_task-{failed}"), 10);
    probe.press("InboxFilter_notices", 20);
    write(&mut probe, "studio-inbox-notices.png");
    probe.press("InboxFilter_all", 10);
    for id in failures.iter().chain([&failed]) {
        let row = format!("InboxRow_task-{id}");
        let at = center(&probe, &row);
        probe.hover(&row, at, 3);
        probe.press(&format!("InboxRemove_task-{id}"), 4);
    }
    end(generating, "done", "41,210 cells changed");
    end(reading, "done", "");
    probe.step(20);
    write(&mut probe, "studio-inbox-history.png");
    probe.press("InboxQuiet", 10);
    probe.press("InboxChip", 10);
    host.toast(
        "warning",
        ("Devices", "devices"),
        "Pixel 8 disconnected",
        "Plug it back in, or pair it over Wi-Fi.",
    );
    let broke = track(&host, "Placing Bistro");
    probe.step(4);
    end(
        broke,
        "failed",
        "The parts changed while they were being combined; nothing was replaced.",
    );
    probe.step(240);
    write(&mut probe, "studio-inbox-quiet.png");
    probe.press("InboxChip", 20);
    write(&mut probe, "studio-inbox-quiet-open.png");
    probe.press("InboxQuiet", 10);
    probe.press("InboxChip", 10);
    let late = track(&host, "Baking lighting");
    probe.step(4);
    end(
        late,
        "failed",
        "The volume has no probes; place a probe grid first.",
    );
    host.push(json!({
        "kind": "toast",
        "tone": "info",
        "text": "Copied 3 objects.",
    }));
    probe.step(45);
    let pointed = format!("TaskToast_{late}");
    let at = center(&probe, &pointed);
    probe.hover(&pointed, at, 30);
    write(&mut probe, "studio-inbox-toast-hover.png");
    probe.unhover(&pointed, 40);
    let running = track(&host, "Generating terrain");
    probe.step(30);
    probe.request_close(20);
    write(&mut probe, "studio-tasks-close.png");
    probe.press("SessionFinish", 20);
    write(&mut probe, "studio-tasks-waiting.png");
    end(running, "done", "");
}

#[test]
#[ignore]
fn background_tasks_preserve_ui_responsiveness() {
    use std::time::{Duration, Instant};
    let host = StudioHost::new(scratch_project("tasks-budget"));
    host.invoke(
        "terrain.generate",
        &json!({ "min": [-1024, -64, -1024], "max": [1024, 192, 1024], "seed": 3 }),
    )
    .expect("a heavy place");
    let held = |host: &StudioHost, start: &dyn Fn()| -> (Duration, Duration) {
        let began = Instant::now();
        let mut busy = Duration::ZERO;
        let call = Instant::now();
        start();
        busy += call.elapsed();
        let until = Instant::now() + Duration::from_secs(120);
        loop {
            let list = host.invoke("tasks.list", &json!({})).unwrap();
            if list["live"].as_array().is_none_or(|live| live.is_empty()) {
                break;
            }
            assert!(Instant::now() < until, "the work never finished");
            let frame = Instant::now();
            asterune_engine::HostBridge::poll(host);
            busy += frame.elapsed();
            std::thread::sleep(Duration::from_millis(4));
        }
        (busy, began.elapsed())
    };
    let blocking = {
        host.project.borrow_mut().document_mut().mark_unsaved();
        let began = Instant::now();
        host.invoke("project.save", &json!({})).unwrap();
        began.elapsed()
    };
    host.project.borrow_mut().document_mut().mark_unsaved();
    let (save_busy, save_total) = held(&host, &|| {
        host.invoke("project.saveInBackground", &json!(null))
            .unwrap();
    });
    let (terrain_busy, terrain_total) = held(&host, &|| {
        host.invoke(
            "terrain.generate",
            &json!({ "min": [-1024, -64, -1024], "max": [1024, 192, 1024], "seed": 4, "background": true }),
        )
        .unwrap();
    });
    eprintln!(
        "save: blocking {blocking:?}; background holds the interface {save_busy:?} of {save_total:?}\n\
         terrain: background holds the interface {terrain_busy:?} of {terrain_total:?}\n\
         stalls: {}",
        host.invoke("tasks.stalls", &json!({})).unwrap()
    );
    assert!(save_busy * 2 < blocking, "{save_busy:?} vs {blocking:?}");
}

#[test]
fn queued_document_work_never_starts_on_replacement_document() {
    use crate::tasks::{Commit, Spec, State, TaskContext};
    let host = StudioHost::new(scratch_project("task-document-start"));
    let started = Rc::new(std::cell::Cell::new(false));
    let did_start = Rc::clone(&started);
    let id = host.run_document_task(
        Spec::new("test", "Prepared for this document").writes(),
        move |_: &StudioHost| {
            did_start.set(true);
            Ok(|_: &TaskContext| Ok(()))
        },
        |_: &StudioHost, ()| Ok(Commit::done()),
    );
    *host.project.borrow_mut().document_mut() = StudioDocument::blank();
    host.pump_tasks();
    assert!(!started.get());
    assert_eq!(host.tasks.borrow().record(id).unwrap().state, State::Failed);
    assert!(host.invoke("tasks.retry", &json!({ "id": id })).is_err());
}

#[test]
fn running_document_work_never_commits_to_replacement_document() {
    use crate::tasks::{Commit, Spec, State, TaskContext};
    let host = StudioHost::new(scratch_project("task-document-commit"));
    let (ready, answered) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let committed = Rc::new(std::cell::Cell::new(false));
    let did_commit = Rc::clone(&committed);
    let id = host.run_document_task(
        Spec::new("test", "Work for this document").blocking(),
        move |_: &StudioHost| {
            Ok(move |_: &TaskContext| {
                ready.send(()).unwrap();
                released.recv().unwrap();
                Ok(())
            })
        },
        move |_: &StudioHost, ()| {
            did_commit.set(true);
            Ok(Commit::done())
        },
    );
    crate::tasks::pump(&*host, &host.tasks, std::time::Duration::ZERO);
    answered
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    *host.project.borrow_mut().document_mut() = StudioDocument::blank();
    release.send(()).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while host.tasks.borrow().is_live(id) {
        assert!(std::time::Instant::now() < until);
        host.pump_tasks();
        std::thread::yield_now();
    }
    assert!(!committed.get());
    assert_eq!(host.tasks.borrow().record(id).unwrap().state, State::Failed);
}

#[test]
fn retry_requires_finished_task_and_preserves_owner() {
    use crate::tasks::{Commit, Owner, Spec, TaskContext, TaskError};
    let host = StudioHost::new(scratch_project("task-retry"));
    let owner = Owner::Agent("Builder".into());
    let id = host.tasks.borrow_mut().run(
        Spec::new("test", "A save to retry")
            .owner(owner.clone())
            .retry("project.saveInBackground", &json!(null)),
        |_: &StudioHost| -> Result<fn(&TaskContext) -> Result<(), TaskError>, TaskError> {
            Err("refused".into())
        },
        |_: &StudioHost, ()| Ok(Commit::done()),
    );
    assert!(host.invoke("tasks.retry", &json!({ "id": id })).is_err());
    host.pump_tasks();
    let retried = host.invoke("tasks.retry", &json!({ "id": id })).unwrap();
    let new_id = retried["task"].as_u64().unwrap();
    assert_eq!(
        host.tasks.borrow().record(new_id).unwrap().spec.owner,
        owner
    );
    assert!(host.tasks.borrow().record(id).is_none());
    assert_eq!(host.task_owner(), Owner::Studio);
}

#[test]
fn rejected_retries_keep_original_failure() {
    use crate::tasks::{Commit, Spec, TaskContext, TaskError};
    let host = StudioHost::new(scratch_project("task-retry-refusal"));
    let id = host.tasks.borrow_mut().run(
        Spec::new("test", "Cannot retry").retry("no.such.method", &json!({})),
        |_: &StudioHost| -> Result<fn(&TaskContext) -> Result<(), TaskError>, TaskError> {
            Err("original failure".into())
        },
        |_: &StudioHost, ()| Ok(Commit::done()),
    );
    host.pump_tasks();
    assert!(host.invoke("tasks.retry", &json!({ "id": id })).is_err());
    assert_eq!(
        host.tasks.borrow().record(id).unwrap().error.as_deref(),
        Some("original failure")
    );
}

#[test]
fn synchronous_file_operations_respect_background_claims() {
    let host = StudioHost::new(scratch_project("task-files"));
    let save = host
        .invoke("project.saveInBackground", &json!(null))
        .unwrap();
    assert!(host.invoke("project.save", &json!(null)).is_err());
    assert!(host.invoke("session.reloadFromDisk", &json!({})).is_err());
    assert_eq!(
        host.tasks
            .borrow()
            .record(save["task"].as_u64().unwrap())
            .unwrap()
            .state,
        crate::tasks::State::Queued
    );
}

#[test]
fn quiet_writers_finish_before_session_releases_recovery() {
    use crate::tasks::{Spec, State};
    let host = StudioHost::new(scratch_project("task-quiet-writer"));
    let id = host
        .tasks
        .borrow_mut()
        .track(Spec::new("session.autosave", "Autosaving").quiet().writes());
    assert_eq!(
        host.invoke("tasks.unfinished", &Value::Null)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(host.invoke("session.finish", &Value::Null).is_err());
    host.tasks.borrow_mut().end(id, State::Done, None);
    assert!(host.invoke("session.finish", &Value::Null).is_ok());
}

#[test]
fn task_completion_prompts_for_new_edits() {
    let Some(Mounted {
        host,
        mut probe,
        _gpu,
    }) = mount(scratch_project("task-close-edits"))
    else {
        return;
    };
    let id = track(&host, "Importing a model");
    probe.step(2);
    probe.request_close(4);
    assert!(probe.press("SessionFinish", 4));
    host.project
        .borrow_mut()
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    host.invoke("tasks.end", &json!({ "id": id, "state": "done" }))
        .unwrap();
    probe.step(6);
    assert!(!probe.window_closed(), "task results still need saving");
    assert!(probe.shown("SessionSave"));
    assert!(probe.logs.is_empty(), "{:?}", probe.logs);
}

#[test]
fn close_save_waits_for_tasks_before_snapshot() {
    let mut project = scratch_project("task-close-save-last");
    project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    let Some(Mounted {
        host,
        mut probe,
        _gpu,
    }) = mount(project)
    else {
        return;
    };
    let id = track(&host, "Adding another part");
    probe.step(2);
    probe.request_close(4);
    assert!(probe.press("SessionSave", 4));
    assert!(
        !host.tasks.borrow().describe()["live"]
            .as_array()
            .unwrap()
            .iter()
            .any(|task| task["kind"] == "project.save")
    );
    host.project
        .borrow_mut()
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    host.invoke("tasks.end", &json!({ "id": id, "state": "done" }))
        .unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !probe.window_closed() {
        assert!(std::time::Instant::now() < until);
        probe.step(2);
    }
    assert!(!host.project.borrow().is_dirty());
    let reopened = StudioProject::open(host.project.borrow().root()).unwrap();
    let parts = reopened
        .document()
        .arena()
        .iter()
        .filter(|node| node.name == "Block")
        .count();
    assert_eq!(parts, 2);
    assert!(probe.logs.is_empty(), "{:?}", probe.logs);
}

#[test]
fn forced_recovery_copy_supersedes_queued_autosave() {
    let state = asterune_testkit::scratch("task-recovery-order-state");
    crate::session::pin_state_for_test(Some(state));
    let host = StudioHost::new(scratch_project("task-recovery-order"));
    host.project
        .borrow_mut()
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    host.invoke("session.snapshot", &json!({ "background": true }))
        .unwrap();
    host.project
        .borrow_mut()
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    host.device_lost(&json!({ "reason": "test" }));
    host.pump_tasks();
    let recovery =
        crate::session::recovery::Recovery::for_project(host.project.borrow().root()).unwrap();
    let (meta, overlay) = recovery.read("main").unwrap();
    assert_eq!(meta.reason, "device");
    assert_eq!(
        overlay
            .keys()
            .filter(|path| path.starts_with("scenes/main/Block"))
            .count(),
        2,
        "the copy holds the two new parts' files, and only those: {:?}",
        overlay.keys().collect::<Vec<_>>()
    );
    crate::session::pin_state_for_test(None);
}

#[test]
fn late_autosave_preserves_only_dirty_editor_buffers() {
    for buffered in [false, true] {
        let state = asterune_testkit::scratch(&format!("task-recovery-saved-{buffered}"));
        crate::session::pin_state_for_test(Some(state));
        let host = StudioHost::new(scratch_project(&format!("task-recovery-saved-{buffered}")));
        host.project
            .borrow_mut()
            .document_mut()
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        let buffers = if buffered {
            json!({ "42": "unsaved editor text" })
        } else {
            json!({})
        };
        host.invoke(
            "session.snapshot",
            &json!({ "background": true, "buffers": buffers }),
        )
        .unwrap();
        host.invoke("project.save", &Value::Null).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while host.tasks.borrow().busy("recovery") {
            assert!(std::time::Instant::now() < until);
            host.pump_tasks();
            std::thread::yield_now();
        }
        let recovery =
            crate::session::recovery::Recovery::for_project(host.project.borrow().root()).unwrap();
        assert_eq!(recovery.read("main").is_some(), buffered);
        if buffered {
            let buffers = recovery.meta("main").unwrap().buffers;
            assert_eq!(
                buffers.values().collect::<Vec<_>>(),
                ["unsaved editor text"],
                "{buffers:?}"
            );
        }
        crate::session::pin_state_for_test(None);
    }
}

pub(super) fn run_feature_spec(source: &str, name: &str) -> Vec<String> {
    use asterune_game_core::{ScriptHost, ScriptLogLevel, World, WorldRef};
    let mut world = World::new();
    crate::studio_assets::install_modules(&mut world);
    let host = ScriptHost::new_studio(WorldRef::new(world), name).unwrap();
    host.run_internal(source, name).expect("execute the spec");
    let mut logs = host.drain_logs();
    for _ in 0..120 {
        let done = |log: &asterune_game_core::ScriptLog| {
            log.level == ScriptLogLevel::Error || log.message.contains("cases passed")
        };
        if logs.iter().any(done) {
            break;
        }
        host.step(1.0 / 60.0);
        logs.extend(host.drain_logs());
    }
    for log in logs
        .iter()
        .filter(|log| log.message.starts_with("COLLABORATE_BENCH"))
    {
        eprintln!("{}", log.message);
    }
    let errors: Vec<&str> = logs
        .iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message.as_str())
        .collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    assert!(
        logs.iter().any(|log| log.message.contains("cases passed")),
        "{name} did not finish: {logs:?}"
    );
    logs.into_iter().map(|log| log.message).collect()
}

#[test]
fn tasks_feature_passes_isolated_spec() {
    run_feature_spec(include_str!("tasks_feature.astra"), "tasks_feature");
}

#[test]
fn profiler_feature_polls_steps_and_pauses_without_studio() {
    run_feature_spec(include_str!("profiler_feature.astra"), "profiler_feature");
}

#[test]
fn save_entry_points_share_workflow() {
    run_feature_spec(include_str!("save_feature.astra"), "save_feature");
}

#[test]
fn command_lifetime_matches_scope() {
    run_feature_spec(include_str!("scoped_commands.astra"), "scoped_commands");
}

#[test]
fn selection_state_is_shared() {
    run_feature_spec(include_str!("selection_feature.astra"), "selection_feature");
}

#[test]
fn explorer_chooses_reveals_and_parks() {
    run_feature_spec(include_str!("explorer_feature.astra"), "explorer_feature");
}

#[test]
fn lighting_panel_reports_bake_failure() {
    run_feature_spec(include_str!("lighting_feature.astra"), "lighting_feature");
}

#[test]
fn inbox_tracks_unread_notices_and_tasks() {
    run_feature_spec(include_str!("inbox_feature.astra"), "inbox_feature");
}

#[test]
fn update_status_reports_restart_requirement() {
    run_feature_spec(include_str!("updates_feature.astra"), "updates_feature");
}

#[test]
fn project_commands_use_typed_destinations_and_session_guard() {
    run_feature_spec(include_str!("projects_feature.astra"), "projects_feature");
}

#[test]
fn setup_views_keep_root_and_release_scoped_resources() {
    run_feature_spec(
        include_str!("setup_views_feature.astra"),
        "setup_views_feature",
    );
}

#[test]
fn gesture_feature_passes_isolated_spec() {
    run_feature_spec(include_str!("gesture_feature.astra"), "gesture_feature");
}

#[test]
fn inspector_displays_and_cancels_task() {
    let Some(Mounted {
        host,
        mut probe,
        _gpu,
    }) = mount(scratch_project("tasks-inspector"))
    else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let id = track(&host, "Baking lights");
    host.invoke(
        "tasks.report",
        &json!({ "id": id, "progress": 0.4, "stage": "Probes" }),
    )
    .unwrap();
    probe.step(4);
    assert!(probe.press("InboxChip", 4));
    let row = format!("InboxLive_task-{id}");
    assert!(probe.hover(&row, (1200.0, 140.0), 4));
    assert!(
        probe.press(&format!("InboxAction_task-{id}_1"), 6),
        "a live row offers its details"
    );

    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Baking lights")
    );
    let said = probe.text_under("PropertiesPanel");
    for line in ["Running", "Probes", "40%"] {
        assert!(
            said.iter().any(|text| text == line),
            "the page says {line:?}: {said:?}"
        );
    }
    host.invoke(
        "tasks.report",
        &json!({ "id": id, "progress": 0.7, "stage": "Lightmaps" }),
    )
    .unwrap();
    assert!(
        probe.step_until(5.0, |probe| probe
            .text_under("PropertiesPanel")
            .iter()
            .any(|text| text == "70%")),
        "the page follows the task as it runs"
    );
    assert!(run_inspector_tool(&mut probe, "tasks.cancel", 6));
    assert_eq!(
        state(&host, id),
        "cancelling",
        "Cancel on the strip asks its owner to stop"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
