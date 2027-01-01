use super::*;

pub(super) enum Backing {
    Place(Box<SceneBacking>),
    Pending(Box<SceneLocation>),
}

#[derive(Clone)]
pub(super) struct SceneLocation {
    pub(super) key: String,
    pub(super) manifest: GameManifest,
    pub(super) package: Option<PackageScene>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageScene {
    /// `@scope/name`.
    pub name: String,
    pub version: String,
    pub root: PathBuf,
    pub scene: String,
    pub editable: bool,
}

impl SceneLocation {
    pub(super) fn files_root<'a>(&'a self, project: &'a Path) -> &'a Path {
        self.package
            .as_ref()
            .map_or(project, |package| package.root.as_path())
    }

    pub(super) fn read(
        &self,
        project: &Path,
        options: &layout::ReadOptions<'_>,
    ) -> std::result::Result<
        (
            asterune_game_core::World,
            layout::SceneFiles,
            layout::ReadStats,
        ),
        layout::LayoutError,
    > {
        match &self.package {
            Some(package) => {
                let folders: std::collections::BTreeMap<String, PathBuf> =
                    asterune_game_core::packages::project_folders(project)
                        .into_iter()
                        .collect();
                let options = layout::ReadOptions {
                    blobs: options.blobs,
                    overlay: options.overlay,
                    cache: false,
                    context: options.context,
                    strict: options.strict,
                    packages: Some(options.packages.unwrap_or(&folders)),
                };
                layout::read_package_scene_world(
                    &package.root,
                    &package.name,
                    &package.scene,
                    &options,
                )
            }
            None => layout::read_scene_world_with(project, &self.key, options),
        }
    }
}

impl SceneLocation {
    pub(super) fn refresh(&mut self, root: &Path) -> Result<Option<String>> {
        let manifest = game::read_manifest(root).map_err(|error| {
            anyhow!(
                "{}",
                tr!(
                    "project.errors.failed_read_game_value_error",
                    value = root.display().to_string(),
                    error = error.to_string()
                )
            )
        })?;
        let title = Some(title(&manifest, &self.key));
        self.manifest = manifest;
        Ok(title)
    }
}

pub(super) fn title(manifest: &GameManifest, key: &str) -> String {
    if let Some((package, scene)) = asterune_game_core::scene::split_package_key(key) {
        return format!("{scene} — {package}");
    }
    match manifest.scene(key) {
        Some(scene) if manifest.scenes.len() > 1 => format!("{} — {}", manifest.name, scene.title),
        _ => manifest.name.clone(),
    }
}

impl Backing {
    pub(super) fn location(&self) -> Option<&SceneLocation> {
        match self {
            Self::Place(backing) => Some(&backing.location),
            Self::Pending(location) => Some(location),
        }
    }

    pub(super) fn location_mut(&mut self) -> Option<&mut SceneLocation> {
        match self {
            Self::Place(backing) => Some(&mut backing.location),
            Self::Pending(location) => Some(location),
        }
    }
}

pub(super) struct SceneBacking {
    pub(super) location: SceneLocation,
    pub(super) files: SceneFiles,
    pub(super) saved: Option<std::sync::Arc<InstanceArena>>,
    pub(super) scopes: std::collections::HashMap<InstanceId, layout::Scope>,
    pub(super) shared_known: BTreeSet<String>,
}

impl SceneBacking {
    pub(super) fn loaded(
        root: &std::path::Path,
        location: SceneLocation,
        world: asterune_game_core::World,
        files: SceneFiles,
    ) -> Result<(StudioDocument, Self)> {
        let mut document = StudioDocument::from_arena(world.data_model.instances)?;
        document.install_core_scripts();
        define_package_components(root, &mut document);
        document.set_scene_root(files.root_uid);
        if let Some(package) = location
            .package
            .as_ref()
            .filter(|package| !package.editable)
        {
            document.lock(Some(tr!(
                "project.messages.package_scene_read_only",
                package = package.name.clone()
            )));
        }
        let saved = Some(std::sync::Arc::new(document.arena().share()));
        let shared_known = super::shared::content_of(document.arena(), document.root())
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        Ok((
            document,
            Self {
                location,
                files,
                saved,
                scopes: Default::default(),
                shared_known,
            },
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceScene {
    pub root: PathBuf,
    pub package: Option<String>,
    pub key: String,
    pub named: String,
    pub editable: bool,
}

impl StudioProject {
    pub fn source_scene(&self, named: &str) -> Result<SourceScene> {
        if let Some(package) = package_scene(&self.root, named)? {
            return Ok(SourceScene {
                root: package.root,
                package: Some(package.name),
                key: package.scene,
                named: named.to_owned(),
                editable: package.editable,
            });
        }
        Ok(match self.package_scene() {
            Some(owner) => SourceScene {
                root: owner.root.clone(),
                package: Some(owner.name.clone()),
                key: named.to_owned(),
                named: named.to_owned(),
                editable: owner.editable,
            },
            None => SourceScene {
                root: self.root.clone(),
                package: None,
                key: named.to_owned(),
                named: named.to_owned(),
                editable: true,
            },
        })
    }
}

impl SourceScene {
    pub fn writable(&self) -> Result<()> {
        match &self.package {
            Some(package) if !self.editable => bail!(
                "{}",
                tr!(
                    "project.messages.package_scene_read_only",
                    package = package
                )
            ),
            _ => Ok(()),
        }
    }

    fn options<'a>(
        folders: &'a std::collections::BTreeMap<String, PathBuf>,
    ) -> layout::ReadOptions<'a> {
        layout::ReadOptions {
            cache: false,
            packages: Some(folders),
            ..layout::ReadOptions::default()
        }
    }

    pub fn read(&self, project: &Path) -> Result<(asterune_game_core::World, SceneFiles)> {
        let read = match &self.package {
            Some(package) => {
                let folders = asterune_game_core::packages::project_folders(project)
                    .into_iter()
                    .collect();
                layout::read_package_scene_world(
                    &self.root,
                    package,
                    &self.key,
                    &Self::options(&folders),
                )
            }
            None => layout::read_scene_world_with(
                &self.root,
                &self.key,
                &layout::ReadOptions::default(),
            ),
        };
        read.map(|(world, files, _)| (world, files))
            .map_err(|error| anyhow!("{error}"))
    }

    pub fn template(
        &self,
        project: &Path,
    ) -> Result<std::sync::Arc<asterune_game_core::scene::SceneTemplate>> {
        let read = match &self.package {
            Some(package) if self.named != self.key => {
                layout::read_package_scene(&self.root, package, &self.key)
            }
            Some(package) => {
                let folders = asterune_game_core::packages::project_folders(project)
                    .into_iter()
                    .collect();
                layout::read_package_scene_template(
                    &self.root,
                    package,
                    &self.key,
                    &Self::options(&folders),
                )
            }
            None => {
                layout::read_scene_template(&self.root, &self.key, &layout::ReadOptions::default())
            }
        };
        read.map_err(|error| anyhow!("{error}"))
    }
}

impl SourceScene {
    pub fn read_with_content(
        &self,
        project: &Path,
        arena: &InstanceArena,
        id: InstanceId,
        own: bool,
    ) -> Result<(asterune_game_core::World, SceneFiles)> {
        let instance_uid = arena
            .unique_id(id)
            .ok_or_else(|| anyhow!("the instance has no id"))?;
        let (mut world, files) = self.read(project)?;
        let key = &self.named;
        let world_node = world
            .instances()
            .iter()
            .find(|node| node.class == ClassId::World && node.parent.is_some())
            .map(|node| node.id)
            .ok_or_else(|| anyhow!("scene '{key}' has no World"))?;
        let flat =
            world.instances().unique_id(world_node) != Some(layout::world_uid(&files.project_id));
        let source_root = if flat {
            world_node
        } else {
            game::scene_root_in(world.instances(), &self.key)
                .ok_or_else(|| anyhow!("scene '{key}' has no root"))?
        };
        let target = world.instances_mut();
        if own {
            take_root_own(target, source_root, arena, id).map_err(|error| anyhow!("{error:?}"))?;
        }
        for child in target.children(source_root) {
            if !(flat && asterune_game_core::scene::flat::is_worlds_own(target, child)) {
                let _ = target.destroy(child);
            }
        }
        for child in arena.children(id) {
            let made = target
                .graft_subtree_keeping_identity(arena, child, source_root)
                .map_err(|error| anyhow!("{error:?}"))?;
            let mut ids = vec![made];
            ids.extend(target.descendants(made));
            for node in ids {
                if let Some(uid) = target.unique_id(node) {
                    let _ = target.set_unique_id(
                        node,
                        Some(asterune_game_core::scene::source_id(instance_uid, uid)),
                    );
                }
            }
        }
        Ok((world, files))
    }

    pub fn overlay_with_content(
        &self,
        project: &Path,
        arena: &InstanceArena,
        id: InstanceId,
    ) -> Result<layout::Overlay> {
        let (world, files) = self.read_with_content(project, arena, id, true)?;
        let plan = layout::plan_save(
            &self.root,
            &files,
            world.instances(),
            layout::Changes::All,
            &layout::SaveOptions::default(),
        )
        .map_err(|error| anyhow!("{error}"))?;
        let store = asterune_game_core::blobs::BlobStore::of_project(&self.root);
        for (kind, hash, bytes) in &plan.blobs {
            store
                .write_hashed(*kind, *hash, bytes)
                .map_err(|error| anyhow!("{error}"))?;
        }
        let prefix = self
            .package
            .as_deref()
            .map_or_else(String::new, layout::package_overlay_prefix);
        let mut overlay = layout::Overlay::new();
        for (from, to) in &plan.moves {
            if let Ok(bytes) = fs::read(self.root.join(from)) {
                overlay.insert(format!("{prefix}{to}"), Some(bytes));
            }
            overlay.insert(format!("{prefix}{from}"), None);
        }
        for path in &plan.deletes {
            overlay.insert(format!("{prefix}{path}"), None);
        }
        for (path, bytes) in plan.writes {
            overlay.insert(format!("{prefix}{path}"), Some(bytes));
        }
        Ok(overlay)
    }
}

fn take_root_own(
    arena: &mut InstanceArena,
    source_root: InstanceId,
    from: &InstanceArena,
    root: InstanceId,
) -> Result<(), asterune_game_core::instance::ArenaError> {
    use asterune_game_core::instance::ArenaError;
    use asterune_game_core::reflection::Variant;
    let theirs = from.get(root).ok_or(ArenaError::Missing)?;
    let mine = arena.get(source_root).ok_or(ArenaError::Missing)?;
    if mine.class == theirs.class {
        let (name, link) = (mine.name.clone(), mine.scene.clone());
        let pose = arena.world_pose(source_root);
        arena.take_node_from(source_root, from, root)?;
        arena.set_name(source_root, name)?;
        if let Some(node) = arena.get_mut(source_root) {
            node.scene = link;
        }
        if let Some(pose) = pose {
            arena.set_world_frame(source_root, pose);
        }
        return Ok(());
    }
    let (attributes, tags) = (theirs.attributes.clone(), theirs.tags.clone());
    let (old_attributes, old_tags) = (mine.attributes.clone(), mine.tags.clone());
    for name in old_attributes
        .keys()
        .filter(|name| !attributes.contains_key(*name))
    {
        arena.set_attribute(source_root, name, Variant::Nil)?;
    }
    for (name, value) in attributes {
        arena.set_attribute(source_root, &name, value)?;
    }
    for tag in old_tags.difference(&tags) {
        arena.remove_tag(source_root, tag)?;
    }
    for tag in tags.difference(&old_tags) {
        arena.add_tag(source_root, tag)?;
    }
    Ok(())
}

pub(super) fn define_package_components(root: &std::path::Path, document: &mut StudioDocument) {
    match asterune_game_core::packages::component_definitions(root) {
        Ok(definitions) => {
            for problem in document.define_package_components(definitions) {
                tracing::warn!("{problem}");
            }
        }
        Err(error) => tracing::warn!("Failed to read package components: {error}"),
    }
}
