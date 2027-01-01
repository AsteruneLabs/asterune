use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildProgress {
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: PathBuf,
}

impl BuildProgress {
    pub fn fraction(&self) -> f64 {
        if self.bytes_total > 0 {
            self.bytes_done as f64 / self.bytes_total as f64
        } else if self.files_total > 0 {
            self.files_done as f64 / self.files_total as f64
        } else {
            0.0
        }
    }
}

pub const NEW_SCENE_KEY: &str = "main";

pub fn package_scene(root: &Path, key: &str) -> Result<Option<PackageScene>> {
    let Some((name, scene)) = asterune_game_core::scene::split_package_key(key) else {
        return Ok(None);
    };
    let resolution =
        asterune_game_core::packages::resolve_project(root).map_err(|error| anyhow!("{error}"))?;
    let package = resolution
        .packages
        .iter()
        .find(|package| package.locked.name.to_string() == name)
        .ok_or_else(|| anyhow!("{}", tr!("project.errors.package_not_used", package = name)))?;
    if !layout::scene_keys(&package.root)
        .unwrap_or_default()
        .iter()
        .any(|found| found == scene)
    {
        bail!(
            "{}",
            tr!(
                "project.errors.package_has_no_scene",
                package = name,
                scene = scene
            )
        );
    }
    Ok(Some(PackageScene {
        name: name.to_owned(),
        version: package.locked.version.to_string(),
        root: package.root.clone(),
        scene: scene.to_owned(),
        editable: matches!(
            package.locked.source,
            asterune_game_core::packages::LockedSource::Path(_)
        ),
    }))
}

fn locate(root: &Path, key: Option<&str>) -> Result<(SceneLocation, String)> {
    let manifest = game::read_manifest(root).map_err(|error| {
        anyhow!(
            "{}",
            tr!(
                "project.errors.failed_read_game_root_error",
                root = root.display().to_string(),
                error = error.to_string()
            )
        )
    })?;
    let start = manifest.start.clone();
    let key = key.unwrap_or(&start);
    if let Some(package) = package_scene(root, key)? {
        let title = super::backing::title(&manifest, key);
        return Ok((
            SceneLocation {
                key: key.to_owned(),
                manifest,
                package: Some(package),
            },
            title,
        ));
    }
    manifest.scene(key).ok_or_else(|| {
        anyhow!(
            "{}",
            tr!(
                "project.errors.place_key_not_found_root",
                key = key,
                root = root.display().to_string()
            )
        )
    })?;
    let title = super::backing::title(&manifest, key);
    Ok((
        SceneLocation {
            key: key.to_owned(),
            manifest,
            package: None,
        },
        title,
    ))
}

impl StudioProject {
    pub fn create(root: impl AsRef<Path>, name: impl Into<String>) -> Result<Self> {
        Self::create_with(root, name, application::new_project_runtime())
    }

    pub fn create_with(
        root: impl AsRef<Path>,
        name: impl Into<String>,
        runtime: asterune_build::Runtime,
    ) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        let name = name.into();
        fs::create_dir_all(&root).with_context(|| {
            tr!(
                "project.errors.failed_create_project_directory_root",
                root = root.display().to_string()
            )
        })?;
        if asterune_platform::fs::exists(root.join(MANIFEST_FILE)) {
            return Err(anyhow!(
                "{}",
                tr!(
                    "project.messages.studio_project_already_exists_root",
                    root = root.display().to_string()
                )
            ));
        }
        let app = ApplicationSettings {
            id: Some(application::new_application_id(&name)),
            ..Default::default()
        };
        layout::manifest::create_project(
            &root,
            &name,
            serde_json::to_value(&runtime)?,
            serde_json::to_value(&app)?,
            NEW_SCENE_KEY,
            "Main",
        )
        .map_err(|error| anyhow!("{error}"))?;
        Self::open_scene(&root, NEW_SCENE_KEY)
    }

    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref();
        let manifest = game::read_manifest(root).map_err(|error| {
            anyhow!(
                "{}",
                tr!(
                    "project.errors.root_not_studio_project_place_project_game",
                    root = format!("{} ({error})", root.display())
                )
            )
        })?;
        let key = manifest.start().key.clone();
        Self::open_scene(root, &key)
    }

    pub fn open_scene(root: impl AsRef<Path>, key: &str) -> Result<Self> {
        Self::open_scene_observed(root, key, None)
    }

    pub fn open_scene_observed(
        root: impl AsRef<Path>,
        key: &str,
        observer: Option<&mut dyn FnMut(&BuildProgress)>,
    ) -> Result<Self> {
        let started = asterune_platform::time::Instant::now();
        let root = root.as_ref().to_path_buf();
        let (location, title) = locate(&root, Some(key))?;
        if let Some(observer) = observer {
            observer(&BuildProgress {
                files_total: 1,
                current: root.join(layout::SCENES_DIRECTORY).join(key),
                ..Default::default()
            });
        }
        asterune_game_core::blobs::set_project_dir(Some(root.clone()));
        let (world, files, stats) = location
            .read(&root, &layout::ReadOptions::default())
            .map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        "project.errors.failed_build_place_key_error",
                        key = key.to_string(),
                        error = error.to_string()
                    )
                )
            })?;
        for warning in &files.warnings {
            tracing::warn!("{warning}");
        }
        {
            let root = root.clone();
            asterune_game_core::blobs::background(move || {
                let removed = layout::cache::prune(&root, layout::cache::cap_bytes());
                if removed > 0 {
                    tracing::info!("Removed {removed} bytes from the project cache");
                }
            });
        }
        let project_id = files.project_id.clone();
        let (document, backing) = SceneBacking::loaded(&root, location, world, files)?;
        let project = Self {
            root,
            manifest: ProjectManifest {
                name: title,
                project_id,
            },
            document,
            backing: Backing::Place(Box::new(backing)),
            written: Vec::new(),
            subtree_bytes: Default::default(),
        };
        project.refresh_astra_workspace(true);
        tracing::info!(
            "Opened scene '{key}' from {} in {:.2} s (instances: {}, files: {}, parsed: {}, cached: {})",
            project.root.display(),
            started.elapsed().as_secs_f64(),
            project.document.arena().len(),
            stats.files,
            stats.parsed,
            stats.cached
        );
        Ok(project)
    }

    pub fn pending(root: impl AsRef<Path>, key: Option<&str>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        let (location, title) = locate(&root, key)?;
        let project_id = location.manifest.project_id.clone();
        Ok(Self {
            root,
            manifest: ProjectManifest {
                name: title,
                project_id,
            },
            document: StudioDocument::blank(),
            backing: Backing::Pending(Box::new(location)),
            written: Vec::new(),
            subtree_bytes: Default::default(),
        })
    }

    pub fn is_pending(&self) -> bool {
        matches!(self.backing, Backing::Pending(_))
    }

    pub fn reload(&mut self) -> Result<()> {
        if self.is_pending() {
            bail!("{}", tr!("common.labels.place_loading_progress"));
        }
        if !matches!(self.backing, Backing::Place(_)) {
            bail!(
                "{}",
                tr!("project.messages.reloading_disk_requires_source_backed_project")
            );
        }
        if self.document.is_dirty() {
            bail!(
                "{}",
                tr!("project.messages.unsaved_changes_save_undo_before_reloading")
            );
        }
        self.reload_from_disk()
    }

    pub fn reload_renamed(&mut self, key: &str) -> Result<()> {
        if self.document.is_dirty() {
            bail!(
                "{}",
                tr!("project.messages.unsaved_changes_save_undo_before_reloading")
            );
        }
        let (location, _) = locate(&self.root, Some(key))?;
        match &mut self.backing {
            Backing::Place(backing) => backing.location = location,
            Backing::Pending(_) => bail!("{}", tr!("common.labels.place_loading_progress")),
        }
        self.reload_from_disk()
    }

    pub fn reload_from_disk(&mut self) -> Result<()> {
        self.reload_with(&layout::ReadOptions::default())
    }

    fn reload_with(&mut self, options: &layout::ReadOptions<'_>) -> Result<()> {
        let mut location = match &self.backing {
            Backing::Pending(_) => bail!("{}", tr!("common.labels.place_loading_progress")),
            Backing::Place(backing) => backing.location.clone(),
        };
        if location.package.is_some() {
            location.package = package_scene(&self.root, &location.key)?;
        }
        let (world, files, _) = location.read(&self.root, options).map_err(|error| {
            anyhow!(
                "{}",
                tr!(
                    "project.errors.failed_reload_value_error",
                    value = self.root.display().to_string(),
                    error = error.to_string()
                )
            )
        })?;
        let title = location.refresh(&self.root)?;
        let (document, backing) = SceneBacking::loaded(&self.root, location, world, files)?;
        self.document = document;
        self.backing = Backing::Place(Box::new(backing));
        if let Some(title) = title {
            self.manifest.name = title;
        }
        Ok(())
    }

    pub fn refresh_game(&mut self) -> Result<()> {
        let Some(location) = self.backing.location_mut() else {
            return Ok(());
        };
        if let Some(title) = location.refresh(&self.root)? {
            self.manifest.name = title;
        }
        super::backing::define_package_components(&self.root, &mut self.document);
        Ok(())
    }

    pub fn restore_document(
        &mut self,
        overlay: &std::collections::BTreeMap<String, Option<Vec<u8>>>,
    ) -> Result<()> {
        if self.is_pending() {
            bail!("{}", tr!("common.labels.place_loading_progress"));
        }
        let Backing::Place(backing) = &self.backing else {
            unreachable!("checked above");
        };
        let (world, recovered, _) = backing
            .location
            .read(
                &self.root,
                &layout::ReadOptions {
                    overlay: Some(overlay),
                    cache: false,
                    ..Default::default()
                },
            )
            .map_err(|error| anyhow!("{error}"))?;
        let mut document = StudioDocument::from_arena(world.data_model.instances)?;
        document.install_core_scripts();
        super::backing::define_package_components(&self.root, &mut document);
        document.set_scene_root(recovered.root_uid);
        document.mark_unsaved();
        self.document = document;
        if let Backing::Place(backing) = &mut self.backing {
            backing.saved = None;
            backing.files.root_uid = recovered.root_uid;
            backing.files.stored = recovered.stored;
            backing.files.directories = recovered.directories;
            backing.files.pending.extend(recovered.pending);
        }
        Ok(())
    }

    pub fn folder_packages(&self) -> Vec<PathBuf> {
        let lock = asterune_game_core::packages::Lock::read(&self.root)
            .ok()
            .flatten()
            .unwrap_or_default();
        lock.packages
            .iter()
            .filter_map(|package| match &package.source {
                asterune_game_core::packages::LockedSource::Path(path) => {
                    Some(self.root.join(path))
                }
                _ => None,
            })
            .filter(|path| asterune_platform::fs::is_dir(path))
            .collect()
    }

    pub fn watch_target(&self) -> Target {
        match &self.backing {
            Backing::Place(backing) => Target {
                roots: self
                    .sources()
                    .into_iter()
                    .chain(self.folder_packages())
                    .collect(),
                files: std::iter::once(self.root.join(MANIFEST_FILE))
                    .chain(
                        backing
                            .files
                            .templates
                            .values()
                            .flat_map(|template| template.files.keys())
                            .map(|path| self.root.join(path)),
                    )
                    .collect(),
            },
            Backing::Pending(_) => Default::default(),
        }
    }
}

pub(super) fn unsaved_subtrees(document: &StudioDocument) -> BTreeSet<InstanceId> {
    let arena = document.arena();
    let mut ids = BTreeSet::new();
    let beside = document.beside().into_iter().map(|(id, _)| id);
    for top in document.core_defaults().into_iter().chain(beside) {
        ids.insert(top);
        ids.extend(arena.descendants(top));
    }
    ids
}
