use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{CheckReport, Problem};
use crate::instance::ecs::{Loss, definition::DefinitionStatus};
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use crate::layout::{INIT_FILE, SCENE_FILE, SceneFiles, Scope, Storage};
use crate::packages::Language;
use crate::world::World;

#[doc(hidden)]
pub struct ScriptSyntax(pub fn(&str) -> Vec<SyntaxError>);

inventory::collect!(ScriptSyntax);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyntaxError {
    pub line: usize,
    pub message: String,
}

struct Finding {
    problem: Problem,
    warning: bool,
    fault: String,
}

struct Kept {
    file: String,
    place: Option<String>,
    copy: bool,
}

pub(super) struct Contents {
    root: PathBuf,
    astra: bool,
    said: HashSet<(Option<String>, String)>,
    faults: HashSet<String>,
    copies: Vec<Finding>,
}

impl Contents {
    pub(super) fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            astra: crate::packages::project_language(root) == Language::Astra,
            said: HashSet::new(),
            faults: HashSet::new(),
            copies: Vec::new(),
        }
    }

    pub(super) fn scan(&mut self, world: &mut World, files: &SceneFiles, report: &mut CheckReport) {
        self.scripts(world.instances(), files, report);
        if self.astra {
            let own: HashSet<InstanceId> = world.instances().iter().map(|node| node.id).collect();
            let _ = crate::game::mount_project_packages(world, &self.root);
            self.components(world.instances_mut(), &own, files, report);
        }
    }

    pub(super) fn finish(mut self, report: &mut CheckReport) {
        for finding in std::mem::take(&mut self.copies) {
            if !self.faults.contains(&finding.fault) {
                self.say(finding, report);
            }
        }
    }

    fn find(
        &mut self,
        kept: Kept,
        warning: bool,
        fault: String,
        message: String,
        report: &mut CheckReport,
    ) {
        let finding = Finding {
            problem: Problem {
                place: kept.place,
                message,
            },
            warning,
            fault,
        };
        if kept.copy {
            self.copies.push(finding);
        } else {
            self.faults.insert(finding.fault.clone());
            self.say(finding, report);
        }
    }

    fn say(&mut self, finding: Finding, report: &mut CheckReport) {
        let Problem { place, message } = &finding.problem;
        if self.said.insert((place.clone(), message.clone())) {
            if finding.warning {
                report.warnings.push(finding.problem);
            } else {
                report.problems.push(finding.problem);
            }
        }
    }

    fn scripts(&mut self, arena: &InstanceArena, files: &SceneFiles, report: &mut CheckReport) {
        let Some(syntax) = inventory::iter::<ScriptSyntax>.into_iter().next() else {
            return;
        };
        for node in arena.iter() {
            let InstanceComponent::Script(script) = &node.component else {
                continue;
            };
            if self.astra && node.class == ClassId::ComponentDefinition {
                continue;
            }
            for error in (syntax.0)(&script.source) {
                let Some(kept) = kept_in(arena, files, node.id) else {
                    continue;
                };
                let message = format!("{}:{}: {}", kept.file, error.line, error.message);
                let fault = format!("{}:{}: {}", node.name, error.line, error.message);
                self.find(kept, false, fault, message, report);
            }
        }
    }

    fn components(
        &mut self,
        arena: &mut InstanceArena,
        own: &HashSet<InstanceId>,
        files: &SceneFiles,
        report: &mut CheckReport,
    ) {
        let messages = arena.sync_component_definitions();
        let kept_in = |arena: &InstanceArena, id: InstanceId| {
            own.contains(&id).then(|| kept_in(arena, files, id))?
        };
        for message in messages {
            if let (true, Some(DefinitionStatus::Error(error)), Some(kept)) = (
                message.error,
                arena.definition_status(message.definition),
                kept_in(arena, message.definition),
            ) {
                let text = format!("{}: {error}", kept.file);
                self.find(kept, false, text.clone(), text, report);
            }
            for value in message.lost {
                let Some(kept) = kept_in(arena, value.id) else {
                    continue;
                };
                let after = match value.loss {
                    Loss::Dropped => "the next save drops it",
                    Loss::Reset => "the field has its default instead",
                    Loss::Unreadable | Loss::Disallowed => {
                        "the game runs as if the component were not there"
                    }
                };
                let text = format!(
                    "{}: {}: {} ({after})",
                    kept.file,
                    arena.full_name(value.id).unwrap_or_default(),
                    value.reason
                );
                self.find(
                    kept,
                    value.loss == Loss::Dropped,
                    value.reason,
                    text,
                    report,
                );
            }
        }
        let store = arena.components();
        for key in store.keys().filter(|key| store.definition(*key).is_none()) {
            let name = store.name(key);
            let refused = arena
                .iter()
                .any(|node| node.class == ClassId::ComponentDefinition && node.name == name);
            if refused {
                continue;
            }
            let hint = name
                .strip_prefix('@')
                .filter(|plain| {
                    store
                        .key(plain)
                        .is_some_and(|key| store.definition(key).is_some())
                })
                .map(|plain| format!(" ({plain}, without the @, is defined)"))
                .unwrap_or_default();
            for id in store.orphan_ids(key) {
                if let Some(kept) = kept_in(arena, *id) {
                    let text = format!(
                        "{}: {}: nothing defines its component {name}{hint}",
                        kept.file,
                        arena.full_name(*id).unwrap_or_default()
                    );
                    self.find(kept, true, format!("undefined {name}"), text, report);
                }
            }
        }
    }
}

fn kept_in(arena: &InstanceArena, files: &SceneFiles, id: InstanceId) -> Option<Kept> {
    let mut copy = false;
    for at in std::iter::successors(Some(id), |at| arena.get(*at)?.parent) {
        let node = arena.get(at)?;
        copy |= node.scene.is_some();
        let Some(stored) = node.unique_id.and_then(|uid| files.stored(uid)) else {
            continue;
        };
        let script = matches!(node.component, InstanceComponent::Script(_));
        let holds = |path: &&String| match &path[stored.path.len() + 1..] {
            SCENE_FILE | INIT_FILE => !script,
            inner => {
                script
                    && !inner.contains('/')
                    && inner.starts_with("init.")
                    && inner.ends_with(".astra")
            }
        };
        let file = match stored.storage {
            Storage::Scene | Storage::Script => None,
            Storage::Directory | Storage::Service => {
                files.files_under(&stored.path).find(holds).cloned()
            }
        };
        return Some(Kept {
            file: file.unwrap_or_else(|| stored.path.clone()),
            place: match &stored.scope {
                Scope::Game => None,
                Scope::Scene(key) => Some(key.clone()),
            },
            copy,
        });
    }
    None
}
