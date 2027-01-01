use crate::WorldRef;
use crate::datamodel::RuntimeContext;
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::scripting::services::history::HistoryBackend;
use crate::scripting::tests::{host, run_checked};
use crate::world::World;

struct LabelStack {
    past: Vec<String>,
    future: Vec<String>,
}

impl HistoryBackend for LabelStack {
    fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
    fn undo_label(&self) -> Option<String> {
        self.past.last().cloned()
    }
    fn redo_label(&self) -> Option<String> {
        self.future.last().cloned()
    }
    fn undo(&mut self) -> std::result::Result<Option<String>, String> {
        let label = self.past.pop();
        if let Some(label) = &label {
            self.future.push(label.clone());
        }
        Ok(label)
    }
    fn redo(&mut self) -> std::result::Result<Option<String>, String> {
        if self.future.last().is_some_and(|label| label == "poisoned") {
            return Err("the document refused the redo".into());
        }
        let label = self.future.pop();
        if let Some(label) = &label {
            self.past.push(label.clone());
        }
        Ok(label)
    }
}

fn studio_host() -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Studio));
    let host = ScriptHost::new_studio(world.clone(), "Studio").unwrap();
    (world, host)
}

#[test]
fn history_service_reflects_editor_stack() {
    let (_world, host) = studio_host();
    run_checked(
        &host,
        r#"
            local History = game:GetService("History")
            assert(History.CanUndo == false and History.CanRedo == false, "no editor, nothing to undo")
            assert(History.UndoLabel == nil and History.RedoLabel == nil)
            assert(History:Undo() == false and History:Redo() == false)
            "#,
        "no backend",
    );

    host.set_history_backend(Some(Box::new(LabelStack {
        past: vec!["Insert Part".into(), "Move Part".into()],
        future: vec![],
    })));
    run_checked(
        &host,
        r#"
            local History = game:GetService("History")
            local heard = {}
            History.Undone:Connect(function(label) table.insert(heard, "undo:" .. label) end)
            History.Redone:Connect(function(label) table.insert(heard, "redo:" .. label) end)

            assert(History.CanUndo and History.UndoLabel == "Move Part", "the top of the editor's stack")
            assert(not History.CanRedo)
            assert(History:Undo() == true)
            assert(History.UndoLabel == "Insert Part" and History.RedoLabel == "Move Part")
            assert(History:Redo() == true)
            assert(History:Undo() and History:Undo(), "both entries")
            assert(History:Undo() == false, "and then nothing")
            assert(History.CanUndo == false and History.CanRedo == true)
            assert(table.concat(heard, ",") == "undo:Move Part,redo:Move Part,undo:Move Part,undo:Insert Part", table.concat(heard, ","))
            "#,
        "with backend",
    );

    host.set_history_backend(Some(Box::new(LabelStack {
        past: vec![],
        future: vec!["poisoned".into()],
    })));
    run_checked(
        &host,
        r#"
            local History = game:GetService("History")
            local ok, err = pcall(function() return History:Redo() end)
            assert(not ok and tostring(err):find("refused the redo"), tostring(err))
            "#,
        "refused",
    );
}

#[test]
fn studio_identity_has_elevated_access() {
    let (_world, host) = studio_host();
    run_checked(
        &host,
        r#"
            assert(game:GetService("Selection"), "StudioEdit is held")
            assert(game:GetService("History"))
            assert(not pcall(function() return game:GetService("ChangeHistoryService") end), "unknown")
            "#,
        "studio",
    );

    let (_world, server) = {
        let world = WorldRef::new(World::new_with_context(RuntimeContext::Studio));
        let host = ScriptHost::new(world.clone(), "Studio").unwrap();
        (world, host)
    };
    run_checked(
        &server,
        r#"
            local ok, err = pcall(function() return game:GetService("History") end)
            assert(not ok and tostring(err):find("StudioEdit"), tostring(err))
            "#,
        "server",
    );
}

#[test]
fn log_service_history_and_events() {
    let (_world, host) = host();
    host.run(
            r#"
            local Log = game:GetService("Log")
            Log:Clear()
            local heard = {}
            Log.Message:Connect(function(text, level, time)
                assert(typeof(time) == "number")
                table.insert(heard, level.Name .. ":" .. text)
                print("echo " .. text)   -- recorded, but does not fire the signal again
            end)
            print("hello", 1)
            warn("careful")
            local lines = Log:History()
            assert(#lines == 4, #lines)
            assert(lines[1].Text == "hello 1" and lines[1].Level == Enum.LogLevel.Output)
            assert(lines[2].Text == "echo hello 1")
            assert(lines[3].Text == "careful" and lines[3].Level == Enum.LogLevel.Warning)
            assert(lines[4].Text == "echo careful")
            assert(lines[3].Time >= lines[1].Time)
            assert(table.concat(heard, ",") == "Output:hello 1,Warning:careful", table.concat(heard, ","))
            task.spawn(function() error("boom") end)
            _G.heard = heard
            "#,
            "log",
    )
    .unwrap();
    host.run(
        r#"
            local Log = game:GetService("Log")
            local lines = Log:History()
            assert(#lines == 6, #lines)
            local err = lines[5]
            assert(err.Level == Enum.LogLevel.Error and err.Text:find("boom"), err.Text)
            assert(lines[6].Text:find("^echo") and lines[6].Level == Enum.LogLevel.Output)
            assert(_G.heard[3]:find("^Error:") and _G.heard[3]:find("boom"), _G.heard[3])
            Log:Clear()
            assert(#Log:History() == 0)
            "#,
        "after",
    )
    .unwrap();
    let history = host.log_history();
    assert!(history.is_empty(), "{history:?}");
    let drained = host.drain_logs();
    assert!(
        drained
            .iter()
            .any(|log| log.message.contains("boom") && log.level == ScriptLogLevel::Error)
    );
}

#[test]
fn test_service_counts_results() {
    let (_world, host) = studio_host();
    host.run(
            r#"
            local Test = game:GetService("Tests")
            local seen = {}
            Test.Checked:Connect(function(ok, description)
                table.insert(seen, (ok and "ok:" or "no:") .. description)
            end)
            assert(Test.Running and Test.Checks == 0 and Test.Failures == 0)

            assert(Test:Check(1 + 1 == 2, "arithmetic") == true, "Check hands back what it was given")
            assert(Test:Check(false, "the door opened") == false)
            Test:Fail("nothing spawned")

            assert(Test.Checks == 3 and Test.Failures == 2, Test.Checks .. "/" .. Test.Failures)
            assert(table.concat(seen, ",") == "ok:arithmetic,no:the door opened,no:nothing spawned", table.concat(seen, ","))

            local report = Test:Summary()
            assert(report.Checks == 3 and report.Failures == 2 and report.Finished == false)
            assert(report.Passed == false)
            assert(#report.Failed == 2 and report.Failed[1].Description == "the door opened")
            assert(typeof(report.Failed[1].Time) == "number")
            assert(not pcall(function() report.Checks = 0 end), "the report is frozen")

            local finished
            Test.Finished:Connect(function(report) finished = report end)
            local final = Test:Finish()
            assert(final.Finished == true and finished.Failures == 2)
            assert(Test.Running == false)
            assert(not pcall(function() return Test:Finish() end), "finishing twice is an error")
            "#,
            "test service",
    )
    .unwrap();

    let report = host.test_report();
    assert_eq!(report.checks, 3);
    assert_eq!(report.failures, 2);
    assert!(report.finished);
    assert!(!report.passed());
    assert_eq!(report.failed[1].description, "nothing spawned");

    let logged: Vec<(ScriptLogLevel, String)> = host
        .drain_logs()
        .into_iter()
        .map(|log| (log.level, log.message))
        .collect();
    assert_eq!(
        logged,
        [
            (
                ScriptLogLevel::Error,
                "check failed: the door opened".to_owned()
            ),
            (
                ScriptLogLevel::Error,
                "check failed: nothing spawned".to_owned()
            ),
            (
                ScriptLogLevel::Output,
                "checks finished: 1 passed, 2 failed".to_owned()
            ),
        ]
    );
}

#[test]
fn test_input_uses_window_pipeline() {
    let (_world, host) = studio_host();
    run_checked(
        &host,
        r#"
            local Test = game:GetService("Tests")
            local Input = game:GetService("Input")

            local heard = {}
            Input.Began:Connect(function(object, processed)
                table.insert(heard, "began:" .. object.UserInputType.Name .. ":" .. object.KeyCode.Name)
            end)
            Input.Ended:Connect(function(object)
                table.insert(heard, "ended:" .. object.UserInputType.Name .. ":" .. object.KeyCode.Name)
            end)
            Input.Changed:Connect(function(object)
                table.insert(heard, "moved:" .. tostring(object.Position.X) .. "," .. tostring(object.Position.Y))
            end)

            Test.Input:Tap(Enum.KeyCode.E)
            Test.Input:Press("w")
            assert(Input:IsDown(Enum.KeyCode.W), "the ledger knows what is held")
            assert(#Test.Input.KeysDown == 1 and Test.Input.KeysDown[1] == Enum.KeyCode.W)

            Test.Input:Move(Vector2.new(120, 80))
            Test.Input:Click()
            assert(Input:IsDown(Enum.UserInputType.MouseButton1) == false, "the click let go")

            Test.Input:ReleaseAll()
            assert(not Input:IsDown(Enum.KeyCode.W), "and so did the key")

            assert(table.concat(heard, " ") ==
                "began:Keyboard:E ended:Keyboard:E began:Keyboard:W moved:120,80 " ..
                "began:MouseButton1:Unknown ended:MouseButton1:Unknown ended:Keyboard:W",
                table.concat(heard, " "))

            assert(Test.Input:Press(Enum.KeyCode.G) == false, "nothing was listening")

            assert(not pcall(function() Test.Input:Press("Nonsense") end))
            Test.Input:ReleaseAll()
            Test.Input:Press("Space")
            assert(Input:IsDown(Enum.KeyCode.Space))
            Test.Input:Release(" ")
            assert(not Input:IsDown(Enum.KeyCode.Space))
            "#,
        "test input",
    );
}
