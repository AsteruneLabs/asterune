use asterune_platform::time::{Duration, Instant};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context, Result, anyhow, bail};
use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::{HostFailure, Payload};
use asterune_studio_services::plugins::testing::{
    TestOptions, TestOutcome as Outcome, TestReport, TestResult,
};
use serde_json::{Value, json};

use super::{
    StudioHost,
    mcp::{self, EditOutcome, EditRequest},
};
use crate::plugins::{self, Origin};
use crate::settings;
use crate::studio_assets::STUDIO_MAIN;

#[derive(Default)]
pub(crate) struct TestRun {
    plugin: String,
    filter: Option<String>,
    events: Vec<Value>,
    finished: bool,
    serial: u64,
    requests: VecDeque<(u64, Value)>,
    answers: HashMap<u64, Value>,
}

impl StudioHost {
    pub(crate) fn begin_test_run(&self, plugin: &str, filter: Option<String>) {
        self.plugins.borrow_mut().testing = Some(TestRun {
            plugin: plugin.to_owned(),
            filter,
            ..Default::default()
        });
    }

    pub(super) fn testing_plugin(&self) -> Option<String> {
        self.plugins
            .borrow()
            .testing
            .as_ref()
            .map(|run| run.plugin.clone())
    }

    pub(super) fn plugin_test_invoke(
        &self,
        method: &str,
        payload: &Value,
    ) -> Result<Value, String> {
        let Some(plugin) = self.testing_plugin() else {
            return Err(format!(
                "{method} is only available while plugin tests are running"
            ));
        };
        match method {
            "plugins.testPlan" => {
                let host = self.plugins.borrow();
                let run = host.testing.as_ref().ok_or("no test run")?;
                Ok(json!({ "plugin": plugin, "filter": run.filter }))
            }
            "plugins.testReset" => {
                self.cancel_session(None, "cancelled");
                let undone = {
                    let mut project = self.project.borrow_mut();
                    let document = project.document_mut();
                    let mut undone = 0usize;
                    while document.can_undo() && undone < 100_000 {
                        if !document.undo().map_err(|error| format!("{error:#}"))? {
                            break;
                        }
                        undone += 1;
                    }
                    document.clear_selection();
                    undone
                };
                self.announce_document();
                Ok(json!(undone))
            }
            "plugins.testInput" => {
                let request = payload["request"].clone();
                let mut host = self.plugins.borrow_mut();
                let run = host.testing.as_mut().ok_or("no test run")?;
                run.serial += 1;
                let serial = run.serial;
                run.requests.push_back((serial, request));
                Ok(json!(serial))
            }
            "plugins.testAnswer" => {
                let serial = payload.uint("serial").unwrap_or(0);
                let mut host = self.plugins.borrow_mut();
                let run = host.testing.as_mut().ok_or("no test run")?;
                Ok(match run.answers.remove(&serial) {
                    Some(answer) => json!({ "done": true, "answer": answer }),
                    None => json!({ "done": false }),
                })
            }
            "plugins.testReport" => {
                let event = payload["event"].clone();
                let mut host = self.plugins.borrow_mut();
                let run = host.testing.as_mut().ok_or("no test run")?;
                if matches!(event.text("kind"), Some("done") | Some("fatal")) {
                    run.finished = true;
                }
                run.events.push(event);
                Ok(Value::Null)
            }
            _ => Err(format!("{method} is not a test method")),
        }
    }

    pub(super) fn plugin_test_edit(
        &self,
        request: EditRequest,
    ) -> Result<EditOutcome, HostFailure> {
        if self.testing_plugin().is_none() {
            return Err(HostFailure::new(
                "notTesting",
                "Studio is not running plugin tests",
            ));
        }
        let result = mcp::edit_keyed(
            self.project.borrow_mut().document_mut(),
            request.label.as_deref().unwrap_or("Test fixture"),
            request.operations,
            request.select,
            None,
        )
        .map_err(|error| HostFailure::new("failed", format!("{error:#}")))?;
        self.announce_document();
        Ok(result)
    }

    fn take_test_requests(&self) -> Vec<(u64, Value)> {
        let mut host = self.plugins.borrow_mut();
        match host.testing.as_mut() {
            Some(run) => run.requests.drain(..).collect(),
            None => Vec::new(),
        }
    }

    fn answer_test_request(&self, serial: u64, answer: Value) {
        if let Some(run) = self.plugins.borrow_mut().testing.as_mut() {
            run.answers.insert(serial, answer);
        }
    }

    fn test_finished(&self) -> bool {
        self.plugins
            .borrow()
            .testing
            .as_ref()
            .is_some_and(|run| run.finished)
    }

    fn test_events(&self) -> Vec<Value> {
        self.plugins
            .borrow()
            .testing
            .as_ref()
            .map(|run| run.events.clone())
            .unwrap_or_default()
    }
}

fn combo(text: &str) -> Result<(String, bool, bool, bool), String> {
    let (mut ctrl, mut shift, mut alt) = (false, false, false);
    let mut key = None;
    for part in text.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" => ctrl = true,
            "shift" => shift = true,
            "alt" | "option" => alt = true,
            "" => return Err(format!("\"{text}\" is not a key combination")),
            _ => {
                if key.is_some() {
                    return Err(format!("\"{text}\" names more than one key"));
                }
                key = Some(part.to_owned());
            }
        }
    }
    let key = key.ok_or_else(|| format!("\"{text}\" names no key"))?;
    let name = match key.as_str() {
        single if single.len() == 1 && single.chars().all(|c| c.is_ascii_alphabetic()) => {
            format!("Key{}", single.to_ascii_uppercase())
        }
        single if single.len() == 1 && single.chars().all(|c| c.is_ascii_digit()) => {
            format!("Digit{single}")
        }
        "Esc" | "esc" | "escape" => "Escape".to_owned(),
        "Del" | "del" | "delete" => "Delete".to_owned(),
        "Return" | "return" | "enter" => "Enter".to_owned(),
        "space" => "Space".to_owned(),
        "tab" => "Tab".to_owned(),
        "[" => "BracketLeft".to_owned(),
        "]" => "BracketRight".to_owned(),
        "/" => "Slash".to_owned(),
        "." => "Period".to_owned(),
        "," => "Comma".to_owned(),
        "-" => "Minus".to_owned(),
        "=" => "Equal".to_owned(),
        "Left" => "ArrowLeft".to_owned(),
        "Right" => "ArrowRight".to_owned(),
        "Up" => "ArrowUp".to_owned(),
        "Down" => "ArrowDown".to_owned(),
        other => other.to_owned(),
    };
    Ok((name, ctrl, shift, alt))
}

fn point(request: &Value) -> (f32, f32) {
    let axis = |field: &str| request.get(field).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    (axis("x"), axis("y"))
}

fn perform(probe: &mut ShellProbe, request: &Value) -> Value {
    const SETTLE: usize = 2;
    match request.text("kind").unwrap_or_default() {
        "key" => match combo(request.text("combo").unwrap_or_default()) {
            Ok((key, ctrl, shift, alt)) => {
                probe.press_key(&key, ctrl, shift, alt, None, SETTLE);
                json!({ "ok": true })
            }
            Err(problem) => json!({ "ok": false, "error": problem }),
        },
        "type" => {
            probe.type_text(request.text("text").unwrap_or_default(), SETTLE);
            json!({ "ok": true })
        }
        "down" => {
            probe.mouse_down(point(request), SETTLE);
            json!({ "ok": true })
        }
        "move" => {
            probe.mouse_move(point(request), SETTLE);
            json!({ "ok": true })
        }
        "up" => {
            probe.mouse_up(SETTLE);
            json!({ "ok": true })
        }
        "click" => {
            let name = request.text("name").unwrap_or_default();
            let pressed = match request.text("within") {
                Some(scope) => probe.press_within(scope, name, SETTLE),
                None => probe.press(name, SETTLE),
            };
            json!({ "ok": pressed })
        }
        "text" => {
            let name = request.text("name").unwrap_or_default();
            json!({ "ok": probe.exists(name), "texts": probe.text_under(name) })
        }
        other => json!({ "ok": false, "error": format!("the runner cannot do \"{other}\"") }),
    }
}

struct Scratch {
    root: PathBuf,
    keep: bool,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        settings::pin_for_test(None);
        if !self.keep {
            let _ = asterune_platform::fs::remove_dir_all(&self.root);
        }
    }
}

fn outcome(name: &str) -> Outcome {
    match name {
        "passed" => Outcome::Passed,
        "skipped" => Outcome::Skipped,
        _ => Outcome::Failed,
    }
}

pub fn run_plugin_tests(root: &Path, options: &TestOptions) -> Result<TestReport> {
    let started = Instant::now();
    let root = root
        .canonicalize()
        .map(asterune_fs::path::simplified)
        .with_context(|| format!("{} could not be opened", root.display()))?;
    let manifest = asterune_platform::fs::read_to_string(root.join(plugins::manifest::FILE))
        .map_err(|_| anyhow!("Cannot read package.json in {}", root.display()))
        .and_then(|text| plugins::manifest::parse(&text).map_err(|problem| anyhow!(problem)))?;
    let tests = plugins::read_tests(&root).map_err(|problem| anyhow!(problem))?;
    let specs: Vec<String> = tests
        .keys()
        .filter(|path| plugins::is_spec(path))
        .cloned()
        .collect();
    let mut report = TestReport {
        plugin: manifest.id.clone(),
        name: manifest.name.clone(),
        specs: specs.clone(),
        ..Default::default()
    };
    if specs.is_empty() {
        bail!(
            "No tests found for {}. Add a test file such as tests/{}.spec.astra",
            manifest.name,
            plugins::scaffold::folder_name(&manifest.name)
        );
    }

    let scratch = Scratch {
        root: asterune_platform::fs::temp_dir().join(format!(
            "asterune-plugin-test-{}-{}",
            asterune_platform::process_id(),
            asterune_platform::time::SystemTime::now()
                .duration_since(asterune_platform::time::UNIX_EPOCH)
                .map(|since| since.as_nanos())
                .unwrap_or_default()
        )),
        keep: options.keep,
    };
    let config = scratch.root.join("config");
    asterune_platform::fs::create_dir_all(&config)
        .context("Failed to create temporary plugin settings folder")?;
    settings::pin_for_test(Some(config.join("studio.json")));
    let project_dir = scratch.root.join("project");
    let project = crate::StudioProject::create(&project_dir, format!("{} tests", manifest.name))
        .context("Failed to create temporary plugin test project")?;
    {
        let mut store = plugins::Store::load();
        store.linked = vec![root.clone()];
        let key = plugins::store::state_key(Origin::Linked, &manifest.id, Some(&project_dir));
        let digest = manifest.permissions.digest();
        store.update(&key, |state| {
            state.enabled = true;
            state.approved = Some(digest.clone());
        });
        store.save().map_err(|problem| {
            anyhow!("failed to save temporary plugin test settings: {problem}")
        })?;
    }

    let host = StudioHost::new(project);
    host.begin_test_run(&manifest.id, options.filter.clone());
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let shell = ShellConfig {
        title: "Studio plugin tests".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    };
    let mut probe = shell::probe(&shell, bridge, (1600, 900), 4, true)
        .context("Failed to start Studio in headless mode")?;

    let timeout = options.timeout.unwrap_or(Duration::from_secs(300));
    while !host.test_finished() {
        if started.elapsed() > timeout {
            report.fatal = Some(format!(
                "Plugin tests timed out after {} s",
                timeout.as_secs()
            ));
            break;
        }
        probe.step(1);
        for (serial, request) in host.take_test_requests() {
            let answer = perform(&mut probe, &request);
            host.answer_test_request(serial, answer);
        }
    }

    for event in host.test_events() {
        match event.text("kind") {
            Some("result") => report.results.push(TestResult {
                file: event.text("file").unwrap_or_default().to_owned(),
                name: event.text("name").unwrap_or_default().to_owned(),
                outcome: outcome(event.text("outcome").unwrap_or_default()),
                message: event.text("message").map(str::to_owned),
                milliseconds: event.number("ms").unwrap_or(0.0),
            }),
            Some("fatal") => {
                report.fatal = Some(
                    event
                        .text("message")
                        .unwrap_or("Plugin test run failed")
                        .to_owned(),
                );
            }
            Some("output") => {
                if let Some(line) = event.text("text") {
                    report.output.push(line.to_owned());
                }
            }
            _ => {}
        }
    }
    drop(probe);
    report.seconds = started.elapsed().as_secs_f64();
    report.kept = options.keep.then(|| scratch.root.clone());
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::combo;

    #[test]
    fn key_combinations_parse_shortcut_syntax() {
        assert_eq!(
            combo("Ctrl+Alt+H").unwrap(),
            ("KeyH".into(), true, false, true)
        );
        assert_eq!(
            combo("Escape").unwrap(),
            ("Escape".into(), false, false, false)
        );
        assert_eq!(
            combo("shift+3").unwrap(),
            ("Digit3".into(), false, true, false)
        );
        assert_eq!(
            combo("Del").unwrap(),
            ("Delete".into(), false, false, false)
        );
        assert_eq!(
            combo("]").unwrap(),
            ("BracketRight".into(), false, false, false)
        );
        assert!(combo("Ctrl+").is_err());
        assert!(combo("A+B").is_err());
    }
}
