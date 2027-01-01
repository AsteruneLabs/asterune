use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::test_support::{self, CollaborateServer, start_collaborate_server};
use asterune_game_core::instance::ClassId;

fn pump(hosts: &[&StudioHost]) {
    for host in hosts {
        host.poll();
    }
    std::thread::sleep(Duration::from_millis(10));
}

fn until<T>(hosts: &[&StudioHost], what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        pump(hosts);
        if let Some(value) = ready() {
            return value;
        }
    }
    let states: Vec<Value> = hosts
        .iter()
        .map(|host| {
            host.invoke("collaborate.state", &json!({}))
                .unwrap_or_default()
        })
        .collect();
    panic!("timed out waiting for {what}: {states:#?}");
}

fn state(host: &StudioHost) -> Value {
    host.invoke("collaborate.state", &json!({}))
        .expect("collaborate.state")
}

fn named(host: &StudioHost, name: &str) -> Option<InstanceId> {
    let project = host.project.borrow();
    let arena = project.document().arena();
    arena
        .iter()
        .find(|node| node.name == name && node.class == ClassId::Object)
        .map(|node| node.id)
}

fn command(host: &StudioHost, command: Value) {
    host.invoke("document.command", &json!({ "command": command }))
        .expect("the command runs");
}

fn share(host: &StudioHost, collab: &CollaborateServer) -> String {
    host.invoke(
        "collaborate.inspectInvite",
        &json!({ "link": collab.invite }),
    )
    .expect("the invite is looked at");
    until(&[host], "the invite", || {
        state(host)["invite"].is_object().then_some(())
    });
    host.invoke("collaborate.acceptInvite", &json!({ "name": "Ana" }))
        .expect("the invite is taken");
    until(&[host], "signing in", || {
        state(host)["servers"][0]["account"]
            .is_object()
            .then_some(())
    });
    host.invoke(
        "collaborate.share",
        &json!({ "url": collab.url, "name": "Castle" }),
    )
    .expect("sharing starts");
    until(&[host], "the share to go live", || {
        let live = &state(host)["live"];
        (live["status"] == "live" && live["waiting"] == 0)
            .then(|| live["project"].as_str().unwrap().to_owned())
    })
}

fn open(root: &Path) -> Rc<StudioHost> {
    let host = StudioHost::new(StudioProject::open(root).expect("the folder opens"));
    until(&[&host], "the scene to load", || {
        (!host.project.borrow().is_pending()).then_some(())
    });
    host
}

#[test]
fn studio_edits_sync_bidirectionally() {
    let Some(collab) = start_collaborate_server("edits") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-edits", "Castle");
    let root_a = project.root().to_path_buf();
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);

    let parent = asterune_testkit::scratch("studio-collaborate-edits-b");
    a.invoke(
        "collaborate.clone",
        &json!({ "url": collab.url, "project": slug, "parent": parent }),
    )
    .expect("cloning starts");
    let root_b = until(&[&a], "the clone", || {
        state(&a)["cloned"].as_str().map(PathBuf::from)
    });
    let b = open(&root_b);
    until(&[&a, &b], "B to go live", || {
        (state(&b)["live"]["status"] == "live").then_some(())
    });
    let people = state(&a)["live"]["people"].as_array().map_or(0, Vec::len);
    assert_eq!(people, 2, "{:#?}", state(&a));

    let before: Vec<InstanceId> = a
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .map(|node| node.id)
        .collect();
    command(&a, json!({ "command": "insertObject" }));
    let made = a
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| !before.contains(&node.id) && node.class == ClassId::Object)
        .map(|node| node.id)
        .expect("a new object");
    command(
        &a,
        json!({ "command": "rename", "id": made, "name": "Crate" }),
    );
    until(&[&a, &b], "the crate on B", || named(&b, "Crate"));

    let crate_b = named(&b, "Crate").unwrap();
    command(
        &b,
        json!({ "command": "rename", "id": crate_b, "name": "Barrel" }),
    );
    until(&[&a, &b], "the rename on A", || named(&a, "Barrel"));
    assert!(named(&a, "Crate").is_none());

    let holds_barrel = |root: &Path| {
        walk(root)
            .into_iter()
            .filter(|path| !path.starts_with(root.join(".asterune")))
            .any(|path| {
                path.to_string_lossy().contains("Barrel")
                    || std::fs::read_to_string(path).is_ok_and(|text| text.contains("\"Barrel\""))
            })
    };
    until(&[&a, &b], "both folders to be written", || {
        (holds_barrel(&root_a) && holds_barrel(&root_b)).then_some(())
    });

    let settings_a = root_a.join("settings.json");
    let mut settings: serde_json::Value = std::fs::read_to_string(&settings_a)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({}));
    settings["collaborateTestMarker"] = json!(42);
    std::fs::write(
        &settings_a,
        serde_json::to_string_pretty(&settings).unwrap(),
    )
    .unwrap();
    until(&[&a, &b], "settings.json on B", || {
        std::fs::read_to_string(root_b.join("settings.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .filter(|settings| settings["collaborateTestMarker"] == 42)
    });
}

#[test]
fn undo_preserves_remote_edits() {
    let Some(collab) = start_collaborate_server("undo") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-undo", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let parent = asterune_testkit::scratch("studio-collaborate-undo-b");
    a.invoke(
        "collaborate.clone",
        &json!({ "url": collab.url, "project": slug, "parent": parent }),
    )
    .unwrap();
    let root_b = until(&[&a], "the clone", || {
        state(&a)["cloned"].as_str().map(PathBuf::from)
    });
    let b = open(&root_b);
    until(&[&a, &b], "B to go live", || {
        (state(&b)["live"]["status"] == "live").then_some(())
    });

    let before: Vec<InstanceId> = a
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .map(|node| node.id)
        .collect();
    command(&a, json!({ "command": "insertObject" }));
    let made = a
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| !before.contains(&node.id) && node.class == ClassId::Object)
        .map(|node| node.id)
        .unwrap();
    command(
        &a,
        json!({ "command": "rename", "id": made, "name": "Tower" }),
    );
    until(&[&a, &b], "the tower on B", || named(&b, "Tower"));
    let before_b: Vec<InstanceId> = b
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .map(|node| node.id)
        .collect();
    command(&b, json!({ "command": "insertObject" }));
    let made_b = b
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| !before_b.contains(&node.id) && node.class == ClassId::Object)
        .map(|node| node.id)
        .unwrap();
    command(
        &b,
        json!({ "command": "rename", "id": made_b, "name": "Wall" }),
    );
    until(&[&a, &b], "the wall on A", || named(&a, "Wall"));

    command(&a, json!({ "command": "undo" }));
    pump(&[&a]);
    assert!(
        named(&a, "Tower").is_none(),
        "undo takes the rename back on A"
    );
    until(&[&a, &b], "the undone rename on B", || {
        (named(&b, "Tower").is_none()).then_some(())
    });
    assert!(named(&b, "Wall").is_some(), "B's own object stays");
    assert!(named(&a, "Wall").is_some(), "A's undo leaves B's object");
}

fn walk(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

#[test]
fn locked_workspace_rejects_members_until_unlocked() {
    let Some(collab) = start_collaborate_server("locked") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-locked", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Vic",
        "studio-collaborate-locked-b",
    );
    assert_eq!(state(&a)["live"]["role"], "admin", "the first account");
    assert_eq!(state(&b)["live"]["role"], "member");
    make_script(&a, &b, "Rules", "return 1\n");
    let mut editor = Editor::open(&b, "Rules");
    b.invoke("collaborate.lock", &json!({ "reason": "Mine now" }))
        .unwrap();
    until(&[&a, &b], "the member's lock refused", || {
        social(&b)["notices"]
            .as_array()?
            .iter()
            .any(|notice| {
                notice
                    .as_str()
                    .is_some_and(|text| text.contains("only admins"))
            })
            .then_some(())
    });
    assert!(
        state(&a)["live"]["locked"].is_null(),
        "a member cannot lock"
    );

    a.invoke("collaborate.lock", &json!({ "reason": "Release freeze" }))
        .unwrap();
    until(&[&a, &b], "the lock on both", || {
        (state(&b)["live"]["readOnly"] == "Release freeze"
            && state(&a)["live"]["locked"] == "Release freeze")
            .then_some(())
    });
    assert!(
        state(&a)["live"]["readOnly"].is_null(),
        "admins still edit a locked workspace"
    );
    let before = b.project.borrow().document().arena().len();
    let refused = b.invoke(
        "document.command",
        &json!({ "command": { "command": "insertObject" } }),
    );
    assert!(refused.is_err(), "the insert is refused");
    assert_eq!(
        b.project.borrow().document().arena().len(),
        before,
        "and taken back"
    );
    editor.type_at(0, "-- mine\n");
    assert_eq!(editor.text, "return 1\n");
    command(&a, json!({ "command": "insertObject" }));
    let made = a.project.borrow().document().selection().next().unwrap();
    command(
        &a,
        json!({ "command": "rename", "id": made, "name": "Gate" }),
    );
    until(&[&a, &b], "the gate on the member", || named(&b, "Gate"));
    assert_eq!(script_source(&a, "Rules").as_deref(), Some("return 1\n"));
    assert_eq!(script_source(&b, "Rules").as_deref(), Some("return 1\n"));

    a.invoke("collaborate.lock", &json!({})).unwrap();
    until(&[&a, &b], "the lock lifted", || {
        (state(&b)["live"]["readOnly"].is_null() && state(&a)["live"]["locked"].is_null())
            .then_some(())
    });
    command(&b, json!({ "command": "insertObject" }));
    let theirs = b.project.borrow().document().selection().next().unwrap();
    command(
        &b,
        json!({ "command": "rename", "id": theirs, "name": "Moat" }),
    );
    until(&[&a, &b], "the member's edit on A", || named(&a, "Moat"));
}

fn invited(
    collab: &CollaborateServer,
    a: &StudioHost,
    slug: &str,
    role: &str,
    name: &str,
    tag: &str,
) -> Rc<StudioHost> {
    a.invoke("collaborate.invite", &json!({ "role": role }))
        .expect("an invite is made");
    let link = until(&[a], "the invite link", || {
        state(a)["inviteLink"].as_str().map(str::to_owned)
    });
    crate::collaborate::fresh_hub_for_test();
    let parent = asterune_testkit::scratch(tag);
    let home = crate::home::HomeHost::new(false);
    home.invoke("collaborate.inspectInvite", &json!({ "link": link }))
        .unwrap();
    let wait_home = |what: &str, ready: &dyn Fn(&Value) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            home.poll();
            a.poll();
            let now = home.invoke("collaborate.state", &json!({})).unwrap();
            if ready(&now) {
                return now;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}: {now:#?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait_home("the invite", &|now| now["invite"].is_object());
    home.invoke("collaborate.acceptInvite", &json!({ "name": name }))
        .unwrap();
    wait_home("their projects", &|now| {
        now["servers"][0]["projects"]
            .as_array()
            .is_some_and(|projects| !projects.is_empty())
    });
    home.invoke(
        "collaborate.clone",
        &json!({ "url": collab.url, "project": slug, "parent": parent }),
    )
    .unwrap();
    let cloned = wait_home("the clone", &|now| now["cloned"].is_string());
    let b = open(&PathBuf::from(cloned["cloned"].as_str().unwrap()));
    until(&[a, &b], "them to go live", || {
        (state(&b)["live"]["status"] == "live").then_some(())
    });
    b
}

fn two_studios(collab: &CollaborateServer, tag: &str) -> (Rc<StudioHost>, Rc<StudioHost>) {
    let project = test_support::scratch_project(tag, "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, collab);
    let parent = asterune_testkit::scratch(&format!("{tag}-b"));
    a.invoke(
        "collaborate.clone",
        &json!({ "url": collab.url, "project": slug, "parent": parent }),
    )
    .unwrap();
    let root_b = until(&[&a], "the clone", || {
        state(&a)["cloned"].as_str().map(PathBuf::from)
    });
    let b = open(&root_b);
    until(&[&a, &b], "B to go live", || {
        (state(&b)["live"]["status"] == "live").then_some(())
    });
    (a, b)
}

#[test]
fn live_collaboration_requires_feature_flag_on_connect() {
    let Some(collab) = start_collaborate_server("experiment") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-experiment", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let parent = asterune_testkit::scratch("studio-collaborate-experiment-b");
    a.invoke(
        "collaborate.clone",
        &json!({ "url": collab.url, "project": slug, "parent": parent }),
    )
    .unwrap();
    let root_b = until(&[&a], "the clone", || {
        state(&a)["cloned"].as_str().map(PathBuf::from)
    });

    let off = || {
        crate::settings::set(crate::settings::EXPERIMENTS, &json!({})).unwrap();
    };
    off();
    let b = open(&root_b);
    let settle = Instant::now() + Duration::from_secs(2);
    while Instant::now() < settle {
        pump(&[&b]);
    }
    assert!(
        state(&b)["live"].is_null(),
        "off, B stays offline: {:#}",
        state(&b)
    );

    test_support::collaborate_on();
    until(&[&b], "B to go live once on", || {
        (state(&b)["live"]["status"] == "live").then_some(())
    });

    off();
    let settle = Instant::now() + Duration::from_millis(500);
    while Instant::now() < settle {
        pump(&[&b]);
    }
    assert_eq!(state(&b)["live"]["status"], "live", "a live link is kept");
}

fn script_source(host: &StudioHost, name: &str) -> Option<String> {
    let project = host.project.borrow();
    let arena = project.document().arena();
    arena
        .iter()
        .find(|node| node.name == name)
        .and_then(|node| match &node.component {
            asterune_game_core::instance::InstanceComponent::Script(script) => {
                Some(script.source.clone())
            }
            _ => None,
        })
}

fn make_script(a: &StudioHost, b: &StudioHost, name: &str, text: &str) {
    let server = a
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| node.class == ClassId::Server)
        .map(|node| node.id)
        .expect("a Server root");
    let before: Vec<InstanceId> = a
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .map(|node| node.id)
        .collect();
    command(
        a,
        json!({ "command": "insert", "class": "ModuleScript", "parent": server }),
    );
    let made = a
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| !before.contains(&node.id) && node.class == ClassId::ModuleScript)
        .map(|node| node.id)
        .unwrap();
    command(a, json!({ "command": "rename", "id": made, "name": name }));
    set_source(a, name, text);
    until(&[a, b], "the script on B", || {
        (script_source(b, name).as_deref() == Some(text)).then_some(())
    });
}

fn set_source(host: &StudioHost, name: &str, text: &str) {
    let id = host
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| node.name == name)
        .map(|node| node.id)
        .unwrap();
    command(
        host,
        json!({ "command": "setProperty", "id": id, "name": "Source", "value": text }),
    );
}

#[test]
fn concurrent_script_edits_preserve_both_inputs() {
    let Some(collab) = start_collaborate_server("script") else {
        return;
    };
    let (a, b) = two_studios(&collab, "studio-collaborate-script");
    make_script(&a, &b, "Rules", "local a = 1\nlocal b = 2\n");
    set_source(&a, "Rules", "local a = 10\nlocal b = 2\n");
    set_source(&b, "Rules", "local a = 1\nlocal b = 20\n");
    let merged = "local a = 10\nlocal b = 20\n";
    until(&[&a, &b], "both edits on both", || {
        (script_source(&a, "Rules").as_deref() == Some(merged)
            && script_source(&b, "Rules").as_deref() == Some(merged))
        .then_some(())
    });
}

struct Editor<'a> {
    host: &'a StudioHost,
    script: InstanceId,
    text: String,
}

impl<'a> Editor<'a> {
    fn open(host: &'a StudioHost, name: &str) -> Self {
        let script = host
            .project
            .borrow()
            .document()
            .arena()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap();
        let text = script_source(host, name).unwrap();
        let mut editor = Self { host, script, text };
        let answer = host
            .invoke(
                "collaborateText.open",
                &json!({ "script": script, "text": editor.text }),
            )
            .unwrap();
        assert_eq!(answer["collaborate"], true, "{answer}");
        editor.take(&answer);
        editor
    }

    fn open_file(host: &'a StudioHost, script: u64, text: String) -> Self {
        let mut editor = Self { host, script, text };
        let answer = host
            .invoke(
                "collaborateText.open",
                &json!({ "script": script, "text": editor.text }),
            )
            .unwrap();
        assert_eq!(answer["collaborate"], true, "{answer}");
        editor.take(&answer);
        editor
    }

    fn take(&mut self, answer: &Value) {
        for patch in answer["patches"].as_array().unwrap() {
            let at = patch["at"].as_u64().unwrap() as usize;
            let removed = patch["removed"].as_u64().unwrap() as usize;
            self.text
                .replace_range(at..at + removed, patch["inserted"].as_str().unwrap());
        }
    }

    fn type_at(&mut self, at: usize, text: &str) {
        self.text.insert_str(at, text);
        let answer = self
            .host
            .invoke(
                "collaborateText.edit",
                &json!({ "script": self.script, "edits": [{ "at": at, "removed": 0, "inserted": text }] }),
            )
            .unwrap();
        self.take(&answer);
    }

    fn pull(&mut self) {
        let answer = self
            .host
            .invoke(
                "collaborateText.edit",
                &json!({ "script": self.script, "edits": [] }),
            )
            .unwrap();
        self.take(&answer);
    }

    fn undo(&mut self) {
        let answer = self
            .host
            .invoke("collaborateText.undo", &json!({ "script": self.script }))
            .unwrap();
        self.take(&answer);
    }
}

#[test]
fn editor_merge_limits_undo_to_local_typing() {
    let Some(collab) = start_collaborate_server("editors") else {
        return;
    };
    let (a, b) = two_studios(&collab, "studio-collaborate-editors");
    make_script(&a, &b, "Rules", "local a = 1\nlocal b = 2\n");
    let mut mine = Editor::open(&a, "Rules");
    let mut theirs = Editor::open(&b, "Rules");
    mine.type_at(11, "0");
    theirs.type_at(23, "0");
    let merged = "local a = 10\nlocal b = 20\n";
    let mut told = false;
    let deadline = Instant::now() + Duration::from_secs(30);
    while mine.text != merged || theirs.text != merged {
        assert!(
            Instant::now() < deadline,
            "editors: {:?} / {:?}",
            mine.text,
            theirs.text
        );
        let _ = a.poll();
        told |= b.poll().iter().any(|event| {
            event["kind"] == "collaborateTextWaiting" && event["script"] == json!(theirs.script)
        });
        mine.pull();
        theirs.pull();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(told, "B's editor was told to ask");
    assert_eq!(
        script_source(&a, "Rules").as_deref(),
        Some(merged),
        "the place has the text"
    );
    assert_eq!(script_source(&b, "Rules").as_deref(), Some(merged));

    mine.undo();
    let undone = "local a = 1\nlocal b = 20\n";
    assert_eq!(mine.text, undone);
    until(&[&a, &b], "the undo on B", || {
        theirs.pull();
        (theirs.text == undone && script_source(&b, "Rules").as_deref() == Some(undone))
            .then_some(())
    });
}

#[test]
fn remote_typing_preserves_local_caret() {
    super::tasks::run_feature_spec(
        include_str!("editor_collaborate_feature.astra"),
        "editor_collaborate_feature",
    );
}

#[test]
#[ignore = "manual: the Collaborate presence performance gate"]
fn collaborate_presence_bench() {
    super::tasks::run_feature_spec(
        include_str!("collaborate_presence_bench.astra"),
        "collaborate_presence_bench",
    );
}

#[test]
fn spotlight_presence_expires() {
    super::tasks::run_feature_spec(
        include_str!("collaborate_presence_feature.astra"),
        "collaborate_presence_feature",
    );
}

/// Generated clients read lists of optionals past a null: one person's
/// camera behind the view must not hide the plates after it.
#[test]
fn generated_lists_keep_items_after_null() {
    super::tasks::run_feature_spec(
        include_str!("host_lists_feature.astra"),
        "host_lists_feature",
    );
}

#[test]
fn chat_composer_sends_formats_and_completes_names() {
    use asterune_engine::shell::{self, ShellProbe};
    let Some(collab) = start_collaborate_server("composer") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-composer", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Bea",
        "studio-collaborate-composer-b",
    );
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&a) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 60, false).expect("mount Studio");
    let settle = |probe: &mut ShellProbe| {
        for _ in 0..10 {
            pump(&[&b]);
            probe.step(2);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let click = |probe: &mut ShellProbe, name: &str| {
        let [x, y, w, h] = probe
            .rect(name)
            .unwrap_or_else(|| panic!("{name} is drawn"));
        probe.mouse_down((x + w / 2.0, y + h / 2.0), 1);
        probe.mouse_up(2);
    };
    settle(&mut probe);
    assert!(probe.press("CollaborateChatButton", 4), "the chat button");
    settle(&mut probe);

    click(&mut probe, "TalkSayBox");
    assert_eq!(probe.focused_box().as_deref(), Some("TalkSayBox"));
    probe.type_text("hello", 2);
    probe.press_key("Enter", false, true, false, None, 2);
    probe.type_text("team", 2);
    assert_eq!(
        probe.content("TalkSayBox").as_deref(),
        Some("hello\nteam"),
        "Shift+Enter is a new line"
    );
    probe.press_key("Enter", false, false, false, None, 4);
    let deadline = Instant::now() + Duration::from_secs(10);
    let heard = loop {
        settle(&mut probe);
        let last = social(&b)["chat"]
            .as_array()
            .and_then(|chat| chat.last().cloned());
        if let Some(last) = last.filter(|last| last["text"] == "hello\nteam") {
            break last;
        }
        assert!(Instant::now() < deadline, "Bea never heard it");
    };
    assert_eq!(heard["name"], "Ana");
    assert_eq!(
        probe.content("TalkSayBox").as_deref(),
        Some(""),
        "Enter sent it and emptied the box"
    );

    assert!(
        !probe.holds("TalkSayBold"),
        "the formatting bar is folded away"
    );
    assert!(probe.press("TalkSayFormat", 2), "Aa opens it");
    click(&mut probe, "TalkSayBox");
    assert!(probe.press("TalkSayBold", 2));
    probe.type_text("big", 2);
    assert_eq!(
        probe.content("TalkSayBox").as_deref(),
        Some("**big**"),
        "Bold wraps what is typed"
    );

    probe.set_text("TalkSayBox", "", 2);
    click(&mut probe, "TalkSayBox");
    probe.type_text("ab", 2);
    probe.press_key("ArrowLeft", false, false, false, None, 2);
    click(&mut probe, "TalkSayStrike");
    probe.type_text("x", 2);
    assert_eq!(
        probe.content("TalkSayBox").as_deref(),
        Some("a~~x~~b"),
        "Strike lands at the caret"
    );

    probe.set_text("TalkSayBox", "", 2);
    click(&mut probe, "TalkSayBox");
    probe.type_text("hi ", 1);
    probe.press_key("Digit2", false, true, false, Some("@"), 1);
    probe.type_text("be", 4);
    let bea = social(&a)["members"]
        .as_array()
        .and_then(|members| {
            members
                .iter()
                .find(|member| member["name"] == "Bea")
                .cloned()
        })
        .expect("Bea is a member");
    assert!(
        probe.holds(&format!("TalkSayMention_{}", bea["account"])),
        "Bea is offered: {:?}",
        probe.names_with_prefix("TalkSayMention_")
    );
    probe.press_key("Enter", false, false, false, None, 4);
    assert_eq!(
        probe.content("TalkSayBox").as_deref(),
        Some("hi @Bea "),
        "Enter takes the name, and sends nothing"
    );

    let height = |probe: &ShellProbe, name: &str| probe.rect(name).expect("drawn")[3];
    let one_line = height(&probe, "TalkSayDraft");
    click(&mut probe, "TalkSayBox");
    for line in 0..3 {
        probe.type_text(&format!("line{line}"), 1);
        probe.press_key("Enter", false, true, false, None, 1);
    }
    settle(&mut probe);
    let three = height(&probe, "TalkSayDraft");
    assert!(
        three > one_line + 20.0,
        "three lines grow it: {one_line} -> {three}"
    );
    for line in 3..20 {
        probe.type_text(&format!("line{line}"), 1);
        probe.press_key("Enter", false, true, false, None, 1);
    }
    settle(&mut probe);
    let most = height(&probe, "TalkSayDraft");
    assert!(
        most <= 150.5 && most > three,
        "twenty lines stop at the limit: {most}"
    );
    let [_, draft_y, _, draft_h] = probe.rect("TalkSayDraft").unwrap();
    let [_, box_y, _, box_h] = probe.rect("TalkSayBox").unwrap();
    assert!(
        box_h > draft_h + 100.0,
        "the words are taller than what shows"
    );
    assert!(
        (box_y + box_h - (draft_y + draft_h)).abs() < 2.0,
        "the end is in view: box ends {} and the draft {}",
        box_y + box_h,
        draft_y + draft_h
    );

    probe.set_text("TalkSayBox", "", 2);
    command(&a, json!({ "command": "insertObject" }));
    settle(&mut probe);
    click(&mut probe, "TalkTab_comments");
    settle(&mut probe);
    assert!(probe.holds("ChatFlyout"), "a tab keeps the flyout");
    click(&mut probe, "TalkNewComment");
    settle(&mut probe);
    assert!(
        probe.holds("ChatFlyout"),
        "starting a comment keeps the flyout"
    );
    assert!(probe.press("CollaborateChatButton", 4));
    settle(&mut probe);
    assert!(!probe.holds("ChatFlyout"), "its button closes it");
}

#[test]
fn viewport_right_click_opens_person_and_collaborate_rows() {
    use asterune_engine::shell::{self, ShellProbe};
    let Some(collab) = start_collaborate_server("context") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-context", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Bea",
        "studio-collaborate-context-b",
    );
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&a) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 60, false).expect("mount Studio");
    let settle = |probe: &mut ShellProbe| {
        for _ in 0..10 {
            pump(&[&b]);
            probe.step(2);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    probe
        .viewport(
            "viewport.lookAt",
            json!({ "eye": [0.0, 5.0, 30.0], "focus": [0.0, 5.0, 0.0], "now": true }),
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let plate = loop {
        b.invoke(
            "collaboratePresence.present",
            &json!({
                "camera": { "eye": [0, 5, 18], "forward": [0, 0, 1], "up": [0, 1, 0], "fieldOfView": 70 },
                "away": false,
                "spotlight": false,
            }),
        )
        .unwrap();
        settle(&mut probe);
        if let Some(name) = probe
            .names_with_prefix("PeoplePlate_camera_")
            .into_iter()
            .next()
        {
            break name;
        }
        assert!(Instant::now() < deadline, "Bea's avatar never showed");
    };
    let [x, y, w, h] = probe.rect(&plate).unwrap();
    probe.right_click_scene(x + w / 2.0, y + h / 2.0, 4);
    settle(&mut probe);
    assert!(
        probe.holds("MenuEntry_person-go-to"),
        "Bea's menu on her avatar"
    );
    assert!(
        !probe.holds("MenuEntry_collaborate-comment"),
        "not the view's menu"
    );
    probe.key("Escape", false, false, 4);
    settle(&mut probe);

    command(&a, json!({ "command": "insertObject" }));
    let id = a.project.borrow().document().selection().next().unwrap();
    probe.right_click_scene(x + w / 2.0 + 300.0, y + h / 2.0 - 200.0, 4);
    settle(&mut probe);
    assert!(
        !probe.holds("MenuEntry_collaborate-comment"),
        "no Comment here over nothing"
    );
    assert!(
        probe.holds("MenuEntry_collaborate-people"),
        "the people here"
    );
    assert!(!probe.holds("MenuEntry_person-go-to"));
    assert!(probe.press("MenuEntry_collaborate-send", 4), "Send to chat");
    settle(&mut probe);
    assert!(probe.holds("ChatFlyout"), "the chat opens");
    let draft = probe.content("TalkSayBox").unwrap_or_default();
    let link = format!("instance:{}", json!(id));
    assert!(
        draft.contains(&link),
        "the selection ({link}) is in the box: {draft:?}"
    );
}

#[test]
fn ribbon_collaborate_tab_anchors_flyouts_and_toggles_panels() {
    use asterune_engine::shell::{self, ShellProbe};
    let Some(collab) = start_collaborate_server("ribbon") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-ribbon", "Castle");
    let a = StudioHost::new(project);
    share(&a, &collab);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&a) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 60, false).expect("mount Studio");
    let settle = |probe: &mut ShellProbe| {
        for _ in 0..10 {
            probe.step(2);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    settle(&mut probe);
    assert!(
        probe.press("Tab_Collaborate", 4),
        "the ribbon's Collaborate tab"
    );
    settle(&mut probe);
    let under = |probe: &ShellProbe, flyout: &str, button: &str| {
        let [bx, by, bw, bh] = probe
            .rect(button)
            .unwrap_or_else(|| panic!("{button} is drawn"));
        let [fx, fy, _, _] = probe
            .rect(flyout)
            .unwrap_or_else(|| panic!("{flyout} shows"));
        assert!(
            (fy - (by + bh)).abs() < 16.0 && fx <= bx + bw && fx + 40.0 >= bx,
            "{flyout} at {fx},{fy} is under {button} at {bx},{by} {bw}x{bh}"
        );
    };
    for (button, flyout) in [
        ("Ribbon_collaborate-people", "CollaborateFlyout"),
        ("Ribbon_collaborate-invite", "InviteFlyout"),
        ("Ribbon_collaborate-chat", "ChatFlyout"),
        ("Ribbon_collaborate-branch", "BranchFlyout"),
        ("Ribbon_collaborate-history", "HistoryFlyout"),
    ] {
        assert!(probe.press(button, 4), "{button}");
        settle(&mut probe);
        under(&probe, flyout, button);
        assert!(probe.press(button, 4));
        settle(&mut probe);
        assert!(!probe.holds(flyout), "{button} again closes {flyout}");
    }
    assert!(probe.press("Ribbon_collaborate-new-branch", 4));
    settle(&mut probe);
    under(&probe, "BranchFlyout", "Ribbon_collaborate-branch");
    probe.key("Escape", false, false, 4);
    settle(&mut probe);

    assert!(!probe.holds("CollaboratePanel_chat"));
    assert!(probe.press("Ribbon_collaborate-panel-chat", 4));
    settle(&mut probe);
    assert!(probe.holds("CollaboratePanel_chat"), "the Chat panel shows");
    assert!(probe.press("Ribbon_collaborate-panel-chat", 4));
    settle(&mut probe);
    assert!(!probe.holds("CollaboratePanel_chat"), "and hides again");
}

#[test]
fn chat_comments_and_cursor_chat_in_shell() {
    super::tasks::run_feature_spec(
        include_str!("collaborate_social_feature.astra"),
        "collaborate_social_feature",
    );
}

#[test]
fn timeline_versions_restore_and_blame_lines_in_shell() {
    super::tasks::run_feature_spec(
        include_str!("collaborate_history_feature.astra"),
        "collaborate_history_feature",
    );
}

#[test]
fn external_save_merges_with_remote_typing() {
    let Some(collab) = start_collaborate_server("outside") else {
        return;
    };
    let (a, b) = two_studios(&collab, "studio-collaborate-outside");
    make_script(&a, &b, "Rules", "local a = 1\nlocal b = 2\n");
    let root_a = a.project.borrow().root().to_path_buf();
    let file = until(&[&a, &b], "A's script file", || {
        walk(&root_a).into_iter().find(|path| {
            path.file_stem().is_some_and(|stem| stem == "Rules")
                && std::fs::read_to_string(path).is_ok_and(|text| text.contains("local b = 2"))
        })
    });
    until(&[&a, &b], "A saved", || {
        (!a.project.borrow().is_dirty()).then_some(())
    });

    let mut theirs = Editor::open(&b, "Rules");
    theirs.type_at(0, "-- hi\n");
    let outside = std::fs::read_to_string(&file)
        .unwrap()
        .replace("local b = 2\n", "local b = 2\nlocal c = 3\n");
    std::fs::write(&file, outside).unwrap();
    a.invoke("session.pull", &json!({}))
        .expect("the file is taken in");

    let merged = "-- hi\nlocal a = 1\nlocal b = 2\nlocal c = 3\n";
    until(&[&a, &b], "both changes on both", || {
        theirs.pull();
        (script_source(&a, "Rules").as_deref() == Some(merged)
            && script_source(&b, "Rules").as_deref() == Some(merged)
            && theirs.text == merged)
            .then_some(())
    });
}

fn ground_of(host: &StudioHost) -> asterune_game_core::instance::terrain::TerrainField {
    host.project
        .borrow()
        .document()
        .terrain()
        .map(|terrain| terrain.field.clone())
        .unwrap_or_default()
}

fn same_ground(a: &StudioHost, b: &StudioHost) -> bool {
    let ours = ground_of(a);
    !ours.is_empty() && ours.differing_tiles(&ground_of(b)).is_empty()
}

fn add_mound(host: &StudioHost, at: glam::Vec3) {
    use asterune_game_core::instance::terrain::TerrainMaterial;
    use asterune_game_core::instance::terrain::shapes::Shape;
    let shape = Shape::Ball {
        center: at,
        radius: 3.0,
    };
    host.project
        .borrow_mut()
        .document_mut()
        .terrain_edit("Fill", |field| {
            asterune_game_core::terrain::edit::fill(field, &shape, Some(TerrainMaterial::GRASS));
            Ok(())
        })
        .expect("the terrain is filled");
}

#[test]
fn terrain_sync_reaches_peers_and_late_clones() {
    let Some(collab) = start_collaborate_server("terrain") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-terrain", "Castle");
    let a = StudioHost::new(project);
    until(&[&a], "the scene to load", || {
        (!a.project.borrow().is_pending()).then_some(())
    });
    add_mound(&a, glam::Vec3::ZERO);
    let slug = share(&a, &collab);
    let clone = |tag: &str| {
        let parent = asterune_testkit::scratch(tag);
        a.invoke(
            "collaborate.clone",
            &json!({ "url": collab.url, "project": slug, "parent": parent }),
        )
        .unwrap();
        let root = until(&[&a], "the clone", || {
            state(&a)["cloned"]
                .as_str()
                .map(PathBuf::from)
                .filter(|root| root.starts_with(&parent))
        });
        let host = open(&root);
        until(&[&a, &host], "the clone to go live", || {
            (state(&host)["live"]["status"] == "live").then_some(())
        });
        host
    };
    let b = clone("studio-collaborate-terrain-b");
    assert!(same_ground(&a, &b));

    add_mound(&a, glam::Vec3::splat(40.0));
    assert!(!same_ground(&a, &b));
    until(&[&a, &b], "the sculpt to reach B", || {
        same_ground(&a, &b).then_some(())
    });

    let c = clone("studio-collaborate-terrain-c");
    until(&[&a, &c], "the clone's terrain", || {
        same_ground(&a, &c).then_some(())
    });
}

#[test]
fn project_files_sync_in_both_directions() {
    let Some(collab) = start_collaborate_server("files") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-files", "Castle");
    let root_a = project.root().to_path_buf();
    std::fs::create_dir_all(root_a.join("assets/Images")).unwrap();
    std::fs::write(
        root_a.join("assets/Images/logo.png"),
        [0x89, b'P', b'N', b'G', 1, 2, 3],
    )
    .unwrap();
    std::fs::write(root_a.join("NOTES.md"), "first\n").unwrap();
    let a = StudioHost::new(project);
    until(&[&a], "the scene to load", || {
        (!a.project.borrow().is_pending()).then_some(())
    });
    let slug = share(&a, &collab);
    let parent = asterune_testkit::scratch("studio-collaborate-files-b");
    a.invoke(
        "collaborate.clone",
        &json!({ "url": collab.url, "project": slug, "parent": parent }),
    )
    .unwrap();
    let root_b = until(&[&a], "the clone", || {
        state(&a)["cloned"].as_str().map(PathBuf::from)
    });
    assert_eq!(
        std::fs::read(root_b.join("assets/Images/logo.png")).unwrap(),
        [0x89, b'P', b'N', b'G', 1, 2, 3]
    );
    assert_eq!(
        std::fs::read_to_string(root_b.join("NOTES.md")).unwrap(),
        "first\n"
    );
    let b = open(&root_b);
    until(&[&a, &b], "B to go live", || {
        (state(&b)["live"]["status"] == "live").then_some(())
    });

    std::fs::write(root_a.join("NOTES.md"), "first\nsecond\n").unwrap();
    std::fs::write(root_b.join("assets/Images/new.png"), [7u8; 300]).unwrap();
    until(&[&a, &b], "both files to arrive", || {
        let notes = std::fs::read_to_string(root_b.join("NOTES.md")).ok()?;
        let picture = std::fs::read(root_a.join("assets/Images/new.png")).ok()?;
        (notes == "first\nsecond\n" && picture == [7u8; 300]).then_some(())
    });

    std::fs::remove_file(root_b.join("assets/Images/logo.png")).unwrap();
    until(&[&a, &b], "the removal to arrive", || {
        (!root_a.join("assets/Images/logo.png").exists()).then_some(())
    });
    let view = a
        .collaborate
        .borrow()
        .live
        .as_ref()
        .map(|live| crate::collaborate::files::shared_paths(live.view()));
    let view = view.unwrap();
    assert!(
        view.iter().all(|path| !path.starts_with("scenes/")),
        "{view:?}"
    );
    assert!(view.contains("NOTES.md"), "{view:?}");
}

fn read_json(path: &Path) -> serde_json::Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({}))
}

fn set_json_key(path: &Path, key: &str, value: i64) {
    let mut json = read_json(path);
    json[key] = json!(value);
    std::fs::write(path, serde_json::to_string_pretty(&json).unwrap()).unwrap();
}

#[test]
fn concurrent_settings_edits_merge() {
    let Some(collab) = start_collaborate_server("settings") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-settings", "Castle");
    let root_a = project.root().to_path_buf();
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let parent = asterune_testkit::scratch("studio-collaborate-settings-b");
    a.invoke(
        "collaborate.clone",
        &json!({ "url": collab.url, "project": slug, "parent": parent }),
    )
    .unwrap();
    let root_b = until(&[&a], "the clone", || {
        state(&a)["cloned"].as_str().map(PathBuf::from)
    });
    let b = open(&root_b);
    until(&[&a, &b], "B to go live", || {
        (state(&b)["live"]["status"] == "live").then_some(())
    });

    set_json_key(&root_a.join("settings.json"), "fromA", 1);
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(1500) {
        pump(&[&a]);
    }
    set_json_key(&root_b.join("settings.json"), "fromB", 2);
    std::thread::sleep(Duration::from_millis(300));
    until(&[&a, &b], "both keys in both folders", || {
        [&root_a, &root_b]
            .iter()
            .all(|root| {
                let settings = read_json(&root.join("settings.json"));
                settings["fromA"] == 1 && settings["fromB"] == 2
            })
            .then_some(())
    });
}

fn code_file(host: &StudioHost, root: &Path, relative: &str) -> u64 {
    host.invoke("code.state", &Value::Null).expect("code.state");
    host.code
        .borrow_mut()
        .files
        .as_mut()
        .expect("a Rust game")
        .locate(&root.join(relative))
        .expect("the code file")
}

#[test]
fn concurrent_rust_edits_merge() {
    let Some(collab) = start_collaborate_server("rust") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-rust", "Orbit");
    let root_a = project.root().to_path_buf();
    crate::home::projects::make_rust(&root_a).expect("make it a Rust game");
    let a = StudioHost::new(project);
    until(&[&a], "the scene to load", || {
        (!a.project.borrow().is_pending()).then_some(())
    });
    let slug = share(&a, &collab);
    let parent = asterune_testkit::scratch("studio-collaborate-rust-b");
    a.invoke(
        "collaborate.clone",
        &json!({ "url": collab.url, "project": slug, "parent": parent }),
    )
    .unwrap();
    let root_b = until(&[&a], "the clone", || {
        state(&a)["cloned"].as_str().map(PathBuf::from)
    });
    let file = "game/src/shared.rs";
    let start = std::fs::read_to_string(root_a.join(file)).unwrap();
    assert_eq!(
        std::fs::read_to_string(root_b.join(file)).unwrap(),
        start,
        "the clone has the code"
    );
    let b = open(&root_b);
    until(&[&a, &b], "B to go live", || {
        (state(&b)["live"]["status"] == "live").then_some(())
    });

    let mut mine = Editor::open_file(&a, code_file(&a, &root_a, file), start.clone());
    let mut theirs = Editor::open_file(&b, code_file(&b, &root_b, file), start.clone());
    mine.type_at(0, "// A\n");
    theirs.type_at(start.len(), "// B\n");
    let merged = format!("// A\n{start}// B\n");
    until(&[&a, &b], "both editors to merge", || {
        mine.pull();
        theirs.pull();
        (mine.text == merged && theirs.text == merged).then_some(())
    });
    until(&[&a, &b], "the files to be written", || {
        let on_a = std::fs::read_to_string(root_a.join(file)).ok()?;
        let on_b = std::fs::read_to_string(root_b.join(file)).ok()?;
        (on_a == merged && on_b == merged).then_some(())
    });
}

fn meshes(host: &StudioHost) -> Vec<(String, usize)> {
    let project = host.project.borrow();
    let arena = project.document().arena();
    let mut out: Vec<(String, usize)> = arena
        .iter()
        .filter_map(|node| {
            let geometry = arena.object(node.id)?.geometry.as_ref()?;
            let mesh = asterune_game_core::instance::geometry::sized_mesh(geometry)?;
            Some((node.name.clone(), mesh.positions.len()))
        })
        .collect();
    out.sort();
    out
}

#[test]
fn fracture_replication_includes_meshes() {
    use asterune_game_core::instance::object::Recipe;
    use asterune_game_core::reflection::Variant;
    let Some(collab) = start_collaborate_server("fracture") else {
        return;
    };
    let (a, b) = two_studios(&collab, "studio-collaborate-fracture");
    let pieces = {
        let mut project = a.project.borrow_mut();
        let document = project.document_mut();
        let id = document.insert_object(Recipe::Block, None).unwrap();
        document.rename(id, "Crate").unwrap();
        document
            .set_reflected_property(id, "Geometry.Size", Variant::Vector3([4.0, 2.0, 1.0]))
            .unwrap();
        document.add_components(&[id], "Destructible").unwrap();
        document
            .set_reflected_property(id, "Destructible.Pieces", Variant::Float(6.0))
            .unwrap();
        document.fracture(id, None).unwrap().len()
    };
    assert_eq!(pieces, 6);
    let expected = meshes(&a);
    assert!(expected.len() > pieces, "{expected:?}");
    until(&[&a, &b], "the pieces and their meshes on B", || {
        (meshes(&b) == expected).then_some(())
    });
}

#[test]
fn presence_replication_preserves_ids() {
    let Some(collab) = start_collaborate_server("presence") else {
        return;
    };
    let (a, b) = two_studios(&collab, "studio-collaborate-presence");
    make_script(&a, &b, "Rules", "local a = 1\nlocal b = 2\n");
    command(&a, json!({ "command": "insertObject" }));
    let part_a = a
        .project
        .borrow()
        .document()
        .selection()
        .next()
        .expect("the new Object is selected");
    let uid = a
        .project
        .borrow()
        .document()
        .arena()
        .unique_id(part_a)
        .unwrap();
    let part_b = until(&[&a, &b], "the Object on B", || {
        b.project.borrow().document().arena().find_by_unique_id(uid)
    });
    let rules = a
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| node.name == "Rules")
        .unwrap()
        .id;
    let rules_uid = a
        .project
        .borrow()
        .document()
        .arena()
        .unique_id(rules)
        .unwrap();
    let rules_b = b
        .project
        .borrow()
        .document()
        .arena()
        .find_by_unique_id(rules_uid)
        .unwrap();
    a.invoke(
        "collaboratePresence.present",
        &json!({
            "camera": { "eye": [0, 10, 20], "forward": [0, 0, -1], "up": [0, 1, 0], "fieldOfView": 70 },
            "pointer": { "point": [1, 2, 3], "normal": [0, 1, 0] },
            "tool": "move",
            "caret": { "script": rules, "anchor": 12, "head": 17 },
            "away": false,
            "spotlight": false,
        }),
    )
    .unwrap();
    let person = until(&[&a, &b], "A's presence on B", || {
        let people = b
            .invoke("collaboratePresence.people", &Value::Null)
            .unwrap();
        let person = people["people"][0].clone();
        (person["pointer"].is_object() && person["caret"].is_object()).then_some(person)
    });
    assert_eq!(person["name"], "Ana");
    assert_eq!(person["here"], true);
    assert_eq!(person["tool"], "move");
    assert_eq!(person["camera"]["position"], json!([0.0, 10.0, 20.0]));
    assert_eq!(person["pointer"]["point"], json!([1.0, 2.0, 3.0]));
    assert_eq!(person["selection"], json!([part_b]), "in B's ids");
    assert_eq!(person["caret"]["script"], json!(rules_b));
    assert_eq!(
        (
            person["caret"]["anchor"].as_u64(),
            person["caret"]["head"].as_u64()
        ),
        (Some(12), Some(17))
    );

    let mut theirs = Editor::open(&b, "Rules");
    theirs.type_at(0, "-- hi\n");
    until(&[&a, &b], "the caret to move with the text", || {
        let people = b
            .invoke("collaboratePresence.people", &Value::Null)
            .unwrap();
        (people["people"][0]["caret"]["anchor"].as_u64() == Some(18)).then_some(())
    });
    a.invoke(
        "collaboratePresence.present",
        &json!({ "away": true, "spotlight": false }),
    )
    .unwrap();
    until(&[&a, &b], "A away and hidden", || {
        let people = b
            .invoke("collaboratePresence.people", &Value::Null)
            .unwrap();
        let person = &people["people"][0];
        (person["away"] == true && person["pointer"].is_null() && person["camera"].is_null())
            .then_some(())
    });
}

fn named_any(host: &StudioHost, name: &str) -> InstanceId {
    let project = host.project.borrow();
    let arena = project.document().arena();
    arena
        .iter()
        .find(|node| node.name == name)
        .map(|node| node.id)
        .expect("named")
}

fn social(host: &StudioHost) -> Value {
    host.invoke("collaborateSocial.state", &json!({}))
        .expect("collaborateSocial.state")
}

#[test]
fn chat_comments_and_reactions_reach_collaborate() {
    let Some(collab) = start_collaborate_server("social") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-social", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Bea",
        "studio-collaborate-social-b",
    );
    let me_b = social(&b)["me"].as_u64().unwrap();

    a.invoke(
        "collaborateSocial.say",
        &json!({ "text": "hi @bea, see change:12." }),
    )
    .unwrap();
    let said = until(&[&a, &b], "the message on B", || {
        social(&b)["chat"].as_array()?.last().cloned()
    });
    assert_eq!(said["text"], "hi @bea, see change:12.");
    assert_eq!(said["mentionsMe"], true);
    assert_eq!(said["mine"], false);
    assert_eq!(
        said["links"],
        json!([{ "subject": "change:12", "label": "Change 12" }])
    );
    assert_eq!(social(&b)["unread"], 1);
    let item = until(&[&a, &b], "the mention in B's inbox", || {
        social(&b)["inbox"].as_array()?.first().cloned()
    });
    assert_eq!(item["kind"], "mention");
    assert_eq!(item["subject"], format!("chat:{}", said["id"]));
    b.invoke("collaborateSocial.read", &json!({})).unwrap();
    assert_eq!(social(&b)["unread"], 0);
    assert_eq!(social(&a)["unread"], 0, "one's own message is not unread");

    b.invoke(
        "collaborateSocial.say",
        &json!({ "text": "**on it**", "replyTo": said["id"] }),
    )
    .unwrap();
    let answer = until(&[&a, &b], "the answer on A", || {
        let last = social(&a)["chat"].as_array()?.last().cloned()?;
        (last["replyTo"] == said["id"]).then_some(last)
    });
    assert_eq!(answer["text"], "**on it**");
    assert!(
        a.invoke(
            "collaborateSocial.chat",
            &json!({ "id": answer["id"], "action": "edit", "text": "mine now" })
        )
        .is_ok()
    );
    a.invoke(
        "collaborateSocial.chat",
        &json!({ "id": said["id"], "action": "edit", "text": "hi @bea, see change:13." }),
    )
    .unwrap();
    a.invoke(
        "collaborateSocial.chat",
        &json!({ "id": answer["id"], "action": "react", "emoji": "1f44d" }),
    )
    .unwrap();
    let edited = until(&[&a, &b], "the edit and reaction on B", || {
        let chat = social(&b)["chat"].as_array()?.clone();
        let first = chat.iter().find(|m| m["id"] == said["id"])?.clone();
        let second = chat.iter().find(|m| m["id"] == answer["id"])?.clone();
        (first["edited"] == true && second["reactions"].as_array()?.len() == 1)
            .then_some((first, second))
    });
    assert_eq!(edited.0["text"], "hi @bea, see change:13.");
    assert_eq!(
        edited.0["links"],
        json!([{ "subject": "change:13", "label": "Change 13" }])
    );
    assert_eq!(
        edited.1["text"], "**on it**",
        "only its author edits a message"
    );
    assert_eq!(
        edited.1["reactions"][0],
        json!({ "emoji": "1f44d", "count": 1, "mine": false })
    );
    assert_eq!(edited.0["canDelete"], false, "Bea is not an admin");
    a.invoke(
        "collaborateSocial.chat",
        &json!({ "id": said["id"], "action": "delete" }),
    )
    .unwrap();
    let gone = until(&[&a, &b], "the delete on B", || {
        let chat = social(&b)["chat"].as_array()?.clone();
        let first = chat.iter().find(|m| m["id"] == said["id"])?.clone();
        (first["deleted"] == true).then_some(first)
    });
    assert_eq!(
        (gone["text"].clone(), gone["links"].clone()),
        (json!(""), json!([]))
    );

    command(&a, json!({ "command": "insertObject" }));
    let crate_a = a.project.borrow().document().selection().next().unwrap();
    command(
        &a,
        json!({ "command": "rename", "id": crate_a, "name": "Crate" }),
    );
    let crate_b = until(&[&a, &b], "the Crate on B", || named(&b, "Crate"));
    a.invoke(
        "collaborateSocial.comment",
        &json!({ "action": "start", "text": "too big", "pin": { "kind": "instance", "instance": crate_a } }),
    )
    .unwrap();
    let thread = until(&[&a, &b], "the thread on B", || {
        social(&b)["threads"].as_array()?.first().cloned()
    });
    assert_eq!(thread["pin"]["instance"], crate_b);
    a.invoke(
        "collaborateSocial.say",
        &json!({ "text": format!("look at instance:{crate_a}") }),
    )
    .unwrap();
    let linked = until(&[&a, &b], "the link on B", || {
        let last = social(&b)["chat"].as_array()?.last().cloned()?;
        last["text"].as_str()?.starts_with("look").then_some(last)
    });
    assert_eq!(linked["text"], format!("look at instance:{crate_b}"));
    assert_eq!(
        linked["links"],
        json!([{ "subject": format!("instance:{crate_b}"), "label": "Crate" }])
    );
    assert_eq!(thread["pin"]["label"], "Crate");
    assert_eq!(thread["pin"]["here"], true);
    assert_eq!(thread["comments"][0]["text"], "too big");

    b.invoke(
        "collaborateSocial.comment",
        &json!({ "action": "reply", "thread": thread["id"], "text": "agreed" }),
    )
    .unwrap();
    until(&[&a, &b], "the reply on A", || {
        let threads = social(&a)["threads"].clone();
        (threads[0]["comments"].as_array()?.len() == 2).then_some(())
    });
    let reply = until(&[&a, &b], "the reply in A's inbox", || {
        social(&a)["inbox"]
            .as_array()?
            .iter()
            .find(|item| item["kind"] == "reply")
            .cloned()
    });
    assert_eq!(reply["subject"], format!("comment:{}", thread["id"]));

    command(
        &a,
        json!({ "command": "rename", "id": crate_a, "name": "Barrel" }),
    );
    until(&[&a, &b], "the new name on B's pin", || {
        (social(&b)["threads"][0]["pin"]["label"] == "Barrel").then_some(())
    });
    assert_eq!(social(&b)["threads"][0]["pin"]["instance"], crate_b);

    command(&a, json!({ "command": "delete" }));
    until(&[&a, &b], "the thread orphaned on B", || {
        (social(&b)["threads"][0]["orphaned"] == true).then_some(())
    });
    assert_eq!(social(&b)["threads"][0]["pin"]["here"], false);
    command(&a, json!({ "command": "undo" }));
    until(&[&a, &b], "the thread restored on B", || {
        let thread = social(&b)["threads"][0].clone();
        (thread["orphaned"] == false && thread["pin"]["here"] == true).then_some(())
    });
    let back = named(&b, "Barrel").expect("the Barrel is back on B");
    assert_eq!(
        social(&b)["threads"][0]["pin"]["instance"],
        back,
        "pinned to it again"
    );

    make_script(&a, &b, "Rules", "local a = 1\nlocal b = 2\nlocal c = 3\n");
    let rules = a
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| node.name == "Rules")
        .unwrap()
        .id;
    a.invoke(
        "collaborateSocial.comment",
        &json!({ "action": "start", "text": "why b?", "pin": { "kind": "script", "instance": rules, "from": 12, "to": 23 } }),
    )
    .unwrap();
    let script_pin = until(&[&a, &b], "the script thread on B", || {
        social(&b)["threads"]
            .as_array()?
            .iter()
            .find(|thread| thread["pin"]["kind"] == "script")
            .map(|thread| thread["pin"].clone())
    });
    assert_eq!(script_pin["line"], 2);
    assert_eq!(script_pin["label"], "Rules:2");
    assert_eq!(
        (script_pin["from"].as_u64(), script_pin["to"].as_u64()),
        (Some(12), Some(23))
    );

    set_source(
        &b,
        "Rules",
        "-- rules\nlocal a = 1\nlocal b = 2\nlocal c = 3\n",
    );
    until(&[&a, &b], "the pin moved on A", || {
        let threads = social(&a)["threads"].clone();
        let pin = threads
            .as_array()?
            .iter()
            .find(|thread| thread["pin"]["kind"] == "script")?["pin"]
            .clone();
        (pin["line"] == 3 && pin["from"] == 21).then_some(())
    });

    let rules_b = named_any(&b, "Rules");
    command(
        &b,
        json!({ "command": "rename", "id": rules_b, "name": "Laws" }),
    );
    until(&[&a, &b], "the renamed script's pin on A", || {
        let threads = social(&a)["threads"].clone();
        let pin = threads
            .as_array()?
            .iter()
            .find(|thread| thread["pin"]["kind"] == "script")?["pin"]
            .clone();
        (pin["label"] == "Laws:3").then_some(())
    });

    let root_a = a.project.borrow().root().to_path_buf();
    let root_b = b.project.borrow().root().to_path_buf();
    std::fs::create_dir_all(root_a.join("assets/Images")).unwrap();
    std::fs::write(root_a.join("assets/Images/logo.png"), [9u8; 64]).unwrap();
    until(&[&a, &b], "the picture on B", || {
        root_b.join("assets/Images/logo.png").exists().then_some(())
    });
    b.invoke(
        "collaborateSocial.comment",
        &json!({ "action": "start", "text": "too dark", "pin": { "kind": "asset", "path": "assets/Images/logo.png" } }),
    )
    .unwrap();
    let asset_pin = |host: &StudioHost| -> Option<Value> {
        let threads = social(host)["threads"].clone();
        threads
            .as_array()?
            .iter()
            .find(|thread| thread["pin"]["kind"] == "asset")
            .cloned()
    };
    until(&[&a, &b], "the asset thread on A", || asset_pin(&a));
    std::fs::rename(
        root_a.join("assets/Images/logo.png"),
        root_a.join("assets/Images/brand.png"),
    )
    .unwrap();
    until(&[&a, &b], "the pin moved with the file", || {
        let thread = asset_pin(&b)?;
        (thread["pin"]["path"] == "assets/Images/brand.png" && thread["orphaned"] == false)
            .then_some(())
    });
    std::fs::remove_file(root_a.join("assets/Images/brand.png")).unwrap();
    until(&[&a, &b], "the asset thread orphaned", || {
        (asset_pin(&b)?["orphaned"] == true).then_some(())
    });

    a.invoke(
        "collaborateSocial.react",
        &json!({ "emoji": "🎉", "at": [1, 2, 3] }),
    )
    .unwrap();
    let burst = until(&[&a, &b], "the reaction on B", || {
        social(&b)["reactions"].as_array()?.first().cloned()
    });
    assert_eq!(burst["emoji"], "🎉");
    assert_eq!(burst["at"], json!([1.0, 2.0, 3.0]));
    assert_ne!(burst["participant"], me_b);
}

fn history(host: &StudioHost) -> Value {
    host.invoke("collaborateHistory.state", &json!({}))
        .expect("collaborateHistory.state")
}

#[test]
fn timeline_blame_versions_and_restore() {
    let Some(collab) = start_collaborate_server("history") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-history", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Bea",
        "studio-collaborate-history-b",
    );
    let (ana, bea) = (
        social(&a)["me"].as_u64().unwrap(),
        social(&b)["me"].as_u64().unwrap(),
    );
    assert_ne!(ana, bea);

    command(&a, json!({ "command": "insertObject" }));
    let crate_a = a.project.borrow().document().selection().next().unwrap();
    command(
        &a,
        json!({ "command": "rename", "id": crate_a, "name": "Crate" }),
    );
    make_script(&a, &b, "Rules", "local a = 1\n");
    let crate_b = until(&[&a, &b], "the Crate on B", || named(&b, "Crate"));
    a.invoke(
        "collaborateHistory.saveVersion",
        &json!({ "name": "Before Bea" }),
    )
    .unwrap();
    a.invoke("collaborateHistory.ask", &json!({})).unwrap();
    let version = until(&[&a, &b], "the version", || {
        let versions = history(&a)["versions"].clone();
        versions.as_array()?.first().cloned()
    });
    assert_eq!(version["name"], "Before Bea");
    let seq = version["seq"].as_u64().unwrap();

    command(
        &b,
        json!({ "command": "rename", "id": crate_b, "name": "Barrel" }),
    );
    command(&b, json!({ "command": "insertObject" }));
    let tree_b = b.project.borrow().document().selection().next().unwrap();
    command(
        &b,
        json!({ "command": "rename", "id": tree_b, "name": "Tree" }),
    );
    set_source(&b, "Rules", "local a = 1\nlocal b = 2\n");
    until(&[&a, &b], "Bea's edits on A", || {
        (named(&a, "Barrel").is_some() && named(&a, "Tree").is_some()).then_some(())
    });

    a.invoke("collaborateHistory.ask", &json!({})).unwrap();
    let rows = until(&[&a, &b], "the timeline", || {
        let rows = history(&a)["rows"].as_array()?.clone();
        (rows.len() >= 2).then_some(rows)
    });
    assert_eq!(rows[0]["account"], bea, "Bea's edits are newest");
    assert_eq!(rows[0]["name"], "Bea");
    assert!(
        rows.iter().any(|row| row["account"] == ana),
        "Ana's are there too"
    );
    assert!(
        rows[0]["instances"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| *id == json!(crate_a)),
        "Bea's burst touched the Crate, in A's ids: {rows:#?}"
    );

    a.invoke("collaborateHistory.filter", &json!({ "account": ana }))
        .unwrap();
    let rows = until(&[&a, &b], "Ana's timeline", || {
        let rows = history(&a)["rows"].as_array()?.clone();
        (!rows.is_empty()).then_some(rows)
    });
    assert!(rows.iter().all(|row| row["account"] == ana), "{rows:#?}");

    assert!(
        a.invoke("collaborateHistory.blame", &json!({ "id": crate_a }))
            .unwrap()
            .is_null(),
        "asked for"
    );
    let fields = until(&[&a, &b], "the blame", || {
        let fields = a
            .invoke("collaborateHistory.blame", &json!({ "id": crate_a }))
            .unwrap();
        (!fields.is_null()).then_some(fields)
    });
    let name = fields
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["field"] == "name")
        .expect("its name");
    assert_eq!(name["account"], bea);

    let rules_a = named_any(&a, "Rules");
    let lines = a
        .invoke("collaborateHistory.lines", &json!({ "id": rules_a }))
        .unwrap();
    assert_eq!(lines[0]["account"], ana, "{lines:#?}");
    assert_eq!(lines[1]["account"], bea, "{lines:#?}");
    assert_eq!(lines[1]["name"], "Bea");

    let view = until(&[&a, &b], "the version's tree", || {
        let view = b
            .invoke("collaborateHistory.version", &json!({ "seq": seq }))
            .unwrap();
        (view["state"] == "ready").then_some(view)
    });
    let tree = view["tree"].as_array().unwrap();
    let crate_row = tree
        .iter()
        .find(|row| row["name"] == "Crate")
        .expect("the Crate as it was");
    assert_eq!(crate_row["change"], "changed");
    assert_eq!(crate_row["instance"], crate_b);
    let tree_row = tree
        .iter()
        .find(|row| row["name"] == "Tree")
        .expect("the Tree, made since");
    assert_eq!(tree_row["change"], "added");

    let restored = b
        .invoke(
            "collaborateHistory.restore",
            &json!({ "seq": seq, "records": [crate_row["record"]], "label": "Restored the Crate" }),
        )
        .unwrap();
    assert_eq!(restored["objects"], 1);
    until(&[&a, &b], "the Crate's name back on A", || {
        named(&a, "Crate")
    });
    assert!(named(&a, "Tree").is_some(), "the rest stays");
    assert_eq!(
        script_source(&a, "Rules").as_deref(),
        Some("local a = 1\nlocal b = 2\n")
    );

    b.invoke(
        "collaborateHistory.restore",
        &json!({ "seq": seq, "label": "Restored “Before Bea”" }),
    )
    .unwrap();
    until(&[&a, &b], "the whole version on A", || {
        (named(&a, "Tree").is_none()
            && script_source(&a, "Rules").as_deref() == Some("local a = 1\n"))
        .then_some(())
    });
    command(&b, json!({ "command": "undo" }));
    until(&[&a, &b], "the restore undone on A", || {
        (named(&a, "Tree").is_some()
            && script_source(&a, "Rules").as_deref() == Some("local a = 1\nlocal b = 2\n"))
        .then_some(())
    });
}

#[test]
fn scene_addition_and_removal_replicate() {
    let Some(collab) = start_collaborate_server("new-scene") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-new-scene", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Bea",
        "studio-collaborate-new-scene-b",
    );
    let main = a.project.borrow().scene_key().unwrap().to_owned();
    let cellar = a
        .invoke("project.addScene", &json!({ "name": "Cellar" }))
        .unwrap()["key"]
        .as_str()
        .unwrap()
        .to_owned();
    command(&a, json!({ "command": "insertObject" }));
    let rope = a.project.borrow().document().selection().next().unwrap();
    command(
        &a,
        json!({ "command": "rename", "id": rope, "name": "Rope" }),
    );
    pump(&[&a, &b]);
    assert!(
        named(&a, "Rope").is_some(),
        "the new scene kept its contents"
    );
    a.invoke("project.save", &json!({}))
        .expect("the new scene saves");

    let root_b = b.project.borrow().root().to_path_buf();
    until(&[&a, &b], "the Cellar on B", || {
        asterune_game_core::layout::scene_keys(&root_b)
            .ok()?
            .contains(&cellar)
            .then_some(())
    });
    b.invoke("project.openScene", &json!({ "key": cellar }))
        .unwrap();
    until(&[&a, &b], "the Rope on B", || named(&b, "Rope"));

    b.invoke("project.openScene", &json!({ "key": main }))
        .unwrap();
    until(&[&a, &b], "B back in the main scene", || {
        (b.project.borrow().scene_key() == Some(main.as_str())).then_some(())
    });
    a.invoke("project.openScene", &json!({ "key": main }))
        .unwrap();
    until(&[&a, &b], "A back in the main scene", || {
        (a.project.borrow().scene_key() == Some(main.as_str())).then_some(())
    });
    std::fs::remove_dir_all(
        root_b
            .join(asterune_game_core::layout::SCENES_DIRECTORY)
            .join(&cellar),
    )
    .unwrap();
    let _ = std::fs::remove_file(asterune_game_core::layout::scene_root_file(
        &root_b, &cellar,
    ));
    let root_a = a.project.borrow().root().to_path_buf();
    until(&[&a, &b], "the Cellar gone from A", || {
        (!asterune_game_core::layout::scene_keys(&root_a)
            .ok()?
            .contains(&cellar))
        .then_some(())
    });
    a.invoke("project.save", &json!({})).expect("A saves");
    assert!(
        !asterune_game_core::layout::scene_keys(&root_a)
            .unwrap()
            .contains(&cellar),
        "a save does not write it back"
    );
}

#[test]
fn history_preview_follows_into_another_scene() {
    let Some(collab) = start_collaborate_server("preview-scenes") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-preview-scenes", "Castle");
    let a = StudioHost::new(project);
    share(&a, &collab);
    let made = |name: &str| {
        command(&a, json!({ "command": "insertObject" }));
        let id = a.project.borrow().document().selection().next().unwrap();
        command(&a, json!({ "command": "rename", "id": id, "name": name }));
        id
    };
    let settled = |what: &str| {
        until(&[&a], what, || {
            (state(&a)["live"]["waiting"] == 0).then_some(())?;
            let collaborate = a.collaborate.borrow();
            Some(collaborate.live.as_ref()?.confirmed().1)
        })
    };
    let main = a.project.borrow().scene_key().unwrap().to_owned();
    made("Crate");
    let cellar = a
        .invoke("project.addScene", &json!({ "name": "Cellar" }))
        .unwrap()["key"]
        .as_str()
        .unwrap()
        .to_owned();
    until(&[&a], "the Cellar open", || {
        (a.project.borrow().scene_key() == Some(cellar.as_str())).then_some(())
    });
    let rope = made("Rope");
    let then = settled("Rope on the server");

    command(
        &a,
        json!({ "command": "rename", "id": rope, "name": "Cord" }),
    );
    a.invoke("project.openScene", &json!({ "key": main }))
        .unwrap();
    until(&[&a], "back in the main scene", || {
        (a.project.borrow().scene_key() == Some(main.as_str())).then_some(())
    });
    let crate_id = until(&[&a], "the main scene loaded", || named(&a, "Crate"));
    command(
        &a,
        json!({ "command": "rename", "id": crate_id, "name": "Barrel" }),
    );
    settled("everything on the server");

    a.invoke("project.save", &json!({})).unwrap();
    assert!(!a.project.borrow().document().is_dirty());
    until(&[&a], "the preview", || {
        let shown = a
            .invoke("collaborateHistory.preview", &json!({ "seq": then }))
            .unwrap();
        (shown["state"] == "ready").then_some(())
    });
    assert!(
        named(&a, "Crate").is_some() && named(&a, "Barrel").is_none(),
        "the main scene as it was"
    );
    assert!(
        !a.project.borrow().document().is_dirty(),
        "a preview is not an unsaved change"
    );
    a.invoke("project.openScene", &json!({ "key": cellar }))
        .unwrap();
    until(&[&a], "the Cellar as it was", || {
        (a.project.borrow().scene_key() == Some(cellar.as_str()) && named(&a, "Rope").is_some())
            .then_some(())
    });
    assert!(named(&a, "Cord").is_none());
    assert_eq!(history(&a)["previewing"], then, "still previewing");
    a.invoke("collaborateHistory.preview", &json!({ "seq": null }))
        .unwrap();
    assert!(named(&a, "Cord").is_some(), "closed: now again");
}

#[test]
fn history_undo_groups_burst_and_preview_is_read_only() {
    let Some(collab) = start_collaborate_server("revert") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-revert", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Bea",
        "studio-collaborate-revert-b",
    );
    let bea = social(&b)["me"].as_u64().unwrap();
    for name in ["Crate", "Lamp"] {
        command(&a, json!({ "command": "insertObject" }));
        let id = a.project.borrow().document().selection().next().unwrap();
        command(&a, json!({ "command": "rename", "id": id, "name": name }));
    }
    let crate_b = until(&[&a, &b], "the Crate on B", || named(&b, "Crate"));
    let lamp_b = until(&[&a, &b], "the Lamp on B", || named(&b, "Lamp"));

    command(
        &b,
        json!({ "command": "rename", "id": crate_b, "name": "Barrel" }),
    );
    command(
        &b,
        json!({ "command": "rename", "id": lamp_b, "name": "Torch" }),
    );
    let torch_a = until(&[&a, &b], "Bea's names on A", || {
        named(&a, "Barrel")?;
        named(&a, "Torch")
    });
    command(
        &a,
        json!({ "command": "rename", "id": torch_a, "name": "Light" }),
    );
    until(&[&a, &b], "the Light on B", || named(&b, "Light"));

    a.invoke("collaborateHistory.ask", &json!({})).unwrap();
    let burst = until(&[&a, &b], "Bea's burst", || {
        let rows = history(&a)["rows"].as_array()?.clone();
        rows.into_iter().find(|row| row["account"] == bea)
    });
    let (first, last) = (
        burst["firstSeq"].as_u64().unwrap(),
        burst["lastSeq"].as_u64().unwrap(),
    );

    let shown = until(&[&a, &b], "the preview", || {
        let shown = a
            .invoke("collaborateHistory.preview", &json!({ "seq": first - 1 }))
            .unwrap();
        (shown["state"] == "ready").then_some(shown)
    });
    assert_eq!(shown["seq"], first - 1);
    assert_eq!(history(&a)["previewing"], first - 1);
    let crate_a = named(&a, "Crate").expect("the past's name shows");
    assert!(named(&a, "Light").is_none() && named(&a, "Lamp").is_some());
    assert!(
        a.invoke(
            "document.command",
            &json!({ "command": { "command": "rename", "id": crate_a, "name": "Box" } })
        )
        .is_err(),
        "a preview is read-only"
    );
    a.invoke("collaborateHistory.preview", &json!({ "seq": null }))
        .unwrap();
    assert!(history(&a)["previewing"].is_null());
    assert!(named(&a, "Barrel").is_some() && named(&a, "Light").is_some());
    pump(&[&a, &b]);
    assert!(named(&b, "Barrel").is_some(), "the preview reached no one");

    let reverted = until(&[&a, &b], "the undo", || {
        let reverted = a
            .invoke(
                "collaborateHistory.revert",
                &json!({ "firstSeq": first, "lastSeq": last, "label": "Undid Bea's change" }),
            )
            .unwrap();
        (reverted["state"] == "done").then_some(reverted)
    });
    assert_eq!(reverted["objects"], 1, "{reverted:#?}");
    assert_eq!(
        reverted["kept"].as_array().map(Vec::len),
        Some(1),
        "{reverted:#?}"
    );
    until(&[&a, &b], "the Crate back on B", || named(&b, "Crate"));
    assert!(named(&b, "Light").is_some());
    command(&a, json!({ "command": "undo" }));
    until(&[&a, &b], "the undo taken back on B", || {
        named(&b, "Barrel")
    });
}

#[test]
fn branches_and_merge_review_in_shell() {
    super::tasks::run_feature_spec(
        include_str!("collaborate_branch_feature.astra"),
        "collaborate_branch_feature",
    );
}

fn agent_edit(host: &StudioHost, operations: Value) -> Result<Value, String> {
    let call = json!({ "label": "Agent edit", "operations": operations });
    let answer = host.answer_agent("edit_scene", &call, Some("claude-code"))?;
    if answer["isError"] == true {
        return Err(answer.to_string());
    }
    Ok(answer)
}

#[test]
fn agent_has_distinct_collaboration_identity() {
    let Some(collab) = start_collaborate_server("agents") else {
        return;
    };
    let prefs = asterune_testkit::scratch("studio-collaborate-agent-prefs").join("studio.json");
    crate::settings::pin_for_test(Some(prefs));
    test_support::collaborate_on();
    let project = test_support::scratch_project("studio-collaborate-agents", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Bea",
        "studio-collaborate-agents-b",
    );

    agent_edit(
        &a,
        json!([{ "op": "create", "class": "Object", "recipe": "Block", "name": "Barn" }]),
    )
    .expect("the agent's edit");
    let barn_b = until(&[&a, &b], "the Barn on B", || named(&b, "Barn"));
    let agent = until(&[&a, &b], "the agent on B", || {
        let people = b
            .invoke("collaboratePresence.people", &Value::Null)
            .unwrap();
        people["people"]
            .as_array()?
            .iter()
            .find(|person| {
                person["name"] == "Claude Code (with Ana)" && person["selection"].is_array()
            })
            .filter(|person| person["selection"] == json!([barn_b]))
            .cloned()
    });
    assert_eq!(agent["activity"], "edit_scene · Agent edit");
    assert_eq!(agent["here"], true);
    let barn_at = {
        let project = b.project.borrow();
        project
            .document()
            .arena()
            .object_bounds(barn_b)
            .expect("the Barn has a shape")
            .0
    };
    let pointer = &agent["pointer"]["point"];
    let at = |axis: usize| pointer[axis].as_f64().unwrap() as f32;
    assert!(
        (glam::Vec3::new(at(0), at(1), at(2)) - barn_at).length() < 0.01,
        "its pointer is on the Barn: {pointer} vs {barn_at}"
    );
    let camera = agent["camera"]["position"]
        .as_array()
        .expect("a camera framing it")
        .clone();
    let eye = glam::Vec3::new(
        camera[0].as_f64().unwrap() as f32,
        camera[1].as_f64().unwrap() as f32,
        camera[2].as_f64().unwrap() as f32,
    );
    assert!((eye - barn_at).length() > 7.9, "back from the Barn: {eye}");
    let live = state(&b)["live"]["people"].clone();
    assert!(
        live.as_array()
            .unwrap()
            .iter()
            .any(|person| person["name"] == "Claude Code (with Ana)" && person["agent"] == true),
        "listed with the people: {live}"
    );

    b.invoke("collaborateHistory.ask", &json!({})).unwrap();
    let row = until(&[&a, &b], "the agent's burst on B", || {
        let history = history(&b);
        history["rows"]
            .as_array()?
            .iter()
            .find(|row| row["agent"] == true)
            .cloned()
    });
    assert_eq!(row["name"], "Claude Code (with Ana)");
    assert_eq!(row["instances"], json!([barn_b]));
    let blame = until(&[&a, &b], "the Barn's blame", || {
        b.invoke("collaborateHistory.blame", &json!({ "id": barn_b }))
            .ok()
            .filter(|blame| blame.as_array().is_some_and(|fields| !fields.is_empty()))
    });
    assert!(
        blame
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["name"] == "Claude Code (with Ana)"),
        "every field the agent's: {blame}"
    );

    command(&a, json!({ "command": "insertObject" }));
    let mine = a.project.borrow().document().selection().next().unwrap();
    command(
        &a,
        json!({ "command": "rename", "id": mine, "name": "Fence" }),
    );
    let fence_b = until(&[&a, &b], "the Fence on B", || named(&b, "Fence"));
    b.invoke("collaborateHistory.ask", &json!({})).unwrap();
    let rows = until(&[&a, &b], "Ana's burst on B", || {
        let history = history(&b);
        let rows = history["rows"].as_array()?.clone();
        rows.iter()
            .any(|row| {
                row["instances"]
                    .as_array()
                    .is_some_and(|ids| ids.contains(&json!(fence_b)))
            })
            .then_some(rows)
    });
    let fence_row = rows
        .iter()
        .find(|row| {
            row["instances"]
                .as_array()
                .unwrap()
                .contains(&json!(fence_b))
        })
        .unwrap();
    assert_eq!(
        (fence_row["name"].as_str(), fence_row["agent"].as_bool()),
        (Some("Ana"), Some(false))
    );
    crate::settings::pin_for_test(None);
}

fn collaborate_test_state(host: &StudioHost) -> Value {
    host.invoke("collaborateTest.state", &json!({}))
        .expect("collaborateTest.state")
}

fn udp_echo() -> std::net::SocketAddr {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = socket.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 2048];
        while let Ok((size, from)) = socket.recv_from(&mut buffer) {
            let _ = socket.send_to(&buffer[..size], from);
        }
    });
    addr
}

fn echoed(hosts: &[&StudioHost], client: &std::net::UdpSocket, port: u64, message: &[u8]) {
    client.set_nonblocking(true).unwrap();
    let mut last = Instant::now() - Duration::from_secs(1);
    until(hosts, "the datagram echoed through the relay", || {
        if last.elapsed() > Duration::from_millis(100) {
            client.send_to(message, ("127.0.0.1", port as u16)).unwrap();
            last = Instant::now();
        }
        let mut buffer = [0u8; 2048];
        match client.recv_from(&mut buffer) {
            Ok((size, _)) if &buffer[..size] == message => Some(()),
            _ => None,
        }
    });
}

#[test]
fn shared_playtest_relays_restart_and_stop() {
    let Some(collab) = start_collaborate_server("collaborate-test") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-test", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Bea",
        "studio-collaborate-test-b",
    );

    let server = udp_echo();
    a.collaborate.borrow_mut().playtest_forced = Some((true, Some(server)));
    a.invoke("collaborateTest.host", &json!({})).unwrap();
    let offer = until(&[&a, &b], "the test offered to Bea", || {
        collaborate_test_state(&b)["offers"]
            .as_array()?
            .first()
            .cloned()
    });
    assert_eq!(
        (
            offer["host"].as_str(),
            offer["title"].as_str(),
            offer["mine"].as_bool()
        ),
        (Some("Ana"), Some("Castle"), Some(false))
    );
    let test = offer["test"].as_u64().unwrap();
    assert_eq!(collaborate_test_state(&a)["hosting"]["test"], json!(test));

    b.invoke("collaborateTest.join", &json!({ "test": test }))
        .unwrap();
    let port = until(&[&a, &b], "Bea's port", || {
        collaborate_test_state(&b)["playing"]["port"].as_u64()
    });
    b.collaborate.borrow_mut().playtest_forced = Some((true, None));
    let client = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    echoed(&[&a, &b], &client, port, b"jump");
    assert_eq!(
        collaborate_test_state(&a)["hosting"]["players"],
        json!(["Bea"])
    );
    assert_eq!(collaborate_test_state(&b)["playing"]["started"], true);

    a.invoke("collaborateTest.host", &json!({})).unwrap();
    let ended = until(&[&a, &b], "Bea told of the restart", || {
        collaborate_test_state(&b)["ended"]
            .as_array()?
            .first()
            .cloned()
    });
    assert_eq!(
        ended["reason"],
        "the host restarted the test with the latest edits"
    );
    b.collaborate.borrow_mut().playtest_forced = Some((false, None));
    let again = until(&[&a, &b], "Bea in the new test", || {
        let playing = collaborate_test_state(&b)["playing"].clone();
        playing["test"]
            .as_u64()
            .filter(|now| *now != test)
            .map(|now| (now, playing["port"].as_u64()))
    });
    assert_eq!(
        collaborate_test_state(&a)["hosting"]["test"],
        json!(again.0)
    );
    let port = until(&[&a, &b], "Bea let into the new test", || {
        collaborate_test_state(&b)["playing"]["port"].as_u64()
    });
    b.collaborate.borrow_mut().playtest_forced = Some((true, None));
    let client = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    echoed(&[&a, &b], &client, port, b"again");

    a.invoke("collaborateTest.end", &json!({})).unwrap();
    until(&[&a, &b], "the end on B", || {
        let state = collaborate_test_state(&b);
        let ended = state["ended"].as_array()?.clone();
        (state["playing"].is_null()
            && state["offers"]
                .as_array()
                .is_some_and(|offers| offers.is_empty())
            && ended.last()?["reason"] == "the host ended the test")
            .then_some(())
    });
    assert!(collaborate_test_state(&a)["hosting"].is_null());
}

#[test]
fn collaborate_test_hosts_toasts_and_joins_in_shell() {
    super::tasks::run_feature_spec(
        include_str!("collaborate_test_feature.astra"),
        "collaborate_test_feature",
    );
}

fn branches(host: &StudioHost) -> Value {
    host.invoke("collaborateBranch.state", &json!({}))
        .expect("collaborateBranch.state")
}

fn branch_row(host: &StudioHost, name: &str) -> Option<Value> {
    branches(host)["branches"]
        .as_array()?
        .iter()
        .find(|row| row["name"] == name)
        .cloned()
}

fn people_on(host: &StudioHost, name: &str) -> Vec<String> {
    branch_row(host, name)
        .and_then(|row| {
            row["people"].as_array().map(|people| {
                people
                    .iter()
                    .map(|person| person["name"].as_str().unwrap().to_owned())
                    .collect()
            })
        })
        .unwrap_or_default()
}

#[test]
fn branches_switch_review_and_merge() {
    let Some(collab) = test_support::start_collaborate_server("branches") else {
        return;
    };
    let project = test_support::scratch_project("studio-collaborate-branches", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Bea",
        "studio-collaborate-branches-b",
    );
    let root_b = b.project.borrow().root().to_path_buf();
    command(&a, json!({ "command": "insertObject" }));
    let crate_a = a.project.borrow().document().selection().next().unwrap();
    command(
        &a,
        json!({ "command": "rename", "id": crate_a, "name": "Crate" }),
    );
    until(&[&a, &b], "the Crate on B", || named(&b, "Crate"));

    assert!(
        b.invoke("collaborateBranch.make", &json!({ "name": "a b" }))
            .is_err()
    );
    b.invoke("collaborateBranch.make", &json!({ "name": "lighting" }))
        .unwrap();
    let made = until(&[&a, &b], "the branch", || {
        let row = branch_row(&a, "lighting")?;
        (row["parent"] == "main" && !row["here"].as_bool().unwrap()).then_some(row)
    });
    assert_eq!(made["canMerge"], true, "{made:#}");

    let switched = b
        .invoke("collaborateBranch.switch", &json!({ "name": "lighting" }))
        .unwrap();
    assert_eq!(PathBuf::from(switched["path"].as_str().unwrap()), root_b);
    drop(b);
    let b = open(&root_b);
    until(&[&a, &b], "B live on the branch", || {
        (state(&b)["live"]["status"] == "live" && branches(&b)["current"] == "lighting")
            .then_some(())
    });
    assert_eq!(branches(&b)["parent"], "main");
    assert!(
        named(&b, "Crate").is_some(),
        "the branch starts as main was"
    );
    until(&[&a, &b], "who is where", || {
        (people_on(&a, "lighting") == ["Bea"] && people_on(&a, "main") == ["Ana"]).then_some(())
    });

    let crate_b = named(&b, "Crate").unwrap();
    command(
        &b,
        json!({ "command": "rename", "id": crate_b, "name": "Barrel" }),
    );
    command(&b, json!({ "command": "insertObject" }));
    let lamp_b = b.project.borrow().document().selection().next().unwrap();
    command(
        &b,
        json!({ "command": "rename", "id": lamp_b, "name": "Lamp" }),
    );
    command(
        &a,
        json!({ "command": "rename", "id": crate_a, "name": "Box" }),
    );
    command(&a, json!({ "command": "insertObject" }));
    let tree = a.project.borrow().document().selection().next().unwrap();
    command(
        &a,
        json!({ "command": "rename", "id": tree, "name": "Tree" }),
    );
    until(&[&a, &b], "both settled", || {
        (state(&a)["live"]["waiting"] == 0 && state(&b)["live"]["waiting"] == 0).then_some(())
    });
    assert!(
        named(&a, "Barrel").is_none() && named(&a, "Lamp").is_none(),
        "the branch stays on the branch"
    );
    assert!(
        named(&b, "Tree").is_none() && named(&b, "Box").is_none(),
        "main stays on main"
    );

    a.invoke("collaborateBranch.review", &json!({ "name": "lighting" }))
        .unwrap();
    let review = until(&[&a, &b], "the review", || {
        let review = branches(&a)["review"].clone();
        (review["state"] == "ready").then_some(review)
    });
    let rows = review["changes"].as_array().unwrap();
    let lamp_row = rows
        .iter()
        .find(|row| row["kind"] == "created")
        .expect("the Lamp is listed");
    assert!(
        lamp_row["label"].as_str().unwrap().contains("Lamp"),
        "{review:#}"
    );
    assert_eq!(
        (lamp_row["clash"].clone(), lamp_row["tint"].clone()),
        (json!(false), json!("added"))
    );
    let rename = rows
        .iter()
        .find(|row| row["kind"] == "field" && row["detail"] == "Box → Barrel")
        .unwrap_or_else(|| panic!("the rename, against Ana's Box: {review:#}"));
    assert_eq!(
        (rename["clash"].clone(), rename["instance"].clone()),
        (json!(true), json!(crate_a))
    );
    assert_eq!(review["clashes"], 1);

    a.invoke(
        "collaborateBranch.toggle",
        &json!({ "key": rename["key"], "accepted": false }),
    )
    .unwrap();
    a.invoke("collaborateBranch.show", &json!({ "after": true }))
        .unwrap();
    assert!(
        named(&a, "Lamp").is_some() && named(&a, "Box").is_some() && named(&a, "Barrel").is_none()
    );
    let shown = branches(&a)["review"].clone();
    let lamp_shown = shown["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "created")
        .unwrap()
        .clone();
    assert!(
        lamp_shown["instance"].is_u64(),
        "a new object has an instance while the result shows: {shown:#}"
    );
    pump(&[&a, &b]);
    assert_eq!(
        state(&a)["live"]["waiting"],
        0,
        "the result shown is not sent"
    );
    a.invoke("collaborateBranch.show", &json!({ "after": false }))
        .unwrap();
    assert!(named(&a, "Lamp").is_none(), "before: main as it is");

    let merged = a.invoke("collaborateBranch.merge", &json!({})).unwrap();
    assert_eq!(merged["objects"], 1, "{merged:#}");
    assert!(
        named(&a, "Lamp").is_some() && named(&a, "Box").is_some() && named(&a, "Tree").is_some()
    );
    assert!(branches(&a)["review"].is_null());
    command(&a, json!({ "command": "undo" }));
    assert!(named(&a, "Lamp").is_none(), "the merge is one undo step");
    command(&a, json!({ "command": "redo" }));
    assert!(named(&a, "Lamp").is_some());

    let row = until(&[&a, &b], "the merge noted", || {
        let row = branch_row(&a, "lighting")?;
        (row["mergedSeq"].as_u64()? > 0).then_some(row)
    });
    assert_eq!(row["mergedSeq"], row["forkSeq"], "{row:#}");
    assert_eq!(row["changes"], 1, "{row:#}");
    a.invoke("collaborateBranch.review", &json!({ "name": "lighting" }))
        .unwrap();
    let again = until(&[&a, &b], "the second review", || {
        let review = branches(&a)["review"].clone();
        (review["state"] == "ready").then_some(review)
    });
    let kinds: Vec<&str> = again["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["field"], "{again:#}");
    a.invoke("collaborateBranch.close", &json!({})).unwrap();

    assert_eq!(row["canDelete"], false, "{row:#}");
    assert!(
        a.invoke("collaborateBranch.delete", &json!({ "name": "lighting" }))
            .is_err()
    );
    assert!(
        a.invoke("collaborateBranch.delete", &json!({ "name": "main" }))
            .is_err()
    );

    let back = b
        .invoke("collaborateBranch.mergeIntoParent", &json!({}))
        .unwrap();
    assert_eq!(PathBuf::from(back["path"].as_str().unwrap()), root_b);
    drop(b);
    let b = open(&root_b);
    let review = until(&[&a, &b], "the review on main", || {
        (branches(&b)["current"] == "main").then_some(())?;
        let review = branches(&b)["review"].clone();
        (review["branch"] == "lighting").then_some(review)
    });
    assert!(review["state"].is_string(), "{review:#}");
    b.invoke("collaborateBranch.close", &json!({})).unwrap();

    until(&[&a, &b], "the branch free", || {
        (branch_row(&a, "lighting")?["canDelete"] == true).then_some(())
    });
    a.invoke("collaborateBranch.delete", &json!({ "name": "lighting" }))
        .unwrap();
    until(&[&a, &b], "the branch gone for both", || {
        (branch_row(&a, "lighting").is_none() && branch_row(&b, "lighting").is_none()).then_some(())
    });
}

#[test]
#[ignore = "writes captures"]
fn collaborate_gallery() {
    use asterune_engine::shell::{self, ShellProbe};
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Collaborate gallery");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let Some(collab) = start_collaborate_server("gallery") else {
        return;
    };
    let _gpu = asterune_engine::GpuLease::acquire();
    let project = test_support::scratch_project("studio-collaborate-gallery", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Bea",
        "studio-collaborate-gallery-b",
    );
    let c = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Cy",
        "studio-collaborate-gallery-c",
    );
    let mount = |host: &Rc<StudioHost>| {
        let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(host) as _;
        shell::probe(&config(), bridge, (1600, 900), 60, true).expect("mount Studio")
    };
    let mut probe_a = mount(&a);
    let mut probe_b = mount(&b);
    let mut probe_c = mount(&c);
    if probe_a.rgba.is_none() {
        eprintln!("no GPU adapter; skipping");
        return;
    }
    let settle = |probes: &mut [&mut ShellProbe]| {
        for _ in 0..40 {
            pump(&[&a, &b, &c]);
            std::thread::sleep(Duration::from_millis(15));
            for probe in probes.iter_mut() {
                probe.step(2);
            }
        }
    };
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
    let insert = |host: &StudioHost,
                  name: &str,
                  recipe: &str,
                  at: [f64; 3],
                  size: [f64; 3],
                  color: [f32; 3]| {
        command(host, json!({ "command": "insertObject", "recipe": recipe }));
        let id = host.project.borrow().document().selection().next().unwrap();
        command(host, json!({ "command": "rename", "id": id, "name": name }));
        command(
            host,
            json!({ "command": "setProperty", "id": id, "name": "Size", "value": size }),
        );
        command(
            host,
            json!({ "command": "setProperty", "id": id, "name": "Position", "value": at }),
        );
        host.project
            .borrow_mut()
            .document_mut()
            .set_reflected_property(
                id,
                "Renderable.Color",
                asterune_game_core::reflection::Variant::Color(color),
            )
            .expect("the colour is set");
    };

    insert(
        &a,
        "Ground",
        "Block",
        [0.0, -0.5, 0.0],
        [40.0, 1.0, 40.0],
        [0.42, 0.5, 0.38],
    );
    insert(
        &a,
        "Keep",
        "Block",
        [0.0, 4.0, 0.0],
        [12.0, 8.0, 12.0],
        [0.78, 0.74, 0.66],
    );
    insert(
        &a,
        "Gate",
        "Wedge",
        [0.0, 2.0, 8.0],
        [4.0, 4.0, 4.0],
        [0.55, 0.35, 0.2],
    );
    insert(
        &b,
        "Tower",
        "Cylinder",
        [9.0, 7.0, 0.0],
        [4.0, 14.0, 4.0],
        [0.6, 0.62, 0.7],
    );
    until(&[&a, &b], "the Tower on A", || named(&a, "Tower"));
    until(&[&a, &b], "the Gate on B", || named(&b, "Gate"));
    until(&[&a, &b, &c], "the Tower on C", || named(&c, "Tower"));
    settle(&mut [&mut probe_a, &mut probe_b, &mut probe_c]);
    shot(&mut probe_a, "collaborate-01-ana-sees-bea.png");
    shot(&mut probe_b, "collaborate-02-bea.png");
    shot(&mut probe_c, "collaborate-05-cy.png");

    let keep = named(&a, "Keep").expect("the Keep");
    a.invoke(
        "collaborateSocial.say",
        &json!({ "text": "@bea the tower wants to be taller" }),
    )
    .unwrap();
    a.invoke(
        "collaborateSocial.comment",
        &json!({ "action": "start", "text": "Walls go here", "pin": { "kind": "instance", "instance": keep } }),
    )
    .unwrap();
    until(&[&a, &b], "the chat on B", || {
        social(&b)["chat"].as_array()?.last().cloned()
    });
    for (host, probe) in [(&a, &mut probe_a), (&b, &mut probe_b)] {
        let _ = host.mcp_call(
            "commands",
            &json!({ "action": "run", "id": "layout.reveal", "target": "CollaboratePeople" }),
        );
        probe.step(6);
    }
    settle(&mut [&mut probe_a, &mut probe_b, &mut probe_c]);
    shot(&mut probe_a, "collaborate-03-ana-people.png");
    shot(&mut probe_b, "collaborate-04-bea-people.png");
}

#[test]
#[ignore = "writes captures"]
fn collaborate_ui_tour() {
    use asterune_engine::shell::{self, ShellProbe};
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Collaborate tour");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let Some(collab) = test_support::start_collaborate_server("tour") else {
        return;
    };
    let _gpu = asterune_engine::GpuLease::acquire();
    let project = test_support::scratch_project("studio-collaborate-tour", "Castle");
    let a = StudioHost::new(project);
    let slug = share(&a, &collab);
    let b = invited(
        &collab,
        &a,
        &slug,
        "member",
        "Bea",
        "studio-collaborate-tour-b",
    );

    for name in ["Keep", "Gate", "Wall"] {
        command(&a, json!({ "command": "insertObject" }));
        let id = a.project.borrow().document().selection().next().unwrap();
        command(&a, json!({ "command": "rename", "id": id, "name": name }));
    }
    make_script(&a, &b, "Rules", "local lives = 3\n");
    let gate = until(&[&a, &b], "the Gate on B", || named(&b, "Gate"));
    command(
        &b,
        json!({ "command": "rename", "id": gate, "name": "Drawbridge" }),
    );
    until(&[&a, &b], "the Drawbridge on A", || named(&a, "Drawbridge"));
    a.invoke(
        "collaborateSocial.say",
        &json!({ "text": "Morning! ☀️ I'm on the keep, @bea can you take the walls? 🏰" }),
    )
    .unwrap();
    until(&[&a, &b], "Ana's morning on B", || {
        (social(&b)["chat"].as_array()?.len() == 1).then_some(())
    });
    b.invoke(
        "collaborateSocial.say",
        &json!({ "text": "On it 👍 Renamed the gate to Drawbridge." }),
    )
    .unwrap();
    until(&[&a, &b], "Bea's answer on A", || {
        (social(&a)["chat"].as_array()?.len() == 2).then_some(())
    });
    let rules = a
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| node.name == "Rules")
        .map(|node| node.id)
        .expect("Rules on A");
    let wall = named(&a, "Wall").unwrap();
    a.invoke(
        "collaborateSocial.say",
        &json!({ "text": format!("**Heads up:** `lives` starts at 3 in script:{rules}, and instance:{wall} needs a door.\n\n- taller keep\n- moat") }),
    )
    .unwrap();
    let asked = until(&[&a, &b], "Ana's list on B", || {
        let chat = social(&b)["chat"].as_array()?.clone();
        (chat.len() == 3).then(|| chat[2]["id"].clone())
    });
    b.invoke(
        "collaborateSocial.say",
        &json!({ "text": "Will do, door after lunch", "replyTo": asked }),
    )
    .unwrap();
    b.invoke("collaborateSocial.say", &json!({ "text": "🎉🚀" }))
        .unwrap();
    until(&[&a, &b], "the reply on A", || {
        (social(&a)["chat"].as_array()?.len() == 5).then_some(())
    });
    for (host, emoji) in [(&a, "👍"), (&b, "👍"), (&a, "🎉")] {
        host.invoke(
            "collaborateSocial.chat",
            &json!({ "id": asked, "action": "react", "emoji": emoji }),
        )
        .unwrap();
    }
    until(&[&a, &b], "the reactions on A", || {
        let chat = social(&a)["chat"].as_array()?.clone();
        let reactions = chat.iter().find(|said| said["id"] == asked)?["reactions"]
            .as_array()?
            .len();
        (reactions == 2).then_some(())
    });
    let keep = named(&a, "Keep").unwrap();
    a.invoke(
        "collaborateSocial.comment",
        &json!({ "action": "start", "text": "Should the keep be **taller** than the towers?", "pin": { "kind": "instance", "instance": keep } }),
    )
    .unwrap();
    let thread = until(&[&a, &b], "the thread on B", || {
        social(&b)["threads"].as_array()?.first().cloned()
    });
    b.invoke(
        "collaborateSocial.comment",
        &json!({ "action": "reply", "thread": thread["id"], "text": "Yes, two storeys more." }),
    )
    .unwrap();
    until(&[&a, &b], "the reply on A", || {
        let threads = social(&a)["threads"].clone();
        (threads[0]["comments"].as_array()?.len() == 2).then_some(())
    });

    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&a) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 60, true).expect("mount Studio");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping");
        return;
    }
    let settle = |probe: &mut ShellProbe| {
        for _ in 0..20 {
            pump(&[&b]);
            probe.step(2);
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    settle(&mut probe);
    probe.press("ToastClose", 4);
    let shot = |probe: &mut ShellProbe, name: &str, crop: &[&str]| {
        probe.capture();
        let rgba = probe.rgba.take().expect("a capture");
        let image = image::RgbaImage::from_raw(1600, 900, rgba).unwrap();
        image.save(dir.join(format!("{name}.png"))).unwrap();
        for part in crop {
            if let Some([x, y, w, h]) = probe.rect(part) {
                let crop =
                    image::imageops::crop_imm(&image, x as u32, y as u32, w as u32, h as u32)
                        .to_image();
                let crop = image::imageops::resize(
                    &crop,
                    crop.width() * 2,
                    crop.height() * 2,
                    image::imageops::FilterType::Triangle,
                );
                crop.save(dir.join(format!("{name}-{part}.png"))).unwrap();
            }
        }
        eprintln!("wrote {name}");
    };
    shot(&mut probe, "titlebar", &["TitleChips"]);
    for (button, name, surface) in [
        (
            "CollaboratePeopleButton",
            "flyout-collaborate",
            "CollaborateFlyout",
        ),
        ("CollaborateChatButton", "flyout-chat", "ChatFlyout"),
        ("CollaborateBranchButton", "flyout-branch", "BranchFlyout"),
    ] {
        if !probe.press(button, 4) {
            eprintln!("no {button}: {:?}", probe.names_with_prefix("Collaborate"));
        }
        settle(&mut probe);
        shot(&mut probe, name, &[surface]);
        if name == "flyout-chat" {
            let messages = probe.names_with_prefix("TalkMessage_");
            if let Some(message) = messages.iter().find(|name| {
                !name.contains("Row")
                    && !name.contains("Name")
                    && !name.contains("Time")
                    && !name.contains("Text")
                    && !name.contains("Actions")
            }) {
                let [x, y, w, _] = probe.rect(message).unwrap_or_default();
                probe.hover(message, (x + w - 40.0, y + 12.0), 4);
                settle(&mut probe);
                shot(&mut probe, "flyout-chat-hover", &[surface]);
                if probe.press("TalkReplyTo", 4) {
                    settle(&mut probe);
                    shot(&mut probe, "flyout-chat-reply", &[surface]);
                    probe.press("TalkSayStopReply", 4);
                }
                probe.unhover(message, 2);
            }
            if probe.press("TalkSayFormat", 4) {
                settle(&mut probe);
                shot(&mut probe, "flyout-chat-format", &[surface]);
                probe.press("TalkSayFormat", 4);
            }
            if probe.press("TalkSayEmoji", 4) {
                settle(&mut probe);
                shot(&mut probe, "flyout-chat-emoji", &["EmojiPopover"]);
                probe.key("Escape", false, false, 4);
                settle(&mut probe);
            }
        }
        if name == "flyout-chat" && probe.press("TalkTab_comments", 4) {
            settle(&mut probe);
            shot(&mut probe, "flyout-comments", &[surface]);
            probe.press("TalkTab_chat", 4);
        }
        probe.press(button, 4);
        settle(&mut probe);
    }
    assert!(probe.press("TabClose_Properties", 4));
    for (link, name, surface) in [
        (
            "FlyoutOpenPeople",
            "panel-people",
            "CollaboratePanel_people",
        ),
        ("FlyoutOpenHistory", "panel-history", "HistoryPanel"),
    ] {
        probe.press("CollaboratePeopleButton", 4);
        settle(&mut probe);
        if !probe.press(link, 4) {
            eprintln!("no {link}");
        }
        settle(&mut probe);
        shot(&mut probe, name, &[surface]);
    }
    let bursts = probe.names_with_prefix("TimelineBurst_");
    if let Some(burst) = bursts.last() {
        probe.press(burst, 4);
        for _ in 0..10 {
            settle(&mut probe);
            if probe.holds("HistoryPreviewRestore") {
                break;
            }
        }
        shot(&mut probe, "panel-history-preview", &["HistoryPanel"]);
        probe.press("HistoryPreviewClose", 4);
        settle(&mut probe);
    }
    probe.press("CollaborateChatButton", 4);
    settle(&mut probe);
    probe.press("TalkPopOut", 4);
    settle(&mut probe);
    shot(&mut probe, "panel-chat", &["CollaboratePanel_chat"]);
    if let Some([x, y, w, h]) = probe.rect("TalkSayBox") {
        probe.mouse_down((x + w / 2.0, y + h / 2.0), 1);
        probe.mouse_up(2);
        probe.type_text("Three lines:", 1);
        for line in ["the keep", "the moat"] {
            probe.press_key("Enter", false, true, false, None, 1);
            probe.type_text(line, 1);
        }
        settle(&mut probe);
        shot(&mut probe, "panel-chat-draft", &["CollaboratePanel_chat"]);
        probe.set_text("TalkSayBox", "", 2);
    }
    probe.press("CollaboratePeopleButton", 4);
    settle(&mut probe);
    probe.press("FlyoutSettings", 4);
    settle(&mut probe);
    shot(&mut probe, "settings-collaborate", &["CollaborateSettings"]);
    probe.key("Escape", false, false, 4);
    settle(&mut probe);
    a.invoke("collaborateBranch.make", &json!({ "name": "lighting" }))
        .unwrap();
    for _ in 0..20 {
        settle(&mut probe);
        if probe.holds("Ribbon_collaborate-branch") || probe.press("Tab_Collaborate", 4) {
            break;
        }
    }
    settle(&mut probe);
    shot(&mut probe, "ribbon-collaborate", &[]);
    if probe.press("Ribbon_collaborate-branch", 4) {
        for _ in 0..10 {
            settle(&mut probe);
            if probe.holds("Branch_lighting") {
                break;
            }
        }
        shot(&mut probe, "ribbon-branch-flyout", &["BranchFlyout"]);
        if probe.press("BranchMenu_lighting", 4) {
            settle(&mut probe);
            shot(&mut probe, "branch-menu", &[]);
            probe.key("Escape", false, false, 4);
        }
        probe.key("Escape", false, false, 4);
        settle(&mut probe);
    }
    probe.press("Tab_Home", 4);
    probe.press("CollaboratePeopleButton", 4);
    settle(&mut probe);
    probe.press("FlyoutOpenPeople", 4);
    settle(&mut probe);
    assert!(probe.press("CollaboratePersonMenu", 4), "a person's menu");
    settle(&mut probe);
    assert!(
        probe.press("MenuEntry_person-profile", 4),
        "Profile in the menu"
    );
    settle(&mut probe);
    probe.press("ToastClose", 4);
    assert!(
        probe.holds("ParticipantPage"),
        "Profile opens the Inspector on the person"
    );
    shot(&mut probe, "person-page", &["ParticipantPage"]);
    let bridge_b: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&b) as _;
    let mut probe_b =
        shell::probe(&config(), bridge_b, (1600, 900), 60, true).expect("mount Bea's Studio");
    let both = |probe: &mut ShellProbe, probe_b: &mut ShellProbe, at: (f32, f32), rounds: usize| {
        for round in 0..rounds {
            probe.mouse_move((at.0 + (round % 2) as f32, at.1), 2);
            probe_b.step(2);
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    probe
        .viewport(
            "viewport.lookAt",
            json!({ "eye": [9.0, 6.0, 9.0], "focus": [0.0, 0.5, 0.0], "now": true }),
        )
        .unwrap();
    probe.step(4);
    let keep_id = keep;
    probe_b
        .viewport(
            "viewport.lookAt",
            json!({ "eye": [-4.0, 7.0, 20.0], "focus": [2.0, 1.0, 0.0], "now": true }),
        )
        .unwrap();
    probe_b.step(4);
    let mut at = (790.0, 470.0);
    'scan: for y in (170..650).step_by(6) {
        for x in (240..1280).step_by(6) {
            if probe.pick(x as f32, y as f32) == Some(keep_id) {
                at = (x as f32 + 6.0, y as f32 + 6.0);
                break 'scan;
            }
        }
    }
    both(&mut probe, &mut probe_b, at, 20);
    probe_b.press("ToastClose", 4);
    shot(&mut probe_b, "bea-sees-ana", &[]);
    probe_b
        .viewport(
            "viewport.lookAt",
            json!({ "eye": [5.0, 3.6, 5.0], "focus": [9.0, 6.0, 9.0], "now": true }),
        )
        .unwrap();
    both(&mut probe, &mut probe_b, at, 10);
    shot(&mut probe_b, "bea-faces-ana", &[]);
    probe_b
        .viewport(
            "viewport.lookAt",
            json!({ "eye": [-4.0, 7.0, 20.0], "focus": [2.0, 1.0, 0.0], "now": true }),
        )
        .unwrap();
    probe_b
        .viewport(
            "viewport.lookAt",
            json!({ "eye": [0.0, 4.0, 14.0], "focus": [-12.0, 1.0, 0.0], "now": true }),
        )
        .unwrap();
    both(&mut probe, &mut probe_b, at, 10);
    shot(&mut probe_b, "bea-sees-chip", &[]);
    probe_b
        .viewport(
            "viewport.lookAt",
            json!({ "eye": [-4.0, 7.0, 20.0], "focus": [2.0, 1.0, 0.0], "now": true }),
        )
        .unwrap();
    probe.key("Slash", false, false, 4);
    both(&mut probe, &mut probe_b, at, 4);
    shot(&mut probe, "ana-cursor-chat", &[]);
    probe.type_text("Over here!", 4);
    both(&mut probe, &mut probe_b, at, 20);
    shot(&mut probe_b, "bea-sees-chat", &[]);
    probe.key("Enter", false, false, 4);
    a.invoke(
        "collaborateSocial.react",
        &json!({ "emoji": "🎉", "at": [0.0, 1.0, 0.0] }),
    )
    .unwrap();
    both(&mut probe, &mut probe_b, at, 8);
    shot(&mut probe_b, "bea-sees-burst", &[]);
    both(&mut probe, &mut probe_b, at, 30);
    let pins = probe_b.names_with_prefix("CommentPin_");
    eprintln!("pins: {pins:?}");
    if let Some(pin) = pins.first()
        && let Some([x, y, w, h]) = probe_b.rect(pin)
    {
        probe_b.mouse_move((x + w / 2.0, y + h / 2.0), 6);
        shot(&mut probe_b, "bea-pin-preview", &[]);
    }
    let avatars = probe_b.names_with_prefix("PeoplePlate_camera_");
    eprintln!("avatars: {avatars:?}");
    if let Some(avatar) = avatars.first()
        && probe_b.right_click(avatar, 6)
    {
        both(&mut probe, &mut probe_b, at, 4);
        shot(&mut probe_b, "bea-person-menu", &[]);
        probe_b.key("Escape", false, false, 4);
    }
    probe_b.press("CollaboratePeopleButton", 4);
    both(&mut probe, &mut probe_b, at, 6);
    let follow = probe_b.names_with_prefix("FlyoutFollow_");
    if let Some(follow) = follow.first()
        && probe_b.press(follow, 4)
    {
        probe_b.key("Escape", false, false, 4);
        both(&mut probe, &mut probe_b, at, 30);
        shot(&mut probe_b, "bea-follows", &[]);
        probe.press("Tab_workspace", 4);
        probe_b.press("Tab_workspace", 4);
        both(&mut probe, &mut probe_b, at, 30);
        shot(&mut probe_b, "bea-follows-view", &[]);
    }
}
