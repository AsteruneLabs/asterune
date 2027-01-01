use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use asterune_game_core::packages::{self, Language, Lock, PackageName, Role, preview};
use serde_json::json;

use super::packages_contract as contract;
use crate::i18n::tr;
use crate::tasks::{Commit, TaskContext, TaskError};

pub(super) enum Pending {
    Update(Box<preview::UpdatePreview>),
    Remove(PackageName),
    Add(Box<preview::Offered>),
    Make(Box<packages::authoring::MakePlan>),
    Publish(PackageName, PathBuf),
}

#[derive(Default)]
pub(super) struct Sheets {
    pub shown: Option<contract::Sheet>,
    pending: Option<Pending>,
    pub revision: u64,
    generation: u64,
    working: Option<u64>,
}

impl Sheets {
    fn set(&mut self, shown: Option<contract::Sheet>, pending: Option<Pending>) {
        self.shown = shown;
        self.pending = pending;
        self.revision += 1;
    }

    fn next(&mut self) -> u64 {
        self.generation += 1;
        self.working = None;
        self.generation
    }
}

const UPDATES_FILE: &str = ".asterune/package-updates.json";

fn lock_key(lock: &Lock) -> String {
    lock.packages
        .iter()
        .map(|package| format!("{} {} {}", package.name, package.version, package.hash))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn remembered_updates(root: &Path) -> Option<BTreeMap<String, contract::Update>> {
    let lock = Lock::read(root).ok().flatten()?;
    let text = asterune_platform::fs::read_to_string(root.join(UPDATES_FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    if value["lock"].as_str()? != lock_key(&lock) {
        return None;
    }
    serde_json::from_value(value["updates"].clone()).ok()
}

fn remember_updates(root: &Path, found: &[preview::Newer]) -> Result<(), String> {
    let lock = Lock::read(root)
        .map_err(|error| error.to_string())?
        .unwrap_or_default();
    let updates: BTreeMap<String, contract::Update> = found
        .iter()
        .map(|newer| {
            (
                newer.name.to_string(),
                contract::Update {
                    version: newer.newest.to_string(),
                    in_range: newer.in_range,
                },
            )
        })
        .collect();
    let path = root.join(UPDATES_FILE);
    if let Some(parent) = path.parent() {
        asterune_platform::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text =
        serde_json::to_string_pretty(&json!({ "lock": lock_key(&lock), "updates": updates }))
            .unwrap_or_default();
    asterune_platform::fs::write(&path, text + "\n")
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn keys<T: Copy>(items: &[T], key: fn(T) -> &'static str) -> Vec<String> {
    items.iter().map(|item| key(*item).to_owned()).collect()
}

fn update_sheet(
    preview: &preview::UpdatePreview,
    name: Option<String>,
    to: Option<String>,
) -> contract::Sheet {
    let version = |version: &Option<semver::Version>| version.as_ref().map(ToString::to_string);
    contract::Sheet::Update {
        name,
        to,
        changes: preview
            .changes
            .iter()
            .map(|change| contract::Change {
                name: change.name.to_string(),
                from: version(&change.from),
                to: version(&change.to),
                source: change.source.clone(),
                changelog: change.changelog.clone(),
                new_permissions: keys(&change.new_permissions, packages::Permission::key),
            })
            .collect(),
        lost: preview.lost.clone(),
    }
}

fn offer_sheet(offered: &preview::Offered) -> contract::Sheet {
    let manifest = &offered.manifest;
    let source = match &offered.dependency.source {
        packages::Source::Bundled => "engine",
        packages::Source::Git { .. } => "git",
        packages::Source::Path(_) => "folder",
    };
    contract::Sheet::Offer {
        offered: contract::Offered {
            name: manifest.name.to_string(),
            version: manifest.version.to_string(),
            description: manifest.description.clone(),
            source: source.to_owned(),
            origin: offered.dependency.source.describe(),
            roles: keys(&manifest.roles, Role::key),
            languages: keys(&manifest.languages, Language::key),
            permissions: keys(&manifest.permissions, packages::Permission::key),
            features: manifest.features.keys().cloned().collect(),
            dependencies: manifest
                .dependencies
                .keys()
                .map(ToString::to_string)
                .collect(),
            refused: offered.refused.clone(),
        },
    }
}

fn parse_name(text: &str) -> Result<PackageName, String> {
    PackageName::parse(text).map_err(|error| error.to_string())
}

fn parse_version(text: &str) -> Result<semver::Version, String> {
    semver::Version::parse(text.strip_prefix('v').unwrap_or(text))
        .map_err(|error| format!("{text}: {error}"))
}

type Worked = (contract::Sheet, Option<Pending>);

fn apply(root: &Path, pending: Pending) -> Result<contract::Acted, String> {
    let fail = |error: packages::PackageError| error.to_string();
    let mut report = Vec::new();
    let message = match pending {
        Pending::Publish(name, dir) => {
            let tag =
                packages::authoring::publish(&dir, true, &asterune_spawn::output).map_err(fail)?;
            return Ok(contract::Acted {
                message: tr!(
                    "packages.messages.published",
                    name = name.to_string(),
                    tag = tag
                ),
                report: Vec::new(),
            });
        }
        Pending::Make(plan) => {
            let made = packages::authoring::make_planned(root, &plan).map_err(fail)?;
            report = made
                .by_hand
                .iter()
                .map(|line| {
                    tr!(
                        "packages.messages.check_require",
                        file = line.file.clone(),
                        line = line.line,
                        text = line.text.clone()
                    )
                })
                .collect();
            tr!(
                "packages.messages.made_from",
                name = plan.name.to_string(),
                folder = made.folder,
                count = made.moved.len()
            )
        }
        Pending::Update(worked) => {
            preview::apply_update(root, &worked).map_err(fail)?;
            report = packages::eject::update_report(root).map_err(fail)?;
            match worked.changes.as_slice() {
                [] => tr!("packages.messages.up_to_date"),
                [change] => tr!(
                    "packages.messages.updated_one",
                    name = change.name.to_string(),
                    version = change
                        .to
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default()
                ),
                changes => tr!("packages.messages.updated", count = changes.len()),
            }
        }
        Pending::Remove(name) => {
            packages::remove_requirement(root, &name).map_err(fail)?;
            tr!("packages.messages.removed", name = name.to_string())
        }
        Pending::Add(offered) => {
            let name = offered.manifest.name.clone();
            let resolution = packages::add_offered(root, &offered).map_err(fail)?;
            let version = resolution
                .get(&name)
                .map(|package| package.manifest.version.to_string())
                .unwrap_or_default();
            tr!(
                "packages.messages.added",
                name = name.to_string(),
                version = version
            )
        }
    };
    asterune_build::native::packages::sync_gameplay_from_lock(root)
        .map_err(|error| error.to_string())?;
    Ok(contract::Acted { message, report })
}

impl super::StudioHost {
    fn packages_root(&self) -> PathBuf {
        self.project.borrow().root().to_path_buf()
    }

    pub(super) fn package_sheet(&self) -> (Option<contract::Sheet>, u64) {
        let gone = {
            let sheets = self.package_sheets.borrow();
            matches!(sheets.shown, Some(contract::Sheet::Working { .. }))
                && sheets
                    .working
                    .is_some_and(|task| !self.tasks.borrow().is_live(task))
        };
        if gone {
            let mut sheets = self.package_sheets.borrow_mut();
            sheets.next();
            sheets.set(None, None);
        }
        let sheets = self.package_sheets.borrow();
        (sheets.shown.clone(), sheets.revision)
    }

    fn begin_sheet(
        &self,
        background: bool,
        title: String,
        work: impl FnOnce(&Path) -> Result<Worked, String> + Send + 'static,
    ) -> Result<Option<u64>, String> {
        let root = self.packages_root();
        let generation = self.package_sheets.borrow_mut().next();
        if background {
            self.package_sheets.borrow_mut().set(
                Some(contract::Sheet::Working {
                    title: title.clone(),
                }),
                None,
            );
            self.announce_document();
        }
        let spec = self.task("packages.sheet", title.clone()).icon("box");
        let failed = title.clone();
        let begun = self.now_or_in_background(
            background,
            spec,
            move |_: &TaskContext| -> Result<Worked, TaskError> {
                Ok(work(&root).unwrap_or_else(|message| {
                    (
                        contract::Sheet::Failed {
                            title: failed,
                            message,
                        },
                        None,
                    )
                }))
            },
            move |host: &super::StudioHost, (sheet, pending): Worked| {
                let mut sheets = host.package_sheets.borrow_mut();
                if sheets.generation == generation {
                    sheets.working = None;
                    sheets.set(Some(sheet), pending);
                    drop(sheets);
                    host.announce_document();
                }
                Ok(((), Commit::done()))
            },
        )?;
        Ok(match begun {
            super::tasks::Begun::Done(()) => None,
            super::tasks::Begun::Pending(task) => {
                let mut sheets = self.package_sheets.borrow_mut();
                if sheets.generation == generation {
                    sheets.working = Some(task);
                }
                Some(task)
            }
        })
    }

    pub(super) fn package_preview(
        &self,
        request: &contract::Preview,
    ) -> Result<Option<u64>, String> {
        let git = Lock::read(&self.packages_root())
            .ok()
            .flatten()
            .is_some_and(|lock| {
                lock.packages
                    .iter()
                    .any(|package| matches!(package.source, packages::LockedSource::Git { .. }))
            });
        let background = request.background.unwrap_or(false) && git;
        match request.action.as_str() {
            "update" => {
                let name = request.name.as_deref().map(parse_name).transpose()?;
                let to = match (&name, request.to.as_deref()) {
                    (Some(_), Some(to)) => Some(parse_version(to)?),
                    (None, Some(_)) => {
                        return Err("Specify a package to update beyond its version range".into());
                    }
                    _ => None,
                };
                let shown_name = name.as_ref().map(ToString::to_string);
                let shown_to = to.as_ref().map(ToString::to_string);
                self.begin_sheet(
                    background,
                    tr!("packages.tasks.working_out_update"),
                    move |root| {
                        let refresh = name.clone().map(|name| BTreeSet::from([name]));
                        let worked = preview::preview_update(
                            root,
                            refresh.as_ref(),
                            name.as_ref().zip(to.as_ref()),
                        )
                        .map_err(|error| error.to_string())?;
                        Ok((
                            update_sheet(&worked, shown_name, shown_to),
                            Some(Pending::Update(Box::new(worked))),
                        ))
                    },
                )
            }
            "remove" => {
                let name = parse_name(request.name.as_deref().unwrap_or_default())?;
                self.begin_sheet(false, tr!("packages.tasks.finding_uses"), move |root| {
                    let uses = preview::uses(root, &name).map_err(|error| error.to_string())?;
                    let sheet = contract::Sheet::Remove {
                        name: name.to_string(),
                        uses: uses
                            .references
                            .iter()
                            .map(|found| contract::Use {
                                file: found.file.clone(),
                                line: found.line as u64,
                                how: found.how.to_owned(),
                            })
                            .collect(),
                        needed_by: uses.packages.iter().map(ToString::to_string).collect(),
                        copies: uses.copies,
                    };
                    Ok((sheet, Some(Pending::Remove(name))))
                })
            }
            "publish" => {
                let name = parse_name(request.name.as_deref().unwrap_or_default())?;
                let lock = Lock::read(&self.packages_root())
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let Some(packages::LockedSource::Path(path)) =
                    lock.get(&name).map(|locked| locked.source.clone())
                else {
                    return Err(tr!(
                        "packages.publish.only_folders",
                        name = name.to_string()
                    ));
                };
                self.begin_sheet(
                    false,
                    tr!("packages.tasks.publishing", name = name.to_string()),
                    move |root| {
                        let dir = root.join(&path);
                        let plan = packages::authoring::plan_publish(&dir, &asterune_spawn::output)
                            .map_err(|error| error.to_string())?;
                        let sheet = contract::Sheet::Publish {
                            name: plan.name.to_string(),
                            version: plan.version.to_string(),
                            tag: plan.tag.clone(),
                            tests: plan.tests,
                            refused: plan.refused.clone(),
                        };
                        let pending = plan.refused.is_none().then(|| Pending::Publish(name, dir));
                        Ok((sheet, pending))
                    },
                )
            }
            other => Err(format!("no package preview {other}")),
        }
    }

    pub(super) fn package_plan_make(&self, request: &contract::PlanMake) -> Result<(), String> {
        let name = parse_name(&request.name)?;
        let (scenes, code) = (request.scenes.clone(), request.code.clone());
        self.begin_sheet(
            false,
            tr!("packages.tasks.planning", name = name.to_string()),
            move |root| {
                let plan = packages::authoring::plan_make(root, &name, &scenes, &code)
                    .map_err(|error| error.to_string())?;
                Ok((make_sheet(&plan), Some(Pending::Make(Box::new(plan)))))
            },
        )?;
        Ok(())
    }
}

fn make_sheet(plan: &packages::authoring::MakePlan) -> contract::Sheet {
    contract::Sheet::Make {
        name: plan.name.to_string(),
        folder: plan.folder.clone(),
        moves: plan
            .moves
            .iter()
            .map(|(from, to)| contract::Move {
                from: from.clone(),
                to: to.clone(),
            })
            .collect(),
        instances: plan
            .instances
            .iter()
            .map(|found| contract::Use {
                file: found.file.clone(),
                line: found.line as u64,
                how: found.how.to_owned(),
            })
            .collect(),
        requires: plan
            .requires
            .rewrites
            .iter()
            .map(|rewrite| contract::Rewrite {
                file: rewrite.file.clone(),
                line: rewrite.line as u64,
                from: rewrite.from.clone(),
                to: rewrite.to.clone(),
            })
            .collect(),
        by_hand: plan
            .requires
            .by_hand
            .iter()
            .map(|line| contract::Line {
                file: line.file.clone(),
                line: line.line as u64,
                text: line.text.clone(),
            })
            .collect(),
    }
}

impl super::StudioHost {
    pub(super) fn package_offer(
        &self,
        request: &contract::OfferRequest,
    ) -> Result<Option<u64>, String> {
        let background = request.background.unwrap_or(false) && request.kind == "git";
        let needed = |value: &Option<String>, what: &str| -> Result<String, String> {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| tr!("packages.add.needs", what = what.to_owned()))
        };
        let offer = match request.kind.as_str() {
            "engine" => preview::Offer::Engine(parse_name(&needed(&request.name, "name")?)?),
            "git" => {
                let url = needed(&request.url, "url")?;
                match request.version.as_deref() {
                    None | Some("") => {
                        return self.begin_sheet(
                            background,
                            tr!("packages.tasks.reading_versions"),
                            move |_| {
                                let versions = preview::git_versions(&url)
                                    .map_err(|error| error.to_string())?;
                                let versions = versions.iter().map(ToString::to_string).collect();
                                Ok((contract::Sheet::Versions { url, versions }, None))
                            },
                        );
                    }
                    Some(version) => preview::Offer::Git {
                        url,
                        version: parse_version(version)?,
                    },
                }
            }
            "folder" => preview::Offer::Folder(PathBuf::from(needed(&request.path, "path")?)),
            other => return Err(format!("no package source {other}")),
        };
        self.begin_sheet(
            background,
            tr!("packages.tasks.reading_package"),
            move |root| {
                let offered = preview::offer(root, &offer).map_err(|error| error.to_string())?;
                let pending = offered
                    .refused
                    .is_none()
                    .then(|| Pending::Add(Box::new(offered.clone())));
                Ok((offer_sheet(&offered), pending))
            },
        )
    }

    pub(super) fn package_apply(&self, background: bool) -> Result<contract::Applied, String> {
        let pending = self
            .package_sheets
            .borrow_mut()
            .pending
            .take()
            .ok_or_else(|| tr!("packages.add.nothing_to_apply"))?;
        let root = self.packages_root();
        let (title, network) = match &pending {
            Pending::Update(_) => (tr!("packages.tasks.updating"), false),
            Pending::Remove(name) => (
                tr!("packages.tasks.removing", name = name.to_string()),
                false,
            ),
            Pending::Add(offered) => (
                tr!(
                    "packages.tasks.adding",
                    name = offered.manifest.name.to_string()
                ),
                matches!(offered.dependency.source, packages::Source::Git { .. }),
            ),
            Pending::Make(plan) => (
                tr!("packages.tasks.making", name = plan.name.to_string()),
                false,
            ),
            Pending::Publish(name, _) => (
                tr!("packages.tasks.publishing", name = name.to_string()),
                true,
            ),
        };
        let making = matches!(pending, Pending::Make(_));
        if making && (self.project.borrow().is_dirty() || self.parked.borrow().any_dirty()) {
            self.package_sheets.borrow_mut().pending = Some(pending);
            return Err(tr!("packages.make.save_first"));
        }
        if let Pending::Make(plan) = &pending {
            let again = packages::authoring::plan_make(&root, &plan.name, &plan.scenes, &plan.code)
                .map_err(|error| error.to_string())?;
            if again != **plan {
                let sheet = make_sheet(&again);
                self.package_sheets
                    .borrow_mut()
                    .set(Some(sheet), Some(Pending::Make(Box::new(again))));
                self.announce_document();
                return Err(tr!("packages.make.changed"));
            }
        }
        let background = background && network;
        let generation = self.package_sheets.borrow_mut().next();
        if background {
            self.package_sheets.borrow_mut().set(
                Some(contract::Sheet::Working {
                    title: title.clone(),
                }),
                None,
            );
            self.announce_document();
        }
        let spec = self
            .task("packages.apply", title.clone())
            .icon("box")
            .writes();
        let failed = title.clone();
        let moved_scenes = match &pending {
            Pending::Make(plan) => Some((plan.name.clone(), plan.scenes.clone())),
            _ => None,
        };
        let begun = self.now_or_in_background(
            background,
            spec,
            move |_: &TaskContext| -> Result<Result<contract::Acted, String>, TaskError> {
                Ok(apply(&root, pending))
            },
            move |host: &super::StudioHost, acted: Result<contract::Acted, String>| match acted {
                Ok(acted) => {
                    for line in &acted.report {
                        tracing::info!("{line}");
                    }
                    {
                        let mut sheets = host.package_sheets.borrow_mut();
                        if sheets.generation == generation {
                            sheets.working = None;
                            sheets.set(None, None);
                        }
                    }
                    if let Some((name, scenes)) = &moved_scenes {
                        host.parked.borrow_mut().forget_all();
                        let open = host.project.borrow().scene_key().map(str::to_owned);
                        let reread = match open.filter(|key| scenes.contains(key)) {
                            Some(key) => host
                                .project_invoke(
                                    "project.openScene",
                                    &json!({ "key": asterune_game_core::scene::package_key(name, &key) }),
                                )
                                .map(|_| ()),
                            None => host.reload_scene_from_disk(),
                        };
                        if let Err(error) = reread {
                            host.packages_changed();
                            return Err(TaskError::from(tr!("packages.make.moved_not_reread", problem = error)));
                        }
                    }
                    host.packages_changed();
                    let message = acted.message.clone();
                    Ok((acted, Commit::said(message)))
                }
                Err(message) => {
                    let mut sheets = host.package_sheets.borrow_mut();
                    if sheets.generation == generation {
                        sheets.working = None;
                        sheets.set(
                            Some(contract::Sheet::Failed {
                                title: failed,
                                message: message.clone(),
                            }),
                            None,
                        );
                    }
                    drop(sheets);
                    host.announce_document();
                    Err(TaskError::from(message))
                }
            },
        )?;
        Ok(match begun {
            super::tasks::Begun::Done(acted) => contract::Applied {
                task: None,
                acted: Some(acted),
            },
            super::tasks::Begun::Pending(task) => {
                let mut sheets = self.package_sheets.borrow_mut();
                if sheets.generation == generation {
                    sheets.working = Some(task);
                }
                contract::Applied {
                    task: Some(task),
                    acted: None,
                }
            }
        })
    }

    pub(super) fn package_dismiss(&self) {
        let mut sheets = self.package_sheets.borrow_mut();
        sheets.next();
        sheets.set(None, None);
        drop(sheets);
    }

    pub(super) fn packages_changed(&self) {
        let root = self.packages_root();
        asterune_studio_services::session::watch::note_own_write(&root.join(packages::LOCK_FILE));
        asterune_studio_services::session::watch::note_own_write(
            &root.join(asterune_game_core::layout::MANIFEST_FILE),
        );
        self.packages_tree.borrow_mut().invalidate();
        let _ = self.project.borrow_mut().refresh_game();
        let moved = {
            let project = self.project.borrow();
            project.package_scene().is_some_and(|open| {
                let key = project.scene_key().unwrap_or_default();
                asterune_studio_services::project::package_scene(&root, key)
                    .ok()
                    .flatten()
                    .as_ref()
                    != Some(open)
            }) && !project.is_dirty()
        };
        if moved && let Err(error) = self.reload_scene_from_disk() {
            tracing::warn!("Failed to reload package scene from disk: {error}");
        }
        self.rebaseline_disk();
        self.announce_document();
        self.push(serde_json::json!({ "kind": "scriptsChanged", "replace": [] }));
    }

    pub(super) fn package_check_updates(&self, background: bool) -> Result<Option<u64>, String> {
        let root = self.packages_root();
        let spec = self
            .task("packages.check", tr!("packages.tasks.checking"))
            .icon("box");
        let begun = self.now_or_in_background(
            background,
            spec,
            move |_: &TaskContext| -> Result<usize, TaskError> {
                let found = preview::newer_versions(&root)
                    .map_err(|error| TaskError::from(error.to_string()))?;
                remember_updates(&root, &found)?;
                Ok(found.len())
            },
            |host: &super::StudioHost, found: usize| {
                host.packages_tree.borrow_mut().invalidate();
                host.announce_document();
                let said = if found == 0 {
                    tr!("packages.messages.all_newest")
                } else {
                    tr!("packages.messages.updates_found", count = found)
                };
                Ok(((), Commit::said(said)))
            },
        )?;
        Ok(match begun {
            super::tasks::Begun::Done(()) => None,
            super::tasks::Begun::Pending(task) => Some(task),
        })
    }

    pub(super) fn package_create(
        &self,
        request: &contract::Create,
    ) -> Result<contract::Acted, String> {
        let root = self.packages_root();
        let name = parse_name(request.name.trim())?;
        let roles: Vec<Role> = request
            .roles
            .iter()
            .filter_map(|text| Role::ALL.iter().copied().find(|role| role.key() == text))
            .collect();
        let languages: Vec<Language> = request
            .languages
            .iter()
            .filter_map(|text| {
                Language::ALL
                    .iter()
                    .copied()
                    .find(|language| language.key() == text)
            })
            .collect();
        let made = packages::authoring::new_package(
            &root,
            &name,
            &request.description,
            &roles,
            &languages,
        )
        .map_err(|error| error.to_string())?;
        if roles.contains(&Role::Editor) {
            let permissions = crate::plugins::Permissions {
                document: crate::plugins::DocumentAccess::Write,
                ..Default::default()
            };
            let (_, id) = crate::plugins::scaffold::add_editor(
                &root.join(&made.folder),
                &name.name,
                &name.scope,
                &permissions,
            )?;
            let key =
                crate::plugins::store::state_key(crate::plugins::Origin::Project, &id, Some(&root));
            let mut plugins = self.plugins.borrow_mut();
            let store = plugins.hub.store();
            store.update(&key, |state| state.approved = Some(permissions.digest()));
            if let Err(error) = store.save() {
                tracing::warn!("{name}'s plugin is not approved: {error}");
            }
        }
        asterune_build::native::packages::sync_gameplay_from_lock(&root)
            .map_err(|error| error.to_string())?;
        self.packages_changed();
        Ok(contract::Acted {
            message: tr!(
                "packages.messages.made",
                name = name.to_string(),
                folder = made.folder
            ),
            report: Vec::new(),
        })
    }
}

pub(super) fn package_code(document: &crate::StudioDocument, ids: &[u64]) -> Option<Vec<String>> {
    use asterune_game_core::instance::InstanceComponent;
    let arena = document.arena();
    let root = document.root();
    let mut paths = Vec::new();
    for id in ids {
        let node = arena.get(*id)?;
        if !matches!(node.component, InstanceComponent::Script(_)) && node.class.name() != "Folder"
        {
            return None;
        }
        let mut names = vec![node.name.clone()];
        let mut cursor = node.parent;
        while let Some(current) = cursor.filter(|current| *current != root) {
            let parent = arena.get(current)?;
            names.push(parent.name.clone());
            cursor = parent.parent;
        }
        names.reverse();
        let home = names.first()?;
        if names.len() < 2
            || !["Server", "Client", "Shared"].contains(&home.as_str())
            || names[1] == asterune_game_core::game::PACKAGES_FOLDER
        {
            return None;
        }
        paths.push(names.join("/"));
    }
    paths.sort();
    let mut code: Vec<String> = Vec::new();
    for path in paths {
        if !code
            .iter()
            .any(|kept| path.starts_with(&format!("{kept}/")))
            && !code.contains(&path)
        {
            code.push(path);
        }
    }
    (!code.is_empty()).then_some(code)
}
