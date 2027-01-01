mod chrome;
mod explorer;
mod export;

use std::rc::Rc;

use crate::{StudioHost, StudioProject};
use asterune_engine::HostBridge;
use asterune_engine::shell::{self, ShellConfig, ShellProbe};
use serde_json::{Value, json};

fn scratch_project(tag: &str) -> StudioProject {
    StudioProject::create(
        asterune_testkit::scratch_path(&format!("studio-{tag}")),
        "Scratch",
    )
    .expect("create the scratch project")
}

fn config() -> ShellConfig {
    crate::shell_config("Studio test")
}

fn centre(probe: &ShellProbe, name: &str) -> (f32, f32) {
    let rect = probe.rect(name).unwrap_or_else(|| panic!("{name} mounted"));
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

fn children(host: &StudioHost, parent: Option<u64>) -> Vec<Value> {
    host.invoke(
        "document.children",
        &match parent {
            Some(id) => json!({ "parent": id }),
            None => Value::Null,
        },
    )
    .expect("the host lists a level of the tree")
    .as_array()
    .cloned()
    .unwrap_or_default()
}
