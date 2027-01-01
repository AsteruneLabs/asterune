use std::path::Path;

use asterune_game_core::Payload;
use serde_json::{Value, json};

use super::StudioHost;
use crate::i18n::tr;

impl StudioHost {
    pub(super) fn tests_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "tests.state" => Ok(self.tests_state()),
            "tests.run" => {
                let mut code = self.code();
                if !code.is_rust() {
                    return Err(
                        "Astra project tests run during playtest; check Output for results".into(),
                    );
                }
                if code.test_run.is_some() {
                    return Ok(self.tests_state_of(&code));
                }
                let filter = payload.text("filter").map(str::to_owned);
                let roles: Vec<asterune_build::native::Role> = match payload.array("roles") {
                    Some(list) => list
                        .iter()
                        .filter_map(|role| {
                            role.as_str().and_then(asterune_build::native::Role::parse)
                        })
                        .collect(),
                    None => vec![asterune_build::native::Role::Offline],
                };
                let root = self.project.borrow().root().to_path_buf();
                let cases = std::sync::Arc::clone(&code.test_cases);
                cases.begin(&roles, filter.as_deref());
                code.test_filter = filter.clone();
                code.test_problem = None;
                let title = match &filter {
                    Some(filter) => tr!("editor.tasks.run_test", name = filter.clone()),
                    None => tr!("editor.tasks.run_tests"),
                };
                let spec = crate::tasks::Spec::new("code.tests", title)
                    .icon("class/test-tube")
                    .supersede("code.tests");
                let spawned =
                    self.tasks
                        .borrow_mut()
                        .spawn(spec, move |ctx: &crate::tasks::TaskContext| {
                            use asterune_build::native::{
                                self, BuildError, BuildOptions, CargoStatus,
                            };
                            let failed = |error: String| {
                                crate::tasks::TaskError::from(anyhow::anyhow!(error))
                            };
                            let project = native::NativeProject::open(&root)
                                .map_err(|error| failed(error.to_string()))?;
                            let sdk =
                                native::Sdk::locate().map_err(|error| failed(error.to_string()))?;
                            let options = BuildOptions {
                                status: CargoStatus::Events,
                                cancel: Some(ctx.cancel().flag()),
                                background: true,
                                ..BuildOptions::default()
                            };
                            let count = roles.len().max(1) as f32;
                            for (index, role) in roles.iter().enumerate() {
                                ctx.checkpoint()?;
                                let part =
                                    ctx.part(index as f32 / count, (index + 1) as f32 / count);
                                part.stage(role.id().to_owned());
                                let ran = native::test(
                                    &project,
                                    &sdk,
                                    *role,
                                    filter.as_deref(),
                                    &options,
                                    |event| match event {
                                        native::TestEvent::Build(
                                            native::BuildEvent::Progress { done, total, .. },
                                        ) => {
                                            part.steps(done, total);
                                        }
                                        native::TestEvent::Line(line) => part.log(line.to_owned()),
                                        native::TestEvent::Case(case) => {
                                            cases.edit(|list| list.push(case.clone()));
                                        }
                                        _ => {}
                                    },
                                );
                                match ran {
                                    Ok(found) => {
                                        cases.finish(*role, filter.as_deref(), found);
                                    }
                                    Err(BuildError::Cancelled) => {
                                        return Err(crate::tasks::TaskError::Cancelled);
                                    }
                                    Err(BuildError::Failed { diagnostics, .. }) => {
                                        let first = diagnostics
                                            .iter()
                                            .find(|diagnostic| {
                                                diagnostic.level == native::Level::Error
                                            })
                                            .map(native::Diagnostic::headline)
                                            .unwrap_or_else(|| "test build failed".to_owned());
                                        return Err(failed(format!(
                                            "Failed to build {role} tests: {first}"
                                        )));
                                    }
                                    Err(error) => return Err(failed(error.to_string())),
                                }
                            }
                            Ok(())
                        });
                code.test_run = Some(spawned);
                Ok(self.tests_state_of(&code))
            }
            other => Err(super::unknown_method(other)),
        }
    }

    pub(super) fn pump_tests(&self) {
        let Ok(mut code) = self.code.try_borrow_mut() else {
            return;
        };
        let ended = code.test_run.as_mut().and_then(crate::tasks::Spawned::take);
        let changed = code.test_cases.take_changed() || ended.is_some();
        if let Some(result) = ended {
            code.test_run = None;
            code.test_problem = result.err();
        }
        drop(code);
        if changed {
            self.push(json!({ "kind": "tests" }));
        }
    }

    fn tests_state(&self) -> Value {
        let code = self.code();
        self.tests_state_of(&code)
    }

    fn tests_state_of(&self, code: &crate::code::CodeState) -> Value {
        let root = self.project.borrow().root().to_path_buf();
        let cases: Vec<Value> = code
            .test_cases
            .list()
            .iter()
            .map(|case| {
                let (file, line, column) = match &case.location {
                    Some((file, line, column)) => (Some(relative(&root, file)), *line, *column),
                    None => (None, 0, 0),
                };
                json!({
                    "name": case.name,
                    "role": case.role.id(),
                    "outcome": match case.outcome {
                        asterune_build::native::Outcome::Passed => "passed",
                        asterune_build::native::Outcome::Failed => "failed",
                        asterune_build::native::Outcome::Ignored => "ignored",
                    },
                    "message": case.message,
                    "file": file,
                    "line": line,
                    "column": column,
                })
            })
            .collect();
        json!({
            "running": code.test_run.is_some(),
            "filter": code.test_filter,
            "problem": code.test_problem,
            "cases": cases,
        })
    }
}

fn relative(root: &Path, file: &Path) -> String {
    file.strip_prefix(root)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/")
}
