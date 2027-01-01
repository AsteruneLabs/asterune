use std::collections::BTreeSet;
use std::path::Path;

use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};
use crate::layout::{self, LayoutError};
use crate::serialize;
use crate::serialize::{load_astx, save_astx};
use crate::session::PlaceDescriptor;
use crate::world::World;

pub use crate::layout::{GAME_ROOTS, MANIFEST_FILE, SCENE_FILE, SCENES_DIRECTORY};

const BUNDLE_MAGIC: &[u8; 8] = b"ASTGAME\x01";
pub const BUNDLE_VERSION: u32 = 5;
pub const BUNDLE_VERSIONS_READ: &[u32] = &[5];
const MAX_BUNDLE_BYTES: usize = 512 * 1024 * 1024;

#[derive(Debug)]
pub enum GameError {
    Layout(String),
    Manifest(String),
    Bundle(String),
    Scene(String, LayoutError),
}

impl From<LayoutError> for GameError {
    fn from(error: LayoutError) -> Self {
        match error {
            LayoutError::Manifest(message) => Self::Manifest(message),
            other => Self::Layout(other.to_string()),
        }
    }
}

impl std::fmt::Display for GameError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Layout(message) | Self::Manifest(message) | Self::Bundle(message) => {
                write!(formatter, "{message}")
            }
            Self::Scene(key, error) => {
                write!(formatter, "scene '{key}': {error}")
            }
        }
    }
}

impl std::error::Error for GameError {}

type Result<T> = std::result::Result<T, GameError>;

pub fn derive_place_id(project_id: &str, key: &str) -> i64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in project_id
        .bytes()
        .chain(b"/".iter().copied())
        .chain(key.bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    ((hash & 0x0000_ffff_ffff_ffff) | 0x0001_0000_0000_0000) as i64
}

pub fn new_project_id() -> String {
    use sha2::Digest;
    let mut seed = sha2::Sha256::new();
    seed.update(
        asterune_platform::time::SystemTime::now()
            .duration_since(asterune_platform::time::UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or_default()
            .to_le_bytes(),
    );
    seed.update(asterune_platform::process_id().to_le_bytes());
    let unique = Box::new(0u8);
    seed.update((std::ptr::from_ref(&*unique) as usize).to_le_bytes());
    let bytes = seed.finalize();
    let mut id = [0u8; 16];
    id.copy_from_slice(&bytes[..16]);
    id[6] = (id[6] & 0x0f) | 0x40;
    id[8] = (id[8] & 0x3f) | 0x80;
    let hex: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

pub fn is_project_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn name_from_key(key: &str) -> String {
    key.split('-')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut characters = word.chars();
            match characters.next() {
                Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn reject_unknown_keys(value: &serde_json::Value, known: &[&str], what: &str) -> Result<()> {
    let Some(object) = value.as_object() else {
        return Err(GameError::Manifest(format!("{what} is not a JSON object")));
    };
    for key in object.keys() {
        if !known.contains(&key.as_str()) {
            return Err(GameError::Manifest(format!(
                "{what}: unknown key \"{key}\" (expected {})",
                known.join(", ")
            )));
        }
    }
    Ok(())
}

fn string_field(value: &serde_json::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneEntry {
    pub key: String,
    pub id: i64,
    pub title: String,
    pub summary: String,
    pub tags: Vec<String>,
    pub meta: serde_json::Value,
    pub features: Option<Vec<String>>,
    pub root_class: String,
}

impl SceneEntry {
    pub fn descriptor(&self) -> PlaceDescriptor {
        PlaceDescriptor {
            key: self.key.clone(),
            place_id: self.id,
            name: self.title.clone(),
            summary: self.summary.clone(),
            tags: self.tags.clone(),
            meta: self.meta.clone(),
        }
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|own| own == tag)
    }

    pub fn is_prefab(&self) -> bool {
        self.root_class != "Folder"
    }

    pub fn read(root: &Path, key: &str, project_id: &str) -> Result<Self> {
        let base = root.join(SCENES_DIRECTORY).join(key);
        let file = if asterune_platform::fs::is_file(base.join(SCENE_FILE)) {
            base.join(SCENE_FILE)
        } else {
            base.with_file_name(format!(
                "{}.json",
                base.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
            ))
        };
        let text = asterune_platform::fs::read_to_string(&file).map_err(|error| {
            GameError::Manifest(format!("failed to read {}: {error}", file.display()))
        })?;
        let json = crate::serialize::json::parse_members(&text, &["class", "about"]).map_err(
            |problem| {
                GameError::Manifest(format!(
                    "{}: line {}: {}",
                    file.display(),
                    problem.line,
                    problem.message
                ))
            },
        )?;
        let what = file.display().to_string();
        let about = match json.get("about") {
            None => serde_json::Value::Object(serde_json::Map::new()),
            Some(about) => serde_json::from_str(&about.to_compact())
                .map_err(|error| GameError::Manifest(format!("{what}: {error}")))?,
        };
        reject_unknown_keys(
            &about,
            &["title", "summary", "tags", "meta", "features"],
            &format!("{what}: \"about\""),
        )?;
        let features = match about.get("features") {
            None => None,
            Some(list) => Some(feature_list(Some(list), &format!("{what}: \"features\""))?),
        };
        let mut tags = Vec::new();
        match about.get("tags") {
            None => {}
            Some(serde_json::Value::Array(entries)) => {
                for entry in entries {
                    let Some(tag) = entry.as_str().filter(|tag| !tag.is_empty()) else {
                        return Err(GameError::Manifest(format!(
                            "{what}: every entry of \"tags\" is a non-empty string"
                        )));
                    };
                    tags.push(tag.to_owned());
                }
            }
            Some(_) => {
                return Err(GameError::Manifest(format!(
                    "{what}: \"tags\" is an array of strings"
                )));
            }
        }
        let meta = match about.get("meta") {
            None => serde_json::Value::Object(serde_json::Map::new()),
            Some(meta @ serde_json::Value::Object(_)) => meta.clone(),
            Some(_) => {
                return Err(GameError::Manifest(format!(
                    "{what}: \"meta\" must be a JSON object"
                )));
            }
        };
        let title = string_field(&about, "title");
        Ok(Self {
            title: if title.is_empty() {
                name_from_key(crate::scene::root_name(key))
            } else {
                title
            },
            key: key.to_owned(),
            id: derive_place_id(project_id, key),
            summary: string_field(&about, "summary"),
            tags,
            meta,
            features,
            root_class: json
                .get("class")
                .and_then(|class| class.as_str())
                .unwrap_or("Folder")
                .to_owned(),
        })
    }
}

pub(crate) fn feature_list(json: Option<&serde_json::Value>, at: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for entry in json
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let text = entry.as_str().unwrap_or_default();
        let well_formed =
            crate::scene::split_package_key(text).is_some_and(|(package, feature)| {
                crate::packages::PackageName::parse(package).is_ok()
                    && crate::packages::manifest::is_feature_name(feature)
            });
        if !well_formed {
            return Err(GameError::Manifest(format!(
                "{at}: '{text}' is not a feature: @scope/name:feature"
            )));
        }
        out.push(text.to_owned());
    }
    if json.is_some_and(|json| !json.is_array()) {
        return Err(GameError::Manifest(format!("{at} is a list of features")));
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameManifest {
    pub name: String,
    pub description: String,
    pub project_id: String,
    pub start: String,
    pub scenes: Vec<SceneEntry>,
    pub features: Vec<String>,
}

impl GameManifest {
    pub fn descriptors(&self) -> Vec<PlaceDescriptor> {
        self.scenes.iter().map(SceneEntry::descriptor).collect()
    }

    pub fn scene(&self, key: &str) -> Option<&SceneEntry> {
        self.scenes.iter().find(|scene| scene.key == key)
    }

    pub fn start(&self) -> &SceneEntry {
        self.scene(&self.start)
            .expect("the start scene is validated when the manifest is read")
    }
}

pub fn is_game_project(root: &Path) -> bool {
    layout::manifest::is_project(root)
}

pub fn read_manifest(root: &Path) -> Result<GameManifest> {
    Ok(layout::read_manifest(root)?)
}

pub fn build_scene_world(root: &Path, key: &str) -> Result<World> {
    let (mut world, files) = layout::read_scene_world(root, key)
        .map_err(|error| GameError::Scene(key.to_owned(), error))?;
    layout::rooted(world.instances_mut(), &files.project_id, key);
    Ok(world)
}

pub fn game_scripts(root: &Path) -> Result<Vec<(String, String)>> {
    let manifest = read_manifest(root)?;
    let mut found = layout::read_scope_scripts(root, &layout::Scope::Game)?;
    for scene in &manifest.scenes {
        for (path, source) in
            layout::read_scope_scripts(root, &layout::Scope::Scene(scene.key.clone()))?
        {
            found.push((format!("{SCENES_DIRECTORY}/{}/{path}", scene.key), source));
        }
    }
    Ok(found)
}

#[derive(Clone, Debug)]
pub struct BundleScene {
    pub entry: SceneEntry,
    pub astx: std::sync::Arc<[u8]>,
    pub source: Option<std::path::PathBuf>,
    pub overlay: Option<std::sync::Arc<layout::Overlay>>,
}

impl BundleScene {
    pub fn packed(entry: SceneEntry, astx: Vec<u8>) -> Self {
        Self {
            entry,
            astx: astx.into(),
            source: None,
            overlay: None,
        }
    }

    pub fn from_source(entry: SceneEntry, root: std::path::PathBuf) -> Self {
        Self {
            entry,
            astx: std::sync::Arc::default(),
            source: Some(root),
            overlay: None,
        }
    }

    pub fn from_source_with(
        entry: SceneEntry,
        root: std::path::PathBuf,
        overlay: std::sync::Arc<layout::Overlay>,
    ) -> Self {
        Self {
            overlay: (!overlay.is_empty()).then_some(overlay),
            ..Self::from_source(entry, root)
        }
    }

    pub fn bytes(&self) -> Result<std::sync::Arc<[u8]>> {
        let Some(root) = &self.source else {
            return Ok(self.astx.clone());
        };
        if crate::blobs::project_dir().is_none() {
            crate::blobs::set_project_dir(Some(root.clone()));
        }
        let world = match &self.overlay {
            None => build_scene_world(root, &self.entry.key)?,
            Some(overlay) => {
                layout::read_scene_world_with(
                    root,
                    &self.entry.key,
                    &layout::ReadOptions {
                        overlay: Some(overlay),
                        ..layout::ReadOptions::default()
                    },
                )
                .map_err(|error| GameError::Scene(self.entry.key.clone(), error))?
                .0
            }
        };
        serialize::save_astx_local(world.instances(), &[])
            .map(std::sync::Arc::from)
            .map_err(|error| {
                GameError::Layout(format!(
                    "scene '{}' would not serialize: {error}",
                    self.entry.key
                ))
            })
    }
}

#[derive(Clone, Debug)]
pub struct GameBundle {
    pub manifest: GameManifest,
    pub scenes: Vec<BundleScene>,
    pub additive: Vec<String>,
    pub settings: crate::project_settings::SettingsLayers,
    pub packages: Vec<BundlePackage>,
    pub input: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BundlePackage {
    /// `@scope/name`.
    pub name: String,
    pub version: String,
    pub permissions: Vec<String>,
    pub settings: serde_json::Value,
    pub astx: Vec<u8>,
    pub features: Vec<BundleFeature>,
    pub native: Vec<(String, String)>,
    pub off: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BundleFeature {
    pub name: String,
    pub ui: Vec<String>,
    pub slots: Vec<String>,
    pub astx: Vec<u8>,
}

pub use asterune_astra_project::package::PACKAGES_FOLDER;

pub fn add_packages(bundle: &mut GameBundle, root: &Path) -> Result<()> {
    add_packages_with(bundle, root, None)
}

pub fn add_packages_with(
    bundle: &mut GameBundle,
    root: &Path,
    overlay: Option<&layout::Overlay>,
) -> Result<()> {
    let resolution = crate::packages::resolve_project(root)
        .map_err(|error| GameError::Layout(error.to_string()))?;
    let requirements = crate::packages::project_requirements(root)
        .map_err(|error| GameError::Layout(error.to_string()))?;
    let input = crate::input_actions::InputAssets::sources(root, &resolution.folders());
    crate::input_actions::InputAssets::from_sources(&input).map_err(GameError::Layout)?;
    bundle.input = input;
    for package in &resolution.packages {
        let name = package.manifest.name.to_string();
        let off = requirements
            .get(&package.manifest.name)
            .map(|dependency| dependency.off.clone())
            .unwrap_or_default();
        let (code, values) = bundle_package_with(&package.root, &package.manifest, off, overlay)?;
        bundle.settings.packages.push((name.clone(), values));
        if asterune_platform::fs::is_dir(package.root.join(crate::scene::SCENES_DIRECTORY)) {
            for inner in layout::scene_keys(&package.root)? {
                let key = format!("{name}:{inner}");
                let template = layout::read_scene_template(
                    root,
                    &key,
                    &layout::ReadOptions {
                        overlay,
                        cache: overlay.is_none(),
                        ..Default::default()
                    },
                )?;
                let mut scene_world = World::new();
                let world_root = scene_world.world_root_id();
                scene_world
                    .instances_mut()
                    .graft_subtree_keeping_identity(&template.arena, template.root, world_root)
                    .map_err(|error| GameError::Layout(format!("scene '{key}': {error:?}")))?;
                let astx = save_astx(scene_world.instances()).map_err(|error| {
                    GameError::Layout(format!("scene '{key}' would not serialize: {error}"))
                })?;
                bundle.scenes.push(BundleScene::packed(
                    SceneEntry {
                        id: derive_place_id(&bundle.manifest.project_id, &key),
                        title: if template.about.title.is_empty() {
                            name_from_key(crate::scene::root_name(&key))
                        } else {
                            template.about.title.clone()
                        },
                        summary: template.about.summary.clone(),
                        tags: template.about.tags.clone(),
                        features: template.about.features.clone(),
                        root_class: template
                            .arena
                            .get(template.root)
                            .map(|root| root.class.name().to_owned())
                            .unwrap_or_default(),
                        meta: if template.about.meta.is_object() {
                            template.about.meta.clone()
                        } else {
                            serde_json::Value::Object(Default::default())
                        },
                        key,
                    },
                    astx,
                ));
            }
        }
        bundle.packages.push(code);
    }
    bundle.manifest.scenes = bundle
        .scenes
        .iter()
        .map(|scene| scene.entry.clone())
        .collect();
    Ok(())
}

pub fn bundle_package(
    root: &Path,
    manifest: &crate::packages::PackageManifest,
    off: Vec<String>,
) -> Result<(BundlePackage, crate::project_settings::Values)> {
    bundle_package_with(root, manifest, off, None)
}

fn bundle_package_with(
    root: &Path,
    manifest: &crate::packages::PackageManifest,
    off: Vec<String>,
    overlay: Option<&layout::Overlay>,
) -> Result<(BundlePackage, crate::project_settings::Values)> {
    let name = manifest.name.to_string();
    let world = layout::read_package_world_with(root, &name, overlay)?;
    let astx = save_astx(world.instances()).map_err(|error| {
        GameError::Layout(format!("package {name} would not serialize: {error}"))
    })?;
    let settings_path = root.join(crate::project_settings::SETTINGS_FILE);
    let (values, problems) = match asterune_platform::fs::read_to_string(&settings_path) {
        Ok(text) => crate::project_settings::SettingsLayers::package_layer_from_json(&text),
        Err(_) => Default::default(),
    };
    if let Some(problem) = problems.first() {
        return Err(GameError::Layout(format!(
            "package {name}: {}: {} {}",
            crate::project_settings::SETTINGS_FILE,
            problem.at,
            problem.reason
        )));
    }
    let settings = crate::project_settings::SettingsLayers::layer_json(&values);
    let mut features = Vec::new();
    for (feature, spec) in &manifest.features {
        let id = crate::packages::manifest::feature_id(&manifest.name, feature);
        let dir = root.join("features").join(feature);
        let content = if asterune_platform::fs::is_dir(&dir) {
            layout::read_package_world(&dir, &id)?
        } else {
            World::new()
        };
        features.push(BundleFeature {
            name: feature.clone(),
            ui: spec.ui.clone(),
            slots: spec.slots.clone(),
            astx: save_astx(content.instances()).map_err(|error| {
                GameError::Layout(format!("feature {id} would not serialize: {error}"))
            })?,
        });
    }
    let package = BundlePackage {
        features,
        native: manifest
            .native
            .iter()
            .map(|(path, id)| (path.clone(), id.clone()))
            .collect(),
        off,
        name,
        version: manifest.version.to_string(),
        permissions: manifest
            .permissions
            .iter()
            .map(|permission| permission.key().to_owned())
            .collect(),
        settings,
        astx,
    };
    Ok((package, values))
}

pub fn bundled_package(name: &str, off: &[&str]) -> Result<BundlePackage> {
    let parsed = crate::packages::PackageName::parse(name)
        .map_err(|error| GameError::Layout(error.to_string()))?;
    let root = crate::packages::store::bundled_dir(&parsed);
    let manifest = crate::packages::PackageManifest::read(&root)
        .map_err(|error| GameError::Layout(error.to_string()))?;
    Ok(bundle_package(
        &root,
        &manifest,
        off.iter().map(|path| (*path).to_owned()).collect(),
    )?
    .0)
}

pub fn mount_project_packages(world: &mut World, root: &Path) -> Result<()> {
    let mut bundle = GameBundle {
        manifest: read_manifest(root)?,
        scenes: Vec::new(),
        additive: Vec::new(),
        settings: Default::default(),
        packages: Vec::new(),
        input: Vec::new(),
    };
    add_packages(&mut bundle, root)?;
    mount_packages(world, &bundle.packages);
    Ok(())
}

pub fn mount_packages(world: &mut World, packages: &[BundlePackage]) {
    let mut natives_out = std::collections::BTreeSet::new();
    for package in packages {
        let Some((scope, name)) = package.name.split_once('/') else {
            continue;
        };
        let pieces = PackagePieces::new(world, package, scope, name);
        natives_out.extend(pieces.natives_out.iter().cloned());
        for copy in pieces.copies_turned_off(world) {
            let _ = world.instances_mut().destroy(copy);
        }
        let arena = match load_astx(&package.astx) {
            Ok(arena) => arena,
            Err(error) => {
                tracing::warn!(package = %package.name, ?error, "a package's code did not load");
                continue;
            }
        };
        let Some(data_model) = arena
            .iter()
            .find(|node| node.parent.is_none())
            .map(|node| node.id)
        else {
            continue;
        };
        for service in arena.children(data_model) {
            let Some(node) = arena.get(service) else {
                continue;
            };
            if !layout::GAME_ROOTS.contains(&node.name.as_str())
                || arena.children(service).is_empty()
            {
                continue;
            }
            let Some(target) = world.data_model.get_service(node.class) else {
                continue;
            };
            let folders = child_folder(world, target, PACKAGES_FOLDER);
            let scope_folder = child_folder(world, folders, scope);
            let home = child_folder(world, scope_folder, name);
            let skip = |path: &str| !pieces.mounts(path);
            merge_into(
                world,
                &arena,
                service,
                home,
                &package.name,
                &node.name,
                &skip,
            );
        }
    }
    world.set_package_permissions(permissions(packages));
    world.set_natives_left_out(natives_out.iter());
}

fn permissions(packages: &[BundlePackage]) -> std::collections::HashMap<String, Vec<String>> {
    packages
        .iter()
        .map(|package| (package.name.clone(), package.permissions.clone()))
        .collect()
}

struct PackagePieces<'a> {
    package: &'a BundlePackage,
    scope: &'a str,
    name: &'a str,
    natives_out: std::collections::BTreeSet<String>,
}

pub fn piece_covers(piece: &str, path: &str) -> bool {
    path == piece
        || path
            .strip_prefix(piece)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub fn project_copy(world: &World, scope: &str, name: &str, path: &str) -> Option<InstanceId> {
    let mut parts = path.split('/');
    let root = ClassId::from_name(parts.next()?)?;
    let arena = world.instances();
    let mut at = world.data_model.get_service(root)?;
    for part in [PACKAGES_FOLDER, scope, name].into_iter().chain(parts) {
        at = arena.find_first_child(at, part, false)?;
    }
    Some(at)
}

impl<'a> PackagePieces<'a> {
    fn new(world: &World, package: &'a BundlePackage, scope: &'a str, name: &'a str) -> Self {
        let mut pieces = Self {
            package,
            scope,
            name,
            natives_out: Default::default(),
        };
        for (path, native) in &package.native {
            if pieces.turned_off(path) || project_copy(world, scope, name, path).is_some() {
                pieces.natives_out.insert(native.clone());
            }
        }
        pieces
    }

    fn turned_off(&self, path: &str) -> bool {
        let off = |piece: &str| self.package.off.iter().any(|off| piece_covers(off, piece));
        off(path)
            || self.package.native.iter().any(|(piece, native)| {
                piece_covers(piece, path)
                    && self
                        .package
                        .native
                        .iter()
                        .any(|(other, same)| same == native && off(other))
            })
    }

    fn mounts(&self, path: &str) -> bool {
        if self.turned_off(path) {
            return false;
        }
        !self
            .package
            .native
            .iter()
            .any(|(piece, native)| piece_covers(piece, path) && !self.natives_out.contains(native))
    }

    fn copies_turned_off(&self, world: &World) -> Vec<InstanceId> {
        self.package
            .off
            .iter()
            .filter_map(|off| project_copy(world, self.scope, self.name, off))
            .collect()
    }
}

pub(crate) fn merge_into(
    world: &mut World,
    arena: &InstanceArena,
    from: InstanceId,
    into: InstanceId,
    owner: &str,
    at: &str,
    skip: &dyn Fn(&str) -> bool,
) {
    let aside = world.instances_mut().allocate(
        ClassId::Folder,
        "Aside",
        crate::instance::InstanceComponent::None,
    );
    match world.instances_mut().graft_subtree(arena, from, aside) {
        Ok(copy) => move_into(world, copy, into, at, skip),
        Err(error) => tracing::warn!(%owner, ?error, "a package's code did not mount"),
    }
    let _ = world.instances_mut().destroy(aside);
}

fn move_into(
    world: &mut World,
    from: InstanceId,
    into: InstanceId,
    at: &str,
    skip: &dyn Fn(&str) -> bool,
) {
    for child in world.instances().children(from) {
        let Some((name, class)) = world
            .instances()
            .get(child)
            .map(|node| (node.name.clone(), node.class))
        else {
            continue;
        };
        let path = format!("{at}/{name}");
        if skip(&path) {
            continue;
        }
        let existing = world.instances().find_first_child(into, &name, false);
        let existing_folder = existing.filter(|id| {
            world
                .instances()
                .get(*id)
                .is_some_and(|mine| mine.class == ClassId::Folder)
        });
        match (existing, existing_folder) {
            (Some(_), Some(folder)) if class == ClassId::Folder => {
                move_into(world, child, folder, &path, skip)
            }
            (Some(_), Some(folder)) => {
                let _ = world.instances_mut().set_parent(child, Some(into));
                prune_skipped(world, child, &path, skip);
                overlay_copies(world, folder, child);
            }
            (Some(mine), None) => move_into(world, child, mine, &path, skip),
            (None, _) => {
                let _ = world.instances_mut().set_parent(child, Some(into));
                prune_skipped(world, child, &path, skip);
            }
        }
    }
}

fn prune_skipped(world: &mut World, mounted: InstanceId, path: &str, skip: &dyn Fn(&str) -> bool) {
    for child in world.instances().children(mounted) {
        let Some(name) = world.instances().get(child).map(|node| node.name.clone()) else {
            continue;
        };
        let inner = format!("{path}/{name}");
        if skip(&inner) {
            let _ = world.instances_mut().destroy(child);
        } else {
            prune_skipped(world, child, &inner, skip);
        }
    }
}

fn overlay_copies(world: &mut World, folder: InstanceId, mounted: InstanceId) {
    for copy in world.instances().children(folder) {
        let Some((name, class)) = world
            .instances()
            .get(copy)
            .map(|node| (node.name.clone(), node.class))
        else {
            continue;
        };
        match world.instances().find_first_child(mounted, &name, false) {
            Some(own) if class == ClassId::Folder => overlay_copies(world, copy, own),
            Some(own) => {
                let _ = world.instances_mut().destroy(own);
                let _ = world.instances_mut().set_parent(copy, Some(mounted));
            }
            None => {
                let _ = world.instances_mut().set_parent(copy, Some(mounted));
            }
        }
    }
    let _ = world.instances_mut().destroy(folder);
}

fn child_folder(world: &mut World, parent: InstanceId, name: &str) -> InstanceId {
    if let Some(found) = world.instances().find_first_child(parent, name, false) {
        return found;
    }
    let id = world.instances_mut().allocate(
        ClassId::Folder,
        name,
        crate::instance::InstanceComponent::None,
    );
    let _ = world.instances_mut().set_parent(id, Some(parent));
    id
}

impl GameBundle {
    pub fn scene(&self, id: i64) -> Option<&BundleScene> {
        self.scenes.iter().find(|scene| scene.entry.id == id)
    }

    pub fn by_key(&self, key: &str) -> Option<&BundleScene> {
        self.scenes.iter().find(|scene| scene.entry.key == key)
    }

    pub fn start(&self) -> &BundleScene {
        self.by_key(&self.manifest.start)
            .expect("the start scene is validated when the bundle is read")
    }
}

pub struct BundleScenes {
    scenes: Vec<BundleScene>,
}

impl BundleScenes {
    pub fn new(bundle: &GameBundle) -> Self {
        Self {
            scenes: bundle.scenes.clone(),
        }
    }
}

impl crate::scene::live::SceneSource for BundleScenes {
    fn keys(&self) -> Vec<String> {
        self.scenes
            .iter()
            .map(|scene| scene.entry.key.clone())
            .collect()
    }

    fn read(
        &self,
        key: &str,
    ) -> std::result::Result<std::sync::Arc<crate::scene::SceneTemplate>, String> {
        let scene = self
            .scenes
            .iter()
            .find(|scene| scene.entry.key == key)
            .ok_or_else(|| format!("there is no scene '{key}' in this game"))?;
        if let Some(root) = &scene.source {
            return layout::read_scene_template(root, key, &Default::default())
                .map_err(|error| error.to_string());
        }
        let arena = load_astx(&scene.astx).map_err(|error| format!("scene '{key}': {error:?}"))?;
        let root =
            scene_root_in(&arena, key).ok_or_else(|| format!("scene '{key}' has lost its root"))?;
        let mut template = crate::scene::SceneTemplate::from_subtree(key, &arena, root)?;
        template.about = crate::scene::SceneAbout {
            title: scene.entry.title.clone(),
            summary: scene.entry.summary.clone(),
            tags: scene.entry.tags.clone(),
            meta: scene.entry.meta.clone(),
            features: scene.entry.features.clone(),
        };
        Ok(std::sync::Arc::new(template))
    }
}

pub fn scene_root_in(arena: &InstanceArena, key: &str) -> Option<InstanceId> {
    let world = arena
        .iter()
        .find(|node| node.class == ClassId::World && node.parent.is_some())?
        .id;
    let name = crate::scene::root_name(key);
    let children = arena.children(world);
    let named = children.iter().copied().find(|id| {
        arena.get(*id).is_some_and(|node| {
            node.name == name && !matches!(node.class, ClassId::Camera | ClassId::Terrain)
        })
    });
    named.or_else(|| {
        let mut content = children.iter().copied().filter(|id| {
            arena
                .get(*id)
                .is_some_and(|node| !matches!(node.class, ClassId::Camera | ClassId::Terrain))
        });
        let only = content.next()?;
        content.next().is_none().then_some(only)
    })
}

pub fn begin_session(world: &mut World, bundle: &GameBundle, key: &str) {
    mount_packages(world, &bundle.packages);
    start_session(world, bundle, key, false);
}

pub fn join_session(world: &mut World, bundle: &GameBundle, key: &str) {
    world.set_package_permissions(permissions(&bundle.packages));
    start_session(world, bundle, key, false);
}

pub fn resume_session(world: &mut World, bundle: &GameBundle, key: &str) {
    mount_packages(world, &bundle.packages);
    start_session(world, bundle, key, true);
}

fn start_session(world: &mut World, bundle: &GameBundle, key: &str, resumed: bool) {
    world.set_settings_layers(bundle.settings.clone());
    match crate::input_actions::InputAssets::from_sources(&bundle.input) {
        Ok(assets) => world.set_input_assets(assets),
        Err(error) => tracing::warn!("input: {error}"),
    }
    let places = world.places_mut();
    places.set_project_id(bundle.manifest.project_id.clone());
    places.set_game(bundle.manifest.descriptors(), key);
    world.set_scene_source(std::sync::Arc::new(BundleScenes::new(bundle)));
    if resumed {
        world.resume_main_scene(key);
    } else {
        world.adopt_main_scene(key);
    }
    for other in bundle.additive.iter().filter(|other| *other != key) {
        if let Err(error) = world.load_scene(other, Default::default()) {
            tracing::warn!(scene = %other, %error, "a scene to play with did not load");
        }
    }
    let catalog = bundle
        .packages
        .iter()
        .flat_map(|package| {
            package.features.iter().map(|feature| {
                (
                    format!("{}:{}", package.name, feature.name),
                    crate::world::features::FeatureContent {
                        package: package.name.clone(),
                        ui: feature.ui.clone(),
                        slots: feature.slots.clone(),
                        astx: std::sync::Arc::new(feature.astx.clone()),
                    },
                )
            })
        })
        .collect();
    let scenes = bundle
        .manifest
        .scenes
        .iter()
        .filter_map(|entry| Some((entry.key.clone(), entry.features.clone()?)))
        .collect();
    world.set_features(catalog, bundle.manifest.features.clone(), scenes);
    world.settle_features();
}

pub fn pack_game(root: &Path) -> Result<Vec<u8>> {
    let manifest = read_manifest(root)?;
    let mut scenes = Vec::with_capacity(manifest.scenes.len());
    for entry in &manifest.scenes {
        let world = build_scene_world(root, &entry.key)?;
        scenes.push(BundleScene::packed(
            entry.clone(),
            save_astx(world.instances()).map_err(|error| {
                GameError::Layout(format!(
                    "scene '{}' would not serialize: {error}",
                    entry.key
                ))
            })?,
        ));
    }
    let (settings, problems) = crate::project_settings::SettingsLayers::read_project(root);
    if let Some(problem) = problems.first() {
        return Err(GameError::Layout(format!(
            "{}: {} {}",
            crate::project_settings::SETTINGS_FILE,
            problem.at,
            problem.reason
        )));
    }
    let mut bundle = GameBundle {
        manifest,
        scenes,
        additive: Vec::new(),
        settings,
        packages: Vec::new(),
        input: Vec::new(),
    };
    add_packages(&mut bundle, root)?;
    Ok(save_bundle(&bundle))
}

pub fn save_bundle(bundle: &GameBundle) -> Vec<u8> {
    let mut offset = 0usize;
    let project = bundle.scenes.iter().find_map(|place| place.source.clone());
    let overlay = bundle
        .scenes
        .iter()
        .find_map(|place| place.overlay.as_deref())
        .map(layout::encode_overlay);
    let scenes: Vec<serde_json::Value> = bundle
        .scenes
        .iter()
        .map(|place| {
            let mut value = serde_json::json!({
                "key": place.entry.key,
                "id": place.entry.id,
                "title": place.entry.title,
                "summary": place.entry.summary,
                "tags": place.entry.tags,
                "meta": place.entry.meta,
                "features": place.entry.features,
                "offset": offset,
                "length": place.astx.len(),
            });
            if place.source.is_some() {
                value["source"] = serde_json::json!(true);
            }
            offset += place.astx.len();
            value
        })
        .collect();
    let packages: Vec<serde_json::Value> = bundle
        .packages
        .iter()
        .map(|package| {
            let mut value = serde_json::json!({
                "name": package.name,
                "version": package.version,
                "permissions": package.permissions,
                "settings": package.settings,
                "offset": offset,
                "length": package.astx.len(),
            });
            if !package.native.is_empty() {
                value["native"] = serde_json::json!(package.native);
            }
            if !package.off.is_empty() {
                value["off"] = serde_json::json!(package.off);
            }
            offset += package.astx.len();
            let features: Vec<serde_json::Value> = package
                .features
                .iter()
                .map(|feature| {
                    let value = serde_json::json!({
                        "name": feature.name,
                        "ui": feature.ui,
                        "slots": feature.slots,
                        "offset": offset,
                        "length": feature.astx.len(),
                    });
                    offset += feature.astx.len();
                    value
                })
                .collect();
            if !features.is_empty() {
                value["features"] = serde_json::Value::Array(features);
            }
            value
        })
        .collect();
    let mut header = serde_json::json!({
        "version": BUNDLE_VERSION,
        "name": bundle.manifest.name,
        "description": bundle.manifest.description,
        "projectId": bundle.manifest.project_id,
        "start": bundle.manifest.start,
        "scenes": scenes,
    });
    if !bundle.manifest.features.is_empty() {
        header["features"] = serde_json::json!(bundle.manifest.features);
    }
    if !bundle.input.is_empty() {
        header["input"] = serde_json::Value::Array(
            bundle
                .input
                .iter()
                .map(|(owner, text)| serde_json::json!({ "owner": owner, "text": text }))
                .collect(),
        );
    }
    if let Some(project) = project {
        header["project"] = serde_json::json!(project);
    }
    if !packages.is_empty() {
        header["packages"] = serde_json::Value::Array(packages);
    }
    if let Some(overlay) = &overlay {
        header["overlay"] = serde_json::json!({ "offset": offset, "length": overlay.len() });
    }
    if !bundle.additive.is_empty() {
        header["additive"] = serde_json::json!(bundle.additive);
    }
    let settings: serde_json::Value =
        serde_json::from_str(&bundle.settings.project_json()).unwrap_or_default();
    if settings
        .as_object()
        .is_some_and(|members| !members.is_empty())
    {
        header["settings"] = settings;
    }
    let header = serde_json::to_vec(&header).expect("the bundle header is plain JSON");
    let mut bytes = Vec::with_capacity(20 + header.len() + offset);
    bytes.extend_from_slice(BUNDLE_MAGIC);
    bytes.extend_from_slice(&BUNDLE_VERSION.to_le_bytes());
    bytes.extend_from_slice(&(header.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&header);
    for place in &bundle.scenes {
        bytes.extend_from_slice(&place.astx);
    }
    for package in &bundle.packages {
        bytes.extend_from_slice(&package.astx);
        for feature in &package.features {
            bytes.extend_from_slice(&feature.astx);
        }
    }
    if let Some(overlay) = &overlay {
        bytes.extend_from_slice(overlay);
    }
    bytes
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleSpan {
    offset: u64,
    length: u64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleHeader {
    version: u32,
    name: String,
    description: String,
    #[serde(rename = "projectId")]
    project_id: String,
    start: String,
    scenes: Vec<BundleSceneHeader>,
    #[serde(default)]
    project: Option<std::path::PathBuf>,
    #[serde(default)]
    overlay: Option<BundleSpan>,
    #[serde(default)]
    additive: Vec<String>,
    #[serde(default)]
    settings: Option<serde_json::Value>,
    #[serde(default)]
    packages: Vec<BundlePackageHeader>,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    input: Vec<BundleInputHeader>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleInputHeader {
    owner: String,
    text: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BundlePackageHeader {
    name: String,
    version: String,
    permissions: Vec<String>,
    settings: serde_json::Value,
    offset: u64,
    length: u64,
    #[serde(default)]
    features: Vec<BundleFeatureHeader>,
    #[serde(default)]
    native: Vec<(String, String)>,
    #[serde(default)]
    off: Vec<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleFeatureHeader {
    name: String,
    ui: Vec<String>,
    slots: Vec<String>,
    offset: u64,
    length: u64,
}

fn span_at(body: &[u8], cursor: usize, offset: u64, length: u64, what: &str) -> Result<usize> {
    usize::try_from(offset)
        .ok()
        .filter(|offset| *offset == cursor)
        .and_then(|offset| offset.checked_add(usize::try_from(length).ok()?))
        .filter(|end| *end <= body.len())
        .ok_or_else(|| {
            GameError::Bundle(format!(
                "game bundle {what} is not where the bundle's layout puts it"
            ))
        })
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleSceneHeader {
    key: String,
    id: i64,
    title: String,
    summary: String,
    tags: Vec<String>,
    meta: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    features: Option<Vec<String>>,
    offset: u64,
    length: u64,
    #[serde(default)]
    source: bool,
}

pub fn load_bundle(bytes: &[u8]) -> Result<GameBundle> {
    if bytes.len() > MAX_BUNDLE_BYTES {
        return Err(GameError::Bundle("game bundle is too large".to_owned()));
    }
    if bytes.len() < 16 || &bytes[..8] != BUNDLE_MAGIC {
        return Err(GameError::Bundle("not a game bundle".to_owned()));
    }
    let version = u32::from_le_bytes(bytes[8..12].try_into().expect("four bytes"));
    if !BUNDLE_VERSIONS_READ.contains(&version) {
        return Err(GameError::Bundle(format!(
            "game bundle version {version} is not supported; repack it"
        )));
    }
    let header_len = u32::from_le_bytes(bytes[12..16].try_into().expect("four bytes")) as usize;
    let body_start = 16 + header_len;
    if bytes.len() < body_start {
        return Err(GameError::Bundle("game bundle is truncated".to_owned()));
    }
    let header: BundleHeader = serde_json::from_slice(&bytes[16..body_start])
        .map_err(|error| GameError::Bundle(format!("game bundle header: {error}")))?;
    if header.version != version {
        return Err(GameError::Bundle(format!(
            "game bundle header says version {}, its magic says {version}; repack it",
            header.version
        )));
    }
    if header.name.is_empty() {
        return Err(GameError::Bundle("game bundle has no name".to_owned()));
    }
    if !is_project_id(&header.project_id) {
        return Err(GameError::Bundle(
            "game bundle has an unusable projectId".to_owned(),
        ));
    }
    let project_id = header.project_id;
    if header.scenes.is_empty() {
        return Err(GameError::Bundle("game bundle lists no scenes".to_owned()));
    }
    let body = &bytes[body_start..];
    let mut places = Vec::with_capacity(header.scenes.len());
    let mut keys = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut cursor = 0usize;
    for entry in header.scenes {
        if !crate::scene::is_scene_key(&entry.key) {
            return Err(GameError::Bundle(format!(
                "game bundle scene key '{}' is not a scene key",
                entry.key
            )));
        }
        if !keys.insert(entry.key.clone()) {
            return Err(GameError::Bundle(format!(
                "game bundle carries the scene '{}' twice",
                entry.key
            )));
        }
        if !ids.insert(entry.id) {
            return Err(GameError::Bundle(format!(
                "game bundle scene '{}' has the same id as another scene",
                entry.key
            )));
        }
        if entry.tags.iter().any(String::is_empty) {
            return Err(GameError::Bundle(format!(
                "game bundle scene '{}' has an empty tag",
                entry.key
            )));
        }
        let offset = usize::try_from(entry.offset).ok();
        let length = usize::try_from(entry.length).ok();
        let end = match (offset, length) {
            (Some(offset), Some(length)) if offset == cursor => {
                offset.checked_add(length).filter(|end| *end <= body.len())
            }
            _ => None,
        };
        let Some(end) = end else {
            return Err(GameError::Bundle(format!(
                "game bundle scene '{}' is not where the bundle's layout puts it",
                entry.key
            )));
        };
        let source = entry.source.then(|| header.project.clone()).flatten();
        if entry.source && source.is_none() {
            return Err(GameError::Bundle(format!(
                "game bundle scene '{}' is left in a project the bundle does not name",
                entry.key
            )));
        }
        places.push(BundleScene {
            overlay: None,
            source,
            entry: SceneEntry {
                title: if entry.title.is_empty() {
                    name_from_key(crate::scene::root_name(&entry.key))
                } else {
                    entry.title
                },
                key: entry.key,
                id: entry.id,
                summary: entry.summary,
                tags: entry.tags,
                meta: serde_json::Value::Object(entry.meta),
                features: entry.features,
                root_class: String::new(),
            },
            astx: body[cursor..end].into(),
        });
        cursor = end;
    }
    let mut packages = Vec::with_capacity(header.packages.len());
    let mut package_layers = Vec::with_capacity(header.packages.len());
    for package in header.packages {
        let end = usize::try_from(package.offset)
            .ok()
            .filter(|offset| *offset == cursor)
            .and_then(|offset| offset.checked_add(usize::try_from(package.length).ok()?))
            .filter(|end| *end <= body.len())
            .ok_or_else(|| {
                GameError::Bundle(format!(
                    "game bundle package {} is not where the bundle's layout puts it",
                    package.name
                ))
            })?;
        let (values, problems) = crate::project_settings::SettingsLayers::package_layer_from_json(
            &package.settings.to_string(),
        );
        if let Some(problem) = problems.first() {
            return Err(GameError::Bundle(format!(
                "game bundle package {} settings: {} {}",
                package.name, problem.at, problem.reason
            )));
        }
        package_layers.push((package.name.clone(), values));
        let astx = body[cursor..end].to_vec();
        cursor = end;
        let mut features = Vec::with_capacity(package.features.len());
        for feature in package.features {
            let end = span_at(
                body,
                cursor,
                feature.offset,
                feature.length,
                &format!("feature {}:{}", package.name, feature.name),
            )?;
            features.push(BundleFeature {
                name: feature.name,
                ui: feature.ui,
                slots: feature.slots,
                astx: body[cursor..end].to_vec(),
            });
            cursor = end;
        }
        packages.push(BundlePackage {
            name: package.name,
            version: package.version,
            permissions: package.permissions,
            settings: package.settings,
            astx,
            features,
            native: package.native,
            off: package.off,
        });
    }
    if let Some(span) = &header.overlay {
        let end = usize::try_from(span.offset)
            .ok()
            .filter(|offset| *offset == cursor)
            .and_then(|offset| offset.checked_add(usize::try_from(span.length).ok()?))
            .filter(|end| *end <= body.len());
        let overlay = end.and_then(|end| layout::decode_overlay(&body[cursor..end]));
        let (Some(end), Some(overlay)) = (end, overlay) else {
            return Err(GameError::Bundle(
                "game bundle's unsaved files are not readable".to_owned(),
            ));
        };
        let overlay = std::sync::Arc::new(overlay);
        for place in places.iter_mut().filter(|place| place.source.is_some()) {
            place.overlay = Some(std::sync::Arc::clone(&overlay));
        }
        cursor = end;
    }
    if cursor != body.len() {
        return Err(GameError::Bundle(
            "game bundle carries bytes no scene accounts for".to_owned(),
        ));
    }
    if let Some(unknown) = header.additive.iter().find(|key| !keys.contains(*key)) {
        return Err(GameError::Bundle(format!(
            "game bundle plays with '{unknown}', which it does not carry"
        )));
    }
    if !keys.contains(&header.start) {
        return Err(GameError::Bundle(format!(
            "game bundle starts in '{}', which it does not carry",
            header.start
        )));
    }
    let manifest = GameManifest {
        name: header.name,
        description: header.description,
        project_id,
        start: header.start,
        scenes: places.iter().map(|place| place.entry.clone()).collect(),
        features: header.features,
    };
    let settings = match header.settings {
        Some(settings) => {
            let (layers, problems) =
                crate::project_settings::SettingsLayers::from_project_json(&settings.to_string());
            if let Some(problem) = problems.first() {
                return Err(GameError::Bundle(format!(
                    "game bundle settings: {} {}",
                    problem.at, problem.reason
                )));
            }
            layers
        }
        None => Default::default(),
    };
    let mut settings = settings;
    settings.packages = package_layers;
    Ok(GameBundle {
        manifest,
        scenes: places,
        additive: header.additive,
        settings,
        packages,
        input: header
            .input
            .into_iter()
            .map(|input| (input.owner, input.text))
            .collect(),
    })
}
pub fn strip_for_client(arena: &mut InstanceArena) -> usize {
    let mut removed = 0;
    let service_roots: Vec<_> = arena
        .iter()
        .filter(|node| {
            node.parent.is_some() && matches!(node.class, ClassId::Server | ClassId::World)
        })
        .map(|node| node.id)
        .collect();
    for root in service_roots {
        let world = arena
            .get(root)
            .is_some_and(|node| node.class == ClassId::World);
        for child in arena.children(root) {
            let keep = arena
                .get(child)
                .is_some_and(|node| matches!(node.class, ClassId::Terrain | ClassId::Camera));
            if keep {
                continue;
            }
            let terrain = world
                .then(|| arena.find_first_child_of_class(child, ClassId::Terrain, false))
                .flatten();
            if let Some(terrain) = terrain {
                for inner in arena.children(child) {
                    if inner != terrain && arena.destroy(inner).is_ok() {
                        removed += 1;
                    }
                }
                continue;
            }
            if arena.destroy(child).is_ok() {
                removed += 1;
            }
        }
    }
    let server_scripts: Vec<_> = arena
        .iter()
        .filter(|node| {
            node.class == ClassId::Script
                && matches!(node.component, InstanceComponent::Script(_))
                && !crate::side::reaches_clients(arena, node.id)
        })
        .map(|node| node.id)
        .collect();
    for id in server_scripts {
        if arena.destroy(id).is_ok() {
            removed += 1;
        }
    }
    removed
}

pub fn strip_server_code(arena: &mut InstanceArena) -> usize {
    let mut removed = 0;
    let services: Vec<_> = arena
        .iter()
        .filter(|node| node.parent.is_some() && node.class == ClassId::Server)
        .map(|node| node.id)
        .collect();
    for service in services {
        for child in arena.children(service) {
            if arena.destroy(child).is_ok() {
                removed += 1;
            }
        }
    }
    let server_scripts: Vec<_> = arena
        .iter()
        .filter(|node| match node.class {
            ClassId::Script => {
                matches!(node.component, InstanceComponent::Script(_))
                    && !crate::side::reaches_clients(arena, node.id)
            }
            ClassId::System => matches!(
                crate::system_phase::system_place(arena, node.id),
                Some(crate::system_phase::SystemPlace::Server)
            ),
            _ => false,
        })
        .map(|node| node.id)
        .collect();
    for id in server_scripts {
        if arena.destroy(id).is_ok() {
            removed += 1;
        }
    }
    removed
}

pub fn client_place_astx(place_astx: &[u8]) -> std::result::Result<Vec<u8>, String> {
    client_place_numbered(place_astx).map(|(bytes, _)| bytes)
}

pub fn client_place_numbered(
    place_astx: &[u8],
) -> std::result::Result<(Vec<u8>, Vec<InstanceId>), String> {
    let arena = load_astx(place_astx).map_err(|error| format!("{error:?}"))?;
    client_place_of(arena)
}

pub struct ClientPlace {
    arena: InstanceArena,
    ids: Vec<InstanceId>,
    inline: std::cell::OnceCell<std::result::Result<std::rc::Rc<Vec<u8>>, String>>,
    local: std::cell::OnceCell<Option<(std::rc::Rc<Vec<u8>>, Vec<(u8, [u8; 16])>)>>,
}

impl ClientPlace {
    pub fn empty() -> Self {
        Self::of_arena(InstanceArena::default(), Vec::new())
    }

    fn of_arena(arena: InstanceArena, ids: Vec<InstanceId>) -> Self {
        Self {
            arena,
            ids,
            inline: std::cell::OnceCell::new(),
            local: std::cell::OnceCell::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn arena(&self) -> &InstanceArena {
        &self.arena
    }

    pub fn ids(&self) -> &[InstanceId] {
        &self.ids
    }

    pub fn inline(&self) -> std::result::Result<std::rc::Rc<Vec<u8>>, String> {
        self.inline
            .get_or_init(|| {
                save_astx(&self.arena)
                    .map(std::rc::Rc::new)
                    .map_err(|error| format!("{error:?}"))
            })
            .clone()
    }

    #[cfg(test)]
    pub(crate) fn made_inline(&self) -> bool {
        self.inline.get().is_some()
    }

    pub fn local(&self) -> Option<(std::rc::Rc<Vec<u8>>, Vec<(u8, [u8; 16])>)> {
        self.local
            .get_or_init(|| {
                let bytes = serialize::save_astx_local(&self.arena, &[]).ok()?;
                let blobs = serialize::blob_refs(&bytes)
                    .into_iter()
                    .map(|(kind, hash)| (kind as u8, hash.0))
                    .collect();
                Some((std::rc::Rc::new(bytes), blobs))
            })
            .clone()
    }
}

pub fn client_place(place_astx: &[u8]) -> std::result::Result<ClientPlace, String> {
    let mut arena = load_astx(place_astx).map_err(|error| format!("{error:?}"))?;
    strip_for_client(&mut arena);
    let ids = serialize::instance_ids(&arena);
    Ok(ClientPlace::of_arena(arena, ids))
}

pub fn client_place_of(
    mut arena: InstanceArena,
) -> std::result::Result<(Vec<u8>, Vec<InstanceId>), String> {
    strip_for_client(&mut arena);
    let ids = serialize::instance_ids(&arena);
    let bytes = save_astx(&arena).map_err(|error| format!("{error:?}"))?;
    Ok((bytes, ids))
}

#[cfg(test)]
mod tests;
