use asterune_game_core::instance::InstanceId;
use serde_json::{Value, json};

use asterune_studio_services::reference_check::groups;
#[cfg(test)]
pub(crate) use asterune_studio_services::reference_check::{check, module_problems};

use crate::library;

impl super::StudioHost {
    pub(super) fn fix_problem(&self, id: InstanceId, fix: &str) -> Result<Value, String> {
        match fix {
            "packages-fetch" | "packages-update" => {
                let _ = id;
                self.package_fix(
                    if fix == "packages-fetch" {
                        "fetch"
                    } else {
                        "update"
                    },
                    true,
                )?;
                Ok(json!({}))
            }
            "add-astra-module" => {
                let root = self.project.borrow().root().to_path_buf();
                let mut manifest =
                    crate::project::application::read(&root).map_err(|error| error.to_string())?;
                if !manifest
                    .runtime
                    .modules
                    .add
                    .contains(&asterune_build::Module::Astra)
                {
                    manifest
                        .runtime
                        .modules
                        .add
                        .push(asterune_build::Module::Astra);
                }
                manifest
                    .runtime
                    .modules
                    .remove
                    .retain(|module| *module != asterune_build::Module::Astra);
                crate::project::application::write(&root, &manifest)
                    .map_err(|error| error.to_string())?;
                self.playtest.borrow_mut().want_prebuild();
                Ok(json!({ "fixed": fix }))
            }
            "remove-instance" => {
                self.project
                    .borrow_mut()
                    .document_mut()
                    .delete(vec![id])
                    .map_err(|error| error.to_string())?;
                Ok(json!({ "fixed": fix }))
            }
            other => Err(format!("unknown reference fix {other:?}")),
        }
    }

    pub(super) fn reference_problem_groups(&self) -> Vec<Value> {
        let project = self.project.borrow();
        let document = project.document();
        let manifest_stamp =
            asterune_platform::fs::metadata(project.root().join(crate::project::APPLICATION_FILE))
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| {
                    time.duration_since(asterune_platform::time::UNIX_EPOCH)
                        .ok()
                })
                .map_or(0, |since| since.as_nanos());
        let stamp = format!(
            "{}:{}:{manifest_stamp}",
            document.load_token(),
            document.revision()
        );
        if let Some((seen, groups)) = self.references.problems.borrow().as_ref()
            && *seen == stamp
        {
            return groups.clone();
        }
        let arena = document.arena();
        let library = library::root(&project);
        let mut found = self
            .references
            .index_of(document)
            .check(arena, document.root(), &library);
        if let Ok(manifest) = crate::project::application::read(project.root()) {
            found.extend(
                self.references
                    .index_of(document)
                    .module_problems(arena, &manifest.runtime),
            );
        }
        let groups = groups(arena, &found);
        *self.references.problems.borrow_mut() = Some((stamp, groups.clone()));
        groups
    }
}
