use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::names::{Entry, ScriptKind, classify, init_script, meta_of, unescape_stem};
use super::{
    INIT_FILE, LayoutError, SCENE_FILE, SCENES_DIRECTORY, SceneFiles, Scope, Stamp, Storage,
    Stored, data, io, join,
};
use crate::blobs::{BlobSource, BlobStore};
use crate::datamodel::RuntimeContext;
use crate::instance::{ClassId, InstanceId, SaveFilter};
use crate::place::Record;
use crate::scene::SceneTemplate;
use crate::serialize::json::scene::{ReadInstance, read_object};
use crate::serialize::json::syntax::{Json, Member};
use crate::serialize::json::{
    arena_records, derived_id, encode_id, parse, read_scene, resolve_blobs,
};
use crate::serialize::props::{PropMap, PropRecord, PropVal, to_prop_record};
use crate::world::World;

pub const MAX_TEXT_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_DEPTH: usize = 64;

pub type Overlay = BTreeMap<String, Option<Vec<u8>>>;

pub fn package_overlay_prefix(name: &str) -> String {
    format!("{}/", name.trim_end_matches(':'))
}

pub struct ReadOptions<'a> {
    pub blobs: Option<&'a dyn BlobSource>,
    pub overlay: Option<&'a Overlay>,
    pub cache: bool,
    pub context: RuntimeContext,
    pub strict: bool,
    pub packages: Option<&'a BTreeMap<String, PathBuf>>,
}

impl Default for ReadOptions<'_> {
    fn default() -> Self {
        Self {
            blobs: None,
            overlay: None,
            cache: true,
            context: RuntimeContext::Studio,
            strict: false,
            packages: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReadStats {
    pub files: usize,
    pub parsed: usize,
    pub cached: usize,
    pub instances: usize,
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b
        || matches!((asterune_fs::canonicalize(a), asterune_fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

pub fn read_scene_world(root: &Path, key: &str) -> Result<(World, SceneFiles), LayoutError> {
    read_scene_world_with(root, key, &ReadOptions::default())
        .map(|(world, files, _)| (world, files))
}

pub fn read_scene_world_with(
    root: &Path,
    key: &str,
    options: &ReadOptions<'_>,
) -> Result<(World, SceneFiles, ReadStats), LayoutError> {
    read_world(root, Some(key), options)
}

pub fn read_game_world(
    root: &Path,
    options: &ReadOptions<'_>,
) -> Result<(World, SceneFiles), LayoutError> {
    read_world(root, None, options).map(|(world, files, _)| (world, files))
}

pub fn read_scene_template(
    root: &Path,
    key: &str,
    options: &ReadOptions<'_>,
) -> Result<Arc<SceneTemplate>, LayoutError> {
    let project_id = super::read_manifest(root)?.project_id;
    let library = Library::new(root, options, &project_id);
    library
        .template(key)
        .map_err(|problem| LayoutError::Layout(format!("scene '{key}': {problem}")))
}

fn check_depth(directory: &Path, depth: usize) -> Result<(), LayoutError> {
    if depth > MAX_DEPTH {
        return Err(LayoutError::Layout(format!(
            "{} is nested more than {MAX_DEPTH} levels deep",
            directory.display()
        )));
    }
    Ok(())
}

pub fn scene_key_free(root: &Path, key: &str) -> bool {
    let scenes = root.join(crate::scene::SCENES_DIRECTORY);
    let at = scenes.join(key);
    if asterune_platform::fs::exists(&at)
        || asterune_platform::fs::exists(scenes.join(format!("{key}.json")))
        || asterune_platform::fs::exists(scenes.join(format!("{key}.data")))
    {
        return false;
    }
    let mut above = key;
    while let Some((parent, _)) = above.rsplit_once('/') {
        if asterune_platform::fs::is_file(scenes.join(parent).join(SCENE_FILE))
            || asterune_platform::fs::is_file(scenes.join(format!("{parent}.json")))
        {
            return false;
        }
        above = parent;
    }
    true
}

pub fn scene_keys(root: &Path) -> Result<Vec<String>, LayoutError> {
    fn walk(
        directory: &Path,
        prefix: &str,
        out: &mut Vec<String>,
        depth: usize,
    ) -> Result<(), LayoutError> {
        check_depth(directory, depth)?;
        for path in sorted_entries(directory)? {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if asterune_platform::fs::is_dir(&path) {
                if name.ends_with(".data") {
                    continue;
                }
                let key = join(prefix, name);
                if asterune_platform::fs::is_file(path.join(SCENE_FILE)) {
                    out.push(key);
                } else {
                    walk(&path, &key, out, depth + 1)?;
                }
            } else if let Some(stem) = name.strip_suffix(".json")
                && !name.ends_with(".meta.json")
                && name != SCENE_FILE
            {
                out.push(join(prefix, stem));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    let directory = root.join(SCENES_DIRECTORY);
    if asterune_platform::fs::is_dir(&directory) {
        walk(&directory, "", &mut out, 0)?;
    }
    out.sort();
    Ok(out)
}

#[derive(Clone, Copy)]
pub(super) struct Vfs<'a> {
    root: &'a Path,
    overlay: Option<&'a Overlay>,
    prefix: &'a str,
}

impl<'a> Vfs<'a> {
    fn rel(&self, path: &Path) -> String {
        format!("{}{}", self.prefix, super::relative_path(self.root, path))
    }

    fn list(&self, directory: &Path) -> Result<Vec<(PathBuf, bool)>, LayoutError> {
        let mut found: BTreeMap<PathBuf, bool> = BTreeMap::new();
        if asterune_platform::fs::is_dir(directory) {
            for (path, is_dir) in sorted_entries_typed(directory)? {
                found.insert(path, is_dir);
            }
        }
        if let Some(overlay) = self.overlay {
            let rel = self.rel(directory);
            let prefix = format!("{rel}/");
            for (path, bytes) in overlay.range(prefix.clone()..) {
                let Some(rest) = path.strip_prefix(&prefix) else {
                    break;
                };
                match rest.split_once('/') {
                    None => {
                        let full = directory.join(rest);
                        if bytes.is_some() {
                            found.insert(full, false);
                        } else {
                            found.remove(&full);
                        }
                    }
                    Some((child, _)) if bytes.is_some() => {
                        found.insert(directory.join(child), true);
                    }
                    Some(_) => {}
                }
            }
        }
        Ok(found.into_iter().collect())
    }

    fn is_dir(&self, path: &Path) -> bool {
        if asterune_platform::fs::is_dir(path) {
            return true;
        }
        let Some(overlay) = self.overlay else {
            return false;
        };
        let prefix = format!("{}/", self.rel(path));
        overlay
            .range(prefix.clone()..)
            .next()
            .is_some_and(|(key, bytes)| key.starts_with(&prefix) && bytes.is_some())
    }

    fn is_file(&self, path: &Path) -> bool {
        if let Some(overlay) = self.overlay
            && let Some(bytes) = overlay.get(&self.rel(path))
        {
            return bytes.is_some();
        }
        asterune_platform::fs::is_file(path)
    }

    fn read(
        &self,
        path: &Path,
    ) -> Result<(Vec<u8>, Option<asterune_platform::fs::Metadata>), LayoutError> {
        if let Some(overlay) = self.overlay
            && let Some(bytes) = overlay.get(&self.rel(path))
        {
            return match bytes {
                Some(bytes) => Ok((bytes.clone(), None)),
                None => Err(LayoutError::Io(
                    path.to_path_buf(),
                    std::io::Error::from(std::io::ErrorKind::NotFound),
                )),
            };
        }
        read_text(path)
    }

    fn overlaid(&self, path: &Path) -> bool {
        self.overlay
            .is_some_and(|overlay| overlay.contains_key(&self.rel(path)))
    }
}

struct SceneJob {
    path: PathBuf,
    rel: String,
    stem: String,
    parent: u64,
    scope: Scope,
    scene_root: bool,
}

struct Builder<'a> {
    root: &'a Path,
    vfs: Vfs<'a>,
    files: SceneFiles,
    records: Vec<PropRecord>,
    origin: Vec<String>,
    scenes: Vec<SceneJob>,
    claimed: HashMap<String, String>,
    folders: HashMap<String, u64>,
    services: BTreeMap<String, PropRecord>,
    service_base: HashMap<String, (u64, PropMap)>,
    stats: ReadStats,
    ahead: HashMap<
        PathBuf,
        Option<Result<(Vec<u8>, Option<asterune_platform::fs::Metadata>), LayoutError>>,
    >,
}

enum SceneAt {
    File(PathBuf),
    Directory(PathBuf),
}

fn locate_scene(vfs: &Vfs<'_>, key: &str) -> Result<SceneAt, LayoutError> {
    if !crate::scene::is_scene_key(key) {
        return Err(LayoutError::Layout(format!("'{key}' is not a scene key")));
    }
    let base = vfs.root.join(SCENES_DIRECTORY).join(key);
    let file = base.with_file_name(format!(
        "{}.json",
        base.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
    ));
    let directory = vfs.is_file(&base.join(SCENE_FILE));
    match (vfs.is_file(&file), directory) {
        (true, true) => Err(LayoutError::Layout(format!(
            "scene '{key}' is both {} and {}; a scene is one or the other",
            file.display(),
            base.display()
        ))),
        (true, false) => Ok(SceneAt::File(file)),
        (false, true) => Ok(SceneAt::Directory(base)),
        (false, false) => Err(LayoutError::Layout(format!(
            "no scene '{key}' in {} (neither {SCENES_DIRECTORY}/{key}.json nor {SCENES_DIRECTORY}/{key}/{SCENE_FILE})",
            vfs.root.display()
        ))),
    }
}

struct Library<'a> {
    root: PathBuf,
    options: &'a ReadOptions<'a>,
    project_id: String,
    prefix: String,
    packages: std::rc::Rc<BTreeMap<String, PathBuf>>,
    package_libraries: std::cell::RefCell<HashMap<String, std::rc::Rc<Library<'a>>>>,
    read: std::cell::RefCell<HashMap<String, Result<Arc<SceneTemplate>, String>>>,
    reading: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    overlay_prefix: String,
    warnings: std::cell::RefCell<Vec<String>>,
}

impl<'a> Library<'a> {
    fn new(root: &Path, options: &'a ReadOptions<'a>, project_id: &str) -> Self {
        let mut warnings = Vec::new();
        let resolved = match options.packages {
            Some(packages) => Ok(packages.clone()),
            None => crate::packages::resolve_project(root)
                .map(|resolution| resolution.folders().into_iter().collect()),
        };
        let packages = match resolved {
            Ok(packages) => packages,
            Err(error) => {
                if asterune_platform::fs::exists(root.join(crate::packages::LOCK_FILE))
                    || crate::packages::project_requirements(root)
                        .is_ok_and(|requirements| !requirements.is_empty())
                {
                    warnings.push(format!("packages: {error}"));
                }
                BTreeMap::new()
            }
        };
        Self {
            root: root.to_path_buf(),
            options,
            project_id: project_id.to_owned(),
            prefix: String::new(),
            packages: std::rc::Rc::new(packages),
            package_libraries: Default::default(),
            warnings: std::cell::RefCell::new(warnings),
            read: Default::default(),
            reading: Default::default(),
            overlay_prefix: String::new(),
        }
    }

    fn package_library(&self, name: &str) -> Result<std::rc::Rc<Library<'a>>, String> {
        if let Some(library) = self.package_libraries.borrow().get(name) {
            return Ok(library.clone());
        }
        let root = self
            .packages
            .get(name)
            .ok_or_else(|| format!("the project does not use the package {name}"))?;
        let library = std::rc::Rc::new(Library {
            root: root.clone(),
            options: self.options,
            project_id: package_project_id(name),
            prefix: format!("{name}:"),
            packages: self.packages.clone(),
            package_libraries: Default::default(),
            read: Default::default(),
            reading: self.reading.clone(),
            warnings: Default::default(),
            overlay_prefix: package_overlay_prefix(name),
        });
        self.package_libraries
            .borrow_mut()
            .insert(name.to_owned(), library.clone());
        Ok(library)
    }

    fn template(&self, key: &str) -> Result<Arc<SceneTemplate>, String> {
        if let Some((package, inner)) = crate::scene::split_package_key(key) {
            let library = self.package_library(package)?;
            let made = library.template(inner);
            self.warnings.borrow_mut().extend(library.warnings.take());
            return made;
        }
        if let Some(found) = self.read.borrow().get(key) {
            return found.clone();
        }
        let whole = format!("{}{key}", self.prefix);
        if self.reading.borrow().contains(&whole) {
            let mut chain = self.reading.borrow().clone();
            chain.push(whole);
            return Err(format!(
                "it instances itself ({}): a scene cannot hold itself",
                chain.join(" → ")
            ));
        }
        self.reading.borrow_mut().push(whole);
        let made = self.read_template(key).map(Arc::new);
        self.reading.borrow_mut().pop();
        self.read.borrow_mut().insert(key.to_owned(), made.clone());
        made
    }

    fn templates(&self) -> BTreeMap<String, Arc<SceneTemplate>> {
        let mut out: BTreeMap<String, Arc<SceneTemplate>> = self
            .read
            .borrow()
            .iter()
            .filter_map(|(key, made)| {
                Some((
                    format!("{}{key}", self.prefix),
                    Arc::clone(made.as_ref().ok()?),
                ))
            })
            .collect();
        for library in self.package_libraries.borrow().values() {
            out.extend(library.templates());
        }
        out
    }

    fn read_template(&self, key: &str) -> Result<SceneTemplate, String> {
        let package = !self.prefix.is_empty();
        let vfs = Vfs {
            root: &self.root,
            overlay: self.options.overlay,
            prefix: &self.overlay_prefix,
        };
        let mut builder = Builder::new(&self.root, vfs, &self.project_id, key);
        builder
            .read_main_scene(key, 0)
            .map_err(|error| error.to_string())?;
        builder
            .parse_scenes(self.options)
            .map_err(|error| error.to_string())?;
        builder.expand(self);
        let Builder {
            mut records, files, ..
        } = builder;
        self.warnings
            .borrow_mut()
            .extend(files.warnings.iter().cloned());
        if let Some(root) = records.first_mut() {
            root.parent = None;
        }
        let source_store;
        let source: &dyn BlobSource = match self.options.blobs.filter(|_| !package) {
            Some(source) => source,
            None => {
                source_store = BlobStore::of_project(&self.root);
                &source_store
            }
        };
        resolve_blobs(&mut records, source, &mut HashMap::new())
            .map_err(|error| error.to_string())?;
        let mut stamps: BTreeMap<String, super::Stamp> = files
            .files
            .into_iter()
            .map(|(path, stamp)| (format!("{}{path}", self.prefix), stamp))
            .collect();
        for template in self.templates().values() {
            stamps.extend(
                template
                    .files
                    .iter()
                    .map(|(path, stamp)| (path.clone(), *stamp)),
            );
        }
        SceneTemplate::new(
            format!("{}{key}", self.prefix),
            files.about,
            records,
            stamps,
        )
    }
}

fn read_world(
    root: &Path,
    scene: Option<&str>,
    options: &ReadOptions<'_>,
) -> Result<(World, SceneFiles, ReadStats), LayoutError> {
    let project_id = super::read_manifest(root)?.project_id;
    let (mut world, files, stats) = read_world_as(root, &project_id, scene, options, "")?;
    let packages = crate::packages::project_folders(root);
    match crate::input_actions::InputAssets::read(root, &packages) {
        Ok(assets) => world.set_input_assets(assets),
        Err(problem) => tracing::warn!("input: {problem}"),
    }
    Ok((world, files, stats))
}

pub fn read_package_world(root: &Path, name: &str) -> Result<World, LayoutError> {
    read_package_world_with(root, name, None)
}

pub fn read_package_world_with(
    root: &Path,
    name: &str,
    overlay: Option<&Overlay>,
) -> Result<World, LayoutError> {
    let options = ReadOptions {
        cache: false,
        context: crate::datamodel::RuntimeContext::Server,
        overlay,
        ..ReadOptions::default()
    };
    let prefix = package_overlay_prefix(name);
    let mut world = read_world_as(root, &package_project_id(name), None, &options, &prefix)
        .map(|(world, _, _)| world)?;
    mount_entry_modules(&mut world, root);
    Ok(world)
}

pub fn read_package_scene_world(
    root: &Path,
    name: &str,
    key: &str,
    options: &ReadOptions<'_>,
) -> Result<(World, SceneFiles, ReadStats), LayoutError> {
    read_world_as(
        root,
        &package_project_id(name),
        Some(key),
        options,
        &package_overlay_prefix(name),
    )
}

fn mount_entry_modules(world: &mut World, root: &Path) {
    use crate::instance::{InstanceComponent, ScriptComponent};
    for service in super::GAME_ROOTS {
        let path = root.join(service).join("init.astra");
        let Ok(source) = asterune_platform::fs::read_to_string(&path) else {
            continue;
        };
        let Some(class) = ClassId::from_name(service) else {
            continue;
        };
        let Some(home) = world.data_model.get_service(class) else {
            continue;
        };
        if world
            .instances()
            .find_first_child(home, "init", false)
            .is_some()
        {
            continue;
        }
        let instances = world.instances_mut();
        let id = instances.allocate(
            ClassId::ModuleScript,
            "init",
            InstanceComponent::Script(ScriptComponent {
                source,
                disabled: false,
                runs_on: crate::side::RUNS_ON_AUTO,
                starts_early: false,
                cooked: None,
            }),
        );
        let _ = instances.set_parent(id, Some(home));
    }
}

pub fn read_package_scene_template(
    root: &Path,
    name: &str,
    key: &str,
    options: &ReadOptions<'_>,
) -> Result<Arc<SceneTemplate>, LayoutError> {
    let mut library = Library::new(root, options, &package_project_id(name));
    library.overlay_prefix = package_overlay_prefix(name);
    library
        .template(key)
        .map_err(|problem| LayoutError::Layout(format!("{name}'s scene '{key}': {problem}")))
}

pub fn read_package_scene(
    root: &Path,
    name: &str,
    key: &str,
) -> Result<Arc<SceneTemplate>, LayoutError> {
    let options = ReadOptions {
        cache: false,
        ..ReadOptions::default()
    };
    let library = Library {
        root: root.to_path_buf(),
        options: &options,
        project_id: package_project_id(name),
        prefix: format!("{name}:"),
        packages: Default::default(),
        package_libraries: Default::default(),
        read: Default::default(),
        reading: Default::default(),
        warnings: Default::default(),
        overlay_prefix: package_overlay_prefix(name),
    };
    library
        .template(key)
        .map_err(|problem| LayoutError::Layout(format!("scene '{key}': {problem}")))
}

fn read_world_as(
    root: &Path,
    project_id: &str,
    scene: Option<&str>,
    options: &ReadOptions<'_>,
    overlay_prefix: &str,
) -> Result<(World, SceneFiles, ReadStats), LayoutError> {
    let project_id = project_id.to_owned();
    let base = crate::project::tree_world_for(options.context);
    let data_model = base.data_model.root;
    let base_records: Vec<Record> =
        crate::place::build_records(base.instances(), SaveFilter::SaveAll)
            .into_iter()
            .filter(|record| {
                record.id == data_model
                    || record.parent == Some(data_model)
                    || record.class == ClassId::StatsItem.name()
            })
            .collect();
    let root_uid = derived_id(&project_id, "", "");

    let vfs = Vfs {
        root,
        overlay: options.overlay,
        prefix: overlay_prefix,
    };
    let mut builder = Builder::new(root, vfs, &project_id, scene.unwrap_or_default());
    let registry = crate::reflection::ReflectionRegistry::standard();
    for record in &base_records {
        if record.parent == Some(data_model) {
            let mut props = to_prop_record(record, registry).props;
            for name in crate::serialize::json::schema::SPECIAL_PROPS {
                props.remove(name);
            }
            builder.service_base.insert(
                record.name.clone(),
                (derived_id(&project_id, "", &record.name), props),
            );
        }
    }

    for name in super::GAME_ROOTS {
        let directory = root.join(name);
        if !builder.vfs.is_dir(&directory) {
            continue;
        }
        let Some((service_uid, _)) = builder.service_base.get(name).cloned() else {
            continue;
        };
        builder.read_service_init(&directory, name, name, &Scope::Game, root_uid)?;
        let parent = builder
            .services
            .get(name)
            .map_or(service_uid, |record| record.id);
        builder.walk(&directory, name, name, parent, &Scope::Game, 1)?;
    }
    if let Some(key) = scene {
        let world_uid = builder
            .service_base
            .get(ClassId::World.name())
            .map(|(uid, _)| *uid)
            .ok_or_else(|| LayoutError::Layout("this world has no World".into()))?;
        builder.read_main_scene(key, world_uid)?;
    }

    builder.parse_scenes(options)?;
    let mut library = Library::new(root, options, &project_id);
    library.overlay_prefix = overlay_prefix.to_owned();
    builder.expand(&library);
    builder.files.warnings.extend(library.warnings.take());
    let Builder {
        mut files,
        mut records,
        origin,
        services,
        service_base,
        mut stats,
        ..
    } = builder;
    files.templates = library.templates();
    let mut seen: HashSet<u64, crate::instance::BuildIdHasher> =
        HashSet::with_capacity_and_hasher(records.len() + service_base.len(), Default::default());
    seen.insert(root_uid);
    for (uid, _) in service_base.values() {
        seen.insert(*uid);
    }
    for record in services.values() {
        seen.insert(record.id);
    }
    let mut renumbered: HashMap<(String, u64), u64> = HashMap::new();
    for (index, record) in records.iter_mut().enumerate() {
        if !seen.insert(record.id) {
            let fresh = crate::instance::fresh_unique_id();
            files.warnings.push(format!(
                "{}: {} has the same id as an instance in another file; it was given a new one",
                origin[index],
                encode_id(record.id)
            ));
            files.pending.insert(origin[index].clone());
            renumbered.insert((origin[index].clone(), record.id), fresh);
            record.id = fresh;
            record.props.insert(
                crate::serialize::props::UNIQUE_ID_PROP,
                PropVal::String(crate::serialize::props::encode_unique_id(fresh)),
            );
            seen.insert(fresh);
        }
    }
    if !renumbered.is_empty() {
        for (index, record) in records.iter_mut().enumerate() {
            let file = &origin[index];
            if let Some(parent) = record.parent
                && let Some(fresh) = renumbered.get(&(file.clone(), parent))
            {
                record.parent = Some(*fresh);
            }
            for value in record.props.values_mut() {
                if let PropVal::Ref(Some(target)) = value
                    && let Some(fresh) = renumbered.get(&(file.clone(), *target))
                {
                    *value = PropVal::Ref(Some(*fresh));
                }
            }
        }
    }

    if options.strict {
        use rayon::prelude::*;
        let unkept: Vec<String> = records
            .par_iter()
            .enumerate()
            .flat_map_iter(|(index, record)| {
                let owner = match record.props.get("Name") {
                    Some(PropVal::String(name)) => name.clone(),
                    _ => encode_id(record.id),
                };
                crate::serialize::json::unkept_props(record)
                    .into_iter()
                    .map(|name| {
                        format!(
                            "{}: {owner}: {} has no {name}; a write would drop it",
                            origin[index],
                            {
                                let class = &record.class;
                                let vowel = class.starts_with(['A', 'E', 'I', 'O', 'U']);
                                format!("{} {class}", if vowel { "an" } else { "a" })
                            }
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        files.warnings.extend(unkept);
    }
    let source_store;
    let source: &dyn BlobSource = match options.blobs {
        Some(source) => source,
        None => {
            source_store = BlobStore::of_project(root);
            &source_store
        }
    };
    let mut read_blobs = HashMap::new();
    let lazy_store = (options.blobs.is_none()
        && crate::blobs::project_dir().is_some_and(|dir| same_dir(&dir, root)))
    .then(|| BlobStore::of_project(root));
    crate::serialize::json::resolve_blobs_with(
        &mut records,
        source,
        &mut read_blobs,
        lazy_store.as_ref(),
    )
    .map_err(LayoutError::Blob)?;
    let mut service_records: Vec<PropRecord> =
        services.values().map(PropRecord::clone_record).collect();
    resolve_blobs(&mut service_records, source, &mut read_blobs).map_err(LayoutError::Blob)?;

    let mut arena_of: HashMap<u64, InstanceId, crate::instance::BuildIdHasher> =
        HashMap::with_capacity_and_hasher(records.len() + base_records.len(), Default::default());
    arena_of.insert(root_uid, data_model);
    let mut next = base_records
        .iter()
        .map(|record| record.id)
        .max()
        .unwrap_or(0)
        + 1;
    let base_by_name: HashMap<&str, InstanceId> = base_records
        .iter()
        .filter(|record| record.parent == Some(data_model))
        .map(|record| (record.name.as_str(), record.id))
        .collect();
    for (name, (uid, _)) in &service_base {
        if let Some(id) = base_by_name.get(name.as_str()) {
            let uid = services.get(name).map_or(*uid, |record| record.id);
            arena_of.insert(uid, *id);
        }
    }
    for record in &records {
        arena_of.insert(record.id, next);
        next += 1;
    }
    stats.instances = records.len();
    let resolve = |uid: u64| arena_of.get(&uid).copied();
    {
        use rayon::prelude::*;
        let dangling: Vec<String> = records
            .par_iter()
            .chain(service_records.par_iter())
            .with_min_len(256)
            .flat_map_iter(|record| {
                record
                    .props
                    .iter()
                    .filter_map(|(name, value)| match value {
                        PropVal::Ref(Some(target)) if resolve(*target).is_none() => {
                            let owner = match record.props.get("Name") {
                                Some(PropVal::String(name)) => name.clone(),
                                _ => encode_id(record.id),
                            };
                            Some(format!(
                                "{owner}.{name} names {}, which the place does not have",
                                encode_id(*target)
                            ))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        files.warnings.extend(dangling);
    }
    let overlays: HashMap<InstanceId, Record> = arena_records(service_records, &resolve)
        .into_iter()
        .map(|record| (record.id, record))
        .collect();
    let mut base: Vec<Record> = Vec::with_capacity(base_records.len());
    for mut record in base_records {
        if let Some(mut overlay) = overlays.get(&record.id).map(clone_record) {
            overlay.parent = record.parent;
            overlay.name = record.name.clone();
            record = overlay;
        } else if record.parent == Some(data_model) {
            record.unique_id = service_base.get(&record.name).map(|(uid, _)| *uid);
        } else if record.id == data_model {
            record.unique_id = Some(root_uid);
        }
        base.push(record);
    }
    let mut all = arena_records(records, &resolve);
    all.extend(base);
    if lazy_store.is_some() {
        let project: std::sync::Arc<Path> = std::sync::Arc::from(root);
        for record in &mut all {
            if let crate::place::Component::Object(object) = &mut record.component
                && let Some(geometry) = object.mesh_mut()
                && geometry.mesh_ref.is_some()
            {
                geometry.mesh_project = Some(std::sync::Arc::clone(&project));
            }
        }
    }
    let arena = crate::place::arena_from_records(all).map_err(LayoutError::Record)?;
    let mut world = World::from_instance_arena(options.context, arena)
        .map_err(|error| LayoutError::World(format!("{}: {error}", root.display())))?;
    world.settle_lighting_record();
    if let Some(uid) = files.root_uid {
        let world_root = world.world_root_id();
        let root = world
            .instances()
            .children(world_root)
            .into_iter()
            .find(|id| world.instances().unique_id(*id) == Some(uid));
        if let Some(root) = root {
            crate::scene::flat::flatten(world.instances_mut(), world_root, root);
        }
    }
    for node in world.instances().iter() {
        let Some(uid) = node.unique_id else { continue };
        match &node.component {
            crate::instance::InstanceComponent::Terrain(terrain) => {
                files
                    .terrain
                    .insert(uid, std::sync::Arc::new(terrain.field.clone()));
            }
            crate::instance::InstanceComponent::Foliage(foliage) => {
                files.foliage.insert(uid, Arc::clone(&foliage.cells));
            }
            _ => {}
        }
    }
    Ok((world, files, stats))
}

fn clone_record(record: &Record) -> Record {
    serde_json::from_value(serde_json::to_value(record).expect("records serialize"))
        .expect("records deserialize")
}

fn sorted_entries(directory: &Path) -> Result<Vec<PathBuf>, LayoutError> {
    Ok(sorted_entries_typed(directory)?
        .into_iter()
        .map(|(path, _)| path)
        .collect())
}

fn sorted_entries_typed(directory: &Path) -> Result<Vec<(PathBuf, bool)>, LayoutError> {
    let mut found = Vec::new();
    for entry in asterune_platform::fs::read_dir(directory).map_err(io(directory))? {
        let entry = entry.map_err(io(directory))?;
        let kind = entry.file_type().map_err(io(&entry.path()))?;
        if kind.is_symlink() {
            return Err(LayoutError::Layout(format!(
                "{} is a symbolic link; a project holds its files itself",
                entry.path().display()
            )));
        }
        found.push((entry.path(), kind.is_dir()));
    }
    found.sort();
    Ok(found)
}

fn read_text(
    path: &Path,
) -> Result<(Vec<u8>, Option<asterune_platform::fs::Metadata>), LayoutError> {
    use std::io::Read as _;
    let mut file = asterune_platform::fs::File::open(path).map_err(io(path))?;
    let meta = file.metadata().map_err(io(path))?;
    if meta.len() > MAX_TEXT_BYTES {
        return Err(LayoutError::Layout(format!(
            "{} is {} bytes, past the {MAX_TEXT_BYTES}-byte limit for a text file",
            path.display(),
            meta.len()
        )));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.read_to_end(&mut bytes).map_err(io(path))?;
    Ok((bytes, Some(meta)))
}

fn parse_file(path: &Path, bytes: &[u8]) -> Result<Json, LayoutError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| LayoutError::Layout(format!("{} is not UTF-8 text", path.display())))?;
    parse(text).map_err(|problem| {
        LayoutError::Scene(
            path.to_path_buf(),
            crate::serialize::json::SceneFileError {
                line: problem.line,
                message: problem.message,
            },
        )
    })
}

impl<'a> Builder<'a> {
    fn new(root: &'a Path, vfs: Vfs<'a>, project_id: &str, key: &str) -> Self {
        Self {
            root,
            vfs,
            files: SceneFiles {
                project_id: project_id.to_owned(),
                key: key.to_owned(),
                ..SceneFiles::default()
            },
            records: Vec::new(),
            origin: Vec::new(),
            scenes: Vec::new(),
            claimed: HashMap::new(),
            folders: HashMap::new(),
            services: BTreeMap::new(),
            service_base: HashMap::new(),
            stats: ReadStats::default(),
            ahead: HashMap::new(),
        }
    }

    fn read_main_scene(&mut self, key: &str, parent: u64) -> Result<(), LayoutError> {
        let scope = Scope::Scene(key.to_owned());
        let name = crate::scene::root_name(key);
        match locate_scene(&self.vfs, key)? {
            SceneAt::File(path) => {
                let rel = format!("{SCENES_DIRECTORY}/{key}.json");
                self.files.directory_scene = false;
                self.scenes.push(SceneJob {
                    path,
                    rel,
                    stem: name.to_owned(),
                    parent,
                    scope,
                    scene_root: true,
                });
            }
            SceneAt::Directory(directory) => {
                let rel = scope.directory();
                let file = directory.join(SCENE_FILE);
                let file_rel = join(&rel, SCENE_FILE);
                let (bytes, meta) = self.vfs.read(&file)?;
                self.note(&file_rel, &bytes, meta.as_ref());
                let mut json = parse_file(&file, &bytes)?;
                if json.get("children").is_some() {
                    return Err(LayoutError::Layout(format!(
                        "{}: a scene's {SCENE_FILE} holds its root's own record; its children are the files beside it",
                        file.display()
                    )));
                }
                self.take_scene_members(&mut json, &file)?;
                let derived = derived_id(&self.files.project_id, key, "");
                let mut mint = || derived;
                let read = read_object(
                    &json,
                    Some(&unescape_stem(name)),
                    Some(parent),
                    None,
                    &mut mint,
                    1,
                )
                .map_err(|error| LayoutError::Scene(file.clone(), error))?;
                let mut read = read;
                read.minted = false;
                let id = self.push(read, &file_rel);
                self.files.directory_scene = true;
                self.files.root_uid = Some(id);
                self.files.stored.insert(
                    id,
                    Stored {
                        path: rel.clone(),
                        storage: Storage::Directory,
                        scope: scope.clone(),
                    },
                );
                self.walk(&directory, &rel, "", id, &scope, 1)?;
            }
        }
        Ok(())
    }

    fn take_scene_members(&mut self, json: &mut Json, path: &Path) -> Result<(), LayoutError> {
        let Json::Object(members) = json else {
            return Ok(());
        };
        let mut about = None;
        let mut services = None;
        members.retain(|member| match member.key.as_str() {
            "about" => {
                about = Some(member.value.clone());
                false
            }
            "services" => {
                services = Some(member.value.clone());
                false
            }
            _ => true,
        });
        if let Some(about) = about {
            self.files.about = serde_json::from_str(&about.to_compact()).map_err(|error| {
                LayoutError::Layout(format!(
                    "{}: \"about\" has a title, summary, tags and meta: {error}",
                    path.display()
                ))
            })?;
        }
        if services.is_some() {
            return Err(LayoutError::Layout(format!(
                "{}: a scene keeps no \"services\": their settings are the project's \
                 (settings.json), and what the Audio service holds is in Audio/",
                path.display()
            )));
        }
        Ok(())
    }

    fn expand(&mut self, library: &Library<'_>) {
        if !self.records.iter().any(|record| {
            record
                .props
                .contains_key(crate::serialize::props::SCENE_RAW_PROP)
        }) {
            return;
        }
        let records = std::mem::take(&mut self.records);
        let origin = std::mem::take(&mut self.origin);
        let mut template_of = |key: &str| library.template(key);
        for (record, file) in records.into_iter().zip(origin) {
            if !record
                .props
                .contains_key(crate::serialize::props::SCENE_RAW_PROP)
            {
                self.records.push(record);
                self.origin.push(file);
                continue;
            }
            let expanded = crate::scene::expand::expand(
                vec![record],
                &mut template_of,
                &file,
                &mut self.files.warnings,
            );
            for record in expanded {
                self.records.push(record);
                self.origin.push(file.clone());
            }
        }
    }
}

impl Builder<'_> {
    fn note(&mut self, rel: &str, bytes: &[u8], meta: Option<&asterune_platform::fs::Metadata>) {
        self.files
            .files
            .insert(rel.to_owned(), Stamp::of(bytes, meta));
        self.stats.files += 1;
    }

    fn claim(&mut self, under_scope: &str, rel: &str) -> Result<(), LayoutError> {
        if let Some(other) = self.claimed.insert(under_scope.to_owned(), rel.to_owned()) {
            return Err(LayoutError::Layout(format!(
                "{rel} and {other} are the same instance; shared content and a place cannot both hold {under_scope}"
            )));
        }
        Ok(())
    }

    fn push(&mut self, read: ReadInstance, rel: &str) -> u64 {
        if read.minted {
            self.files.pending.insert(rel.to_owned());
        }
        let id = read.record.id;
        self.records.push(read.record);
        self.origin.push(rel.to_owned());
        id
    }

    fn read_service_init(
        &mut self,
        directory: &Path,
        rel: &str,
        service: &str,
        scope: &Scope,
        root_uid: u64,
    ) -> Result<(), LayoutError> {
        let path = directory.join(INIT_FILE);
        if !self.vfs.is_file(&path) {
            return Ok(());
        }
        let (bytes, meta) = self.vfs.read(&path)?;
        let file_rel = join(rel, INIT_FILE);
        self.claim(&join(service, INIT_FILE), &file_rel)?;
        self.note(&file_rel, &bytes, meta.as_ref());
        let json = parse_file(&path, &bytes)?;
        if json.get("children").is_some() {
            return Err(LayoutError::Layout(format!(
                "{}: a service's init.json holds its own properties; its children are the files beside it",
                path.display()
            )));
        }
        let (derived, baseline) = self
            .service_base
            .get(service)
            .cloned()
            .expect("a known service");
        let mut mint = || derived;
        let read = read_object(
            &json,
            Some(service),
            Some(root_uid),
            Some(&baseline),
            &mut mint,
            1,
        )
        .map_err(|error| LayoutError::Scene(path.clone(), error))?;
        if read.record.class != service_class_name(&baseline, service) {
            return Err(LayoutError::Layout(format!(
                "{}: holds a {}, and the directory is the {service} service",
                path.display(),
                read.record.class
            )));
        }
        self.files.stored.insert(
            read.record.id,
            Stored {
                path: rel.to_owned(),
                storage: Storage::Service,
                scope: scope.clone(),
            },
        );
        self.services.insert(service.to_owned(), read.record);
        Ok(())
    }

    fn walk(
        &mut self,
        directory: &Path,
        rel: &str,
        under_scope: &str,
        parent: u64,
        scope: &Scope,
        depth: usize,
    ) -> Result<(), LayoutError> {
        check_depth(directory, depth)?;
        let entries = self.vfs.list(directory)?;
        self.read_ahead(directory, &entries);
        for (path, is_dir) in entries {
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned)
            else {
                continue;
            };
            let entry_rel = join(rel, &file_name);
            let entry_under = join(under_scope, &file_name);
            if file_name == SCENE_FILE && depth == 1 && matches!(scope, Scope::Scene(_)) {
                continue;
            }
            match classify(&file_name, is_dir) {
                Entry::Scene { stem } => {
                    self.claim(&entry_under, &entry_rel)?;
                    self.scenes.push(SceneJob {
                        path,
                        rel: entry_rel,
                        stem,
                        parent,
                        scope: scope.clone(),
                        scene_root: false,
                    });
                }
                Entry::Script { stem, kind } => {
                    self.claim(&entry_under, &entry_rel)?;
                    let meta_name = meta_of(&file_name);
                    let id = self.read_script(
                        &path,
                        &entry_rel,
                        &directory.join(&meta_name),
                        &join(rel, &meta_name),
                        &unescape_stem(&stem),
                        kind,
                        parent,
                        scope,
                        &entry_rel,
                    )?;
                    self.files.stored.insert(
                        id,
                        Stored {
                            path: entry_rel,
                            storage: Storage::Script,
                            scope: scope.clone(),
                        },
                    );
                }
                Entry::Directory { stem } => {
                    let name = unescape_stem(&stem);
                    let init = directory_init(&self.vfs, &path)?;
                    let id = match init {
                        DirectoryInit::Script(kind) => {
                            self.claim(&entry_under, &entry_rel)?;
                            let script = init_script(kind);
                            let meta_name = meta_of(&script);
                            self.read_script(
                                &path.join(&script),
                                &join(&entry_rel, &script),
                                &path.join(&meta_name),
                                &join(&entry_rel, &meta_name),
                                &name,
                                kind,
                                parent,
                                scope,
                                &entry_rel,
                            )?
                        }
                        DirectoryInit::Json => {
                            self.claim(&entry_under, &entry_rel)?;
                            let init_path = path.join(INIT_FILE);
                            let init_rel = join(&entry_rel, INIT_FILE);
                            let (bytes, meta) = self.vfs.read(&init_path)?;
                            self.note(&init_rel, &bytes, meta.as_ref());
                            let json = parse_file(&init_path, &bytes)?;
                            if json.get("children").is_some() {
                                return Err(LayoutError::Layout(format!(
                                    "{}: a directory's init.json holds its own properties; its children are the files beside it",
                                    init_path.display()
                                )));
                            }
                            let derived = derived_id(
                                &self.files.project_id,
                                scope.id_scope(),
                                &entry_rel_under(scope, &entry_rel),
                            );
                            let mut mint = || derived;
                            let read =
                                read_object(&json, Some(&name), Some(parent), None, &mut mint, 1)
                                    .map_err(|error| LayoutError::Scene(init_path.clone(), error))?;
                            let id = self.push(read, &init_rel);
                            self.files.directories.insert(id);
                            id
                        }
                        DirectoryInit::Folder => match self.folders.get(&entry_under) {
                            Some(id) => *id,
                            None => {
                                let derived = derived_id(
                                    &self.files.project_id,
                                    scope.id_scope(),
                                    &entry_rel_under(scope, &entry_rel),
                                );
                                let mut object = Json::object();
                                object.push("class", Json::string("Folder"));
                                let mut mint = || derived;
                                let read = read_object(
                                    &object,
                                    Some(&name),
                                    Some(parent),
                                    None,
                                    &mut mint,
                                    1,
                                )
                                .map_err(|error| LayoutError::Scene(path.clone(), error))?;
                                let id = read.record.id;
                                self.records.push(read.record);
                                self.origin.push(entry_rel.clone());
                                self.folders.insert(entry_under.clone(), id);
                                id
                            }
                        },
                    };
                    self.files.stored.entry(id).or_insert(Stored {
                        path: entry_rel.clone(),
                        storage: Storage::Directory,
                        scope: scope.clone(),
                    });
                    self.walk(&path, &entry_rel, &entry_under, id, scope, depth + 1)?;
                }
                Entry::ConflictReport => self.files.warnings.push(format!(
                    "{entry_rel}: a merge left conflicts here (ours was kept); resolve them, then delete the report"
                )),
                Entry::Data | Entry::Init | Entry::Meta | Entry::Other => {}
            }
        }
        Ok(())
    }

    fn read_ahead(&mut self, directory: &Path, entries: &[(PathBuf, bool)]) {
        use rayon::prelude::*;
        let files: HashSet<&Path> = entries
            .iter()
            .filter(|(_, is_dir)| !is_dir)
            .map(|(path, _)| path.as_path())
            .collect();
        let mut wanted = Vec::new();
        for (path, is_dir) in entries {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if let Entry::Script { .. } = classify(name, *is_dir) {
                let meta = directory.join(meta_of(name));
                wanted.push(path.clone());
                if files.contains(meta.as_path()) {
                    wanted.push(meta);
                } else {
                    self.ahead.insert(meta, None);
                }
            }
        }
        let vfs = self.vfs;
        let read: Vec<_> = wanted
            .into_par_iter()
            .map(|path| {
                let bytes = vfs.read(&path);
                (path, Some(bytes))
            })
            .collect();
        self.ahead.extend(read);
    }

    fn read_file(
        &mut self,
        path: &Path,
    ) -> Result<(Vec<u8>, Option<asterune_platform::fs::Metadata>), LayoutError> {
        match self.ahead.remove(path) {
            Some(Some(read)) => read,
            _ => self.vfs.read(path),
        }
    }

    fn is_file(&self, path: &Path) -> bool {
        match self.ahead.get(path) {
            Some(read) => read.is_some(),
            None => self.vfs.is_file(path),
        }
    }

    fn read_script(
        &mut self,
        path: &Path,
        rel: &str,
        meta_path: &Path,
        meta_rel: &str,
        name: &str,
        kind: ScriptKind,
        parent: u64,
        scope: &Scope,
        identity_path: &str,
    ) -> Result<u64, LayoutError> {
        let (bytes, meta) = self.read_file(path)?;
        self.note(rel, &bytes, meta.as_ref());
        let source = String::from_utf8(bytes)
            .map_err(|_| LayoutError::Layout(format!("{} is not UTF-8 text", path.display())))?;
        let mut object = Json::object();
        let has_meta = self.is_file(meta_path);
        if !has_meta {
            self.ahead.remove(meta_path);
        }
        if has_meta {
            let (bytes, meta) = self.read_file(meta_path)?;
            self.note(meta_rel, &bytes, meta.as_ref());
            object = parse_file(meta_path, &bytes)?;
            for key in ["class", "children"] {
                if object.get(key).is_some() {
                    return Err(LayoutError::Layout(format!(
                        "{}: a script's meta file has no \"{key}\": the script file says it",
                        meta_path.display()
                    )));
                }
            }
        }
        let Json::Object(members) = &mut object else {
            return Err(LayoutError::Layout(format!(
                "{} is not an object",
                meta_path.display()
            )));
        };
        members.insert(
            0,
            Member {
                key: "class".into(),
                value: Json::string(super::names::class_of(kind).name()),
                line: 0,
            },
        );
        let derived = derived_id(
            &self.files.project_id,
            scope.id_scope(),
            &entry_rel_under(scope, identity_path),
        );
        let mut mint = || derived;
        let mut read = read_object(&object, Some(name), Some(parent), None, &mut mint, 1)
            .map_err(|error| LayoutError::Scene(meta_path.to_path_buf(), error))?;
        read.minted = false;
        read.record.props.insert("Source", PropVal::String(source));
        if let ScriptKind::Script(runs_on) = kind {
            read.record
                .props
                .insert("RunsOn", PropVal::Token(u32::from(runs_on)));
        }
        Ok(self.push(read, rel))
    }

    fn parse_scenes(&mut self, options: &ReadOptions<'_>) -> Result<(), LayoutError> {
        use rayon::prelude::*;
        let cache = options
            .cache
            .then(|| super::cache::ShardCache::open(self.root, &self.files.key.replace('/', "~")));
        let vfs = self.vfs;
        let jobs = std::mem::take(&mut self.scenes);
        struct Parsed {
            rel: String,
            stamp: Stamp,
            instances: Vec<ReadInstance>,
            data_files: Vec<(String, Stamp)>,
            from_cache: bool,
            warnings: Vec<String>,
            scene_members: Option<Json>,
        }
        let parsed: Vec<Result<Parsed, LayoutError>> = jobs
            .par_iter()
            .map(|job| {
                let cached = if !job.scene_root && !vfs.overlaid(&job.path) {
                    if let Some(cache) = cache.as_ref().filter(|cache| cache.has_entry(&job.rel)) {
                        let meta =
                            asterune_platform::fs::metadata(&job.path).map_err(io(&job.path))?;
                        cache.lookup(&job.rel, &meta)
                    } else {
                        None
                    }
                } else {
                    None
                };
                let name = unescape_stem(&job.stem);
                let mut scene_members = None;
                let (mut instances, stamp, from_cache) = match cached {
                    Some((stamp, records)) => (
                        records
                            .into_iter()
                            .map(|record| ReadInstance {
                                record,
                                minted: false,
                            })
                            .collect::<Vec<_>>(),
                        stamp,
                        true,
                    ),
                    None => {
                        let (bytes, meta) = vfs.read(&job.path)?;
                        let stamp = Stamp::of(&bytes, meta.as_ref());
                        let mut json = parse_file(&job.path, &bytes)?;
                        if job.scene_root
                            && let Json::Object(members) = &mut json
                        {
                            let mut taken = Json::object();
                            members.retain(|member| {
                                let scene = matches!(member.key.as_str(), "about" | "services");
                                if scene {
                                    taken.push(&member.key, member.value.clone());
                                }
                                !scene
                            });
                            scene_members = Some(taken);
                        }
                        let mut mint = crate::instance::fresh_unique_id;
                        let file = read_scene(&json, Some(&name), None, None, &mut mint)
                            .map_err(|error| LayoutError::Scene(job.path.clone(), error))?;
                        let minted = file.instances.iter().any(|read| read.minted);
                        if let Some(cache) = cache
                            .as_ref()
                            .filter(|_| meta.is_some() && !minted && !job.scene_root)
                        {
                            let records: Vec<&PropRecord> =
                                file.instances.iter().map(|read| &read.record).collect();
                            cache.store(&job.rel, &stamp, &records);
                        }
                        (file.instances, stamp, false)
                    }
                };
                if let Some(root) = instances.first_mut() {
                    root.record.parent = Some(job.parent);
                }
                let mut warnings = Vec::new();
                let data_files = read_data(
                    &vfs,
                    &job.path,
                    &job.rel,
                    &job.stem,
                    &mut instances,
                    &mut warnings,
                )?;
                Ok(Parsed {
                    rel: job.rel.clone(),
                    stamp,
                    instances,
                    data_files,
                    from_cache,
                    warnings,
                    scene_members,
                })
            })
            .collect();
        for (job, parsed) in jobs.iter().zip(parsed) {
            let mut parsed = parsed?;
            if let Some(mut members) = parsed.scene_members.take() {
                self.take_scene_members(&mut members, &job.path)?;
            }
            if parsed.from_cache {
                self.stats.cached += 1;
            } else {
                self.stats.parsed += 1;
            }
            self.stats.files += 1;
            self.files.files.insert(parsed.rel.clone(), parsed.stamp);
            self.files.warnings.extend(parsed.warnings);
            for (rel, stamp) in parsed.data_files {
                self.files.files.insert(rel, stamp);
            }
            let mut root_id = None;
            for read in parsed.instances {
                root_id.get_or_insert(read.record.id);
                self.push(read, &parsed.rel);
            }
            if job.scene_root {
                self.files.root_uid = root_id;
            }
            if let Some(root_id) = root_id {
                self.files.stored.insert(
                    root_id,
                    Stored {
                        path: job.rel.clone(),
                        storage: Storage::Scene,
                        scope: job.scope.clone(),
                    },
                );
            }
        }
        if let Some(cache) = cache {
            cache.save_index();
        }
        Ok(())
    }
}

pub(super) fn scope_of(rel: &str, key: &str) -> Scope {
    if rel.starts_with(&format!("{SCENES_DIRECTORY}/")) {
        Scope::Scene(key.to_owned())
    } else {
        Scope::Game
    }
}

pub(super) fn entry_rel_under(scope: &Scope, rel: &str) -> String {
    let prefix = format!("{}/", scope.directory());
    rel.strip_prefix(&prefix).unwrap_or(rel).to_owned()
}

fn service_class_name(_baseline: &PropMap, service: &str) -> String {
    crate::reflection::ReflectionRegistry::standard()
        .classes()
        .find(|class| class.service && class.name == service)
        .map_or_else(|| service.to_owned(), |class| class.name.to_owned())
}

enum DirectoryInit {
    Script(ScriptKind),
    Json,
    Folder,
}

fn directory_init(vfs: &Vfs<'_>, directory: &Path) -> Result<DirectoryInit, LayoutError> {
    let mut found = None;
    let mut count = 0;
    for kind in [
        ScriptKind::Script(crate::side::RUNS_ON_AUTO),
        ScriptKind::Script(crate::side::RUNS_ON_SERVER),
        ScriptKind::Script(crate::side::RUNS_ON_CLIENT),
        ScriptKind::Module,
        ScriptKind::Component,
        ScriptKind::System,
    ] {
        if vfs.is_file(&directory.join(init_script(kind))) {
            found = Some(DirectoryInit::Script(kind));
            count += 1;
        }
    }
    if vfs.is_file(&directory.join(INIT_FILE)) {
        found = Some(DirectoryInit::Json);
        count += 1;
    }
    if count > 1 {
        return Err(LayoutError::Layout(format!(
            "{} has more than one init file; a directory is one instance",
            directory.display()
        )));
    }
    Ok(found.unwrap_or(DirectoryInit::Folder))
}

fn read_data(
    vfs: &Vfs<'_>,
    scene: &Path,
    scene_rel: &str,
    stem: &str,
    instances: &mut [ReadInstance],
    warnings: &mut Vec<String>,
) -> Result<Vec<(String, Stamp)>, LayoutError> {
    let directory = scene.with_file_name(format!("{stem}.data"));
    let mut found = Vec::new();
    if !vfs.is_dir(&directory) {
        return Ok(found);
    }
    let data_rel = scene_rel
        .strip_suffix(".json")
        .map(|base| format!("{base}.data"))
        .unwrap_or_default();
    let by_id: HashMap<String, usize> = instances
        .iter()
        .enumerate()
        .map(|(index, read)| (encode_id(read.record.id), index))
        .collect();
    for (owner, _) in vfs.list(&directory)? {
        let Some(id_text) = owner
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        let Some(&index) = by_id.get(&id_text) else {
            warnings.push(format!(
                "{}: names no instance of {scene_rel}; its data is not read",
                join(&data_rel, &id_text)
            ));
            continue;
        };
        let class = instances[index].record.class.clone();
        let mut regions = Vec::new();
        let mut cells = Vec::new();
        for (file, _) in vfs.list(&owner)? {
            let Some(name) = file.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            let (bytes, meta) = vfs.read(&file).or_else(|_| {
                asterune_platform::fs::read(&file)
                    .map(|bytes| (bytes, asterune_platform::fs::metadata(&file).ok()))
                    .map_err(io(&file))
            })?;
            let rel = join(&join(&data_rel, &id_text), &name);
            if let Some(region) = data::parse_region_file(&name) {
                let body = data::decode_region(&bytes)
                    .map_err(|what| LayoutError::Layout(format!("{}: {what}", file.display())))?;
                regions.push((region, body));
            } else if let Some(cell) = data::parse_cell_file(&name) {
                let blob = data::decode_cell(&bytes)
                    .map_err(|what| LayoutError::Layout(format!("{}: {what}", file.display())))?;
                cells.push((cell, blob));
            } else {
                continue;
            }
            found.push((rel, Stamp::of(&bytes, meta.as_ref())));
        }
        let props = &mut instances[index].record.props;
        if class == ClassId::Terrain.name() && !regions.is_empty() {
            regions.sort_by_key(|(region, _)| *region);
            let parts: Vec<Vec<u8>> = regions.into_iter().map(|(_, body)| body).collect();
            props.insert(
                "Ground",
                PropVal::Blob(Arc::from(data::field_bytes(&parts))),
            );
        }
        if class == ClassId::Foliage.name() && !cells.is_empty() {
            cells.sort_by_key(|(cell, _)| *cell);
            props.insert(
                "FoliageCells",
                PropVal::Blob(Arc::from(data::cells_bytes(&cells))),
            );
        }
    }
    Ok(found)
}

pub fn read_scope_scripts(
    root: &Path,
    scope: &Scope,
) -> Result<Vec<(String, String)>, LayoutError> {
    fn walk(
        directory: &Path,
        prefix: &str,
        out: &mut Vec<(String, String)>,
    ) -> Result<(), LayoutError> {
        for path in sorted_entries(directory)? {
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned)
            else {
                continue;
            };
            let is_dir = asterune_platform::fs::is_dir(&path);
            match classify(&file_name, is_dir) {
                Entry::Script { stem, .. } => {
                    let (bytes, _) = read_text(&path)?;
                    out.push((
                        join(prefix, &unescape_stem(&stem)),
                        String::from_utf8_lossy(&bytes).into_owned(),
                    ));
                }
                Entry::Directory { stem } => {
                    let here = join(prefix, &unescape_stem(&stem));
                    let disk = Vfs {
                        root: directory_root(&path),
                        overlay: None,
                        prefix: "",
                    };
                    if let Ok(DirectoryInit::Script(kind)) = directory_init(&disk, &path) {
                        let (bytes, _) = read_text(&path.join(init_script(kind)))?;
                        out.push((here.clone(), String::from_utf8_lossy(&bytes).into_owned()));
                    }
                    walk(&path, &here, out)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    match scope {
        Scope::Game => {
            for name in super::GAME_ROOTS {
                let directory = root.join(name);
                if asterune_platform::fs::is_dir(&directory) {
                    walk(&directory, name, &mut out)?;
                }
            }
        }
        Scope::Scene(_) => {
            let directory = root.join(scope.directory());
            if asterune_platform::fs::is_dir(&directory) {
                walk(&directory, "", &mut out)?;
            }
        }
    }
    Ok(out)
}

fn directory_root(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}

pub struct ChangedScenes {
    pub arena: crate::instance::InstanceArena,
    pub roots: Vec<(u64, u64)>,
    pub files: SceneFiles,
}

pub fn read_changed_scenes(
    root: &Path,
    files: &SceneFiles,
    changed: &[String],
) -> Result<Option<ChangedScenes>, LayoutError> {
    let scene_scope = Scope::Scene(files.key.clone());
    let scene_prefix = format!("{}/", scene_scope.directory());
    let scene_root_file = format!("{SCENES_DIRECTORY}/{}.json", files.key);
    let instanced: HashSet<&str> = files
        .templates
        .values()
        .flat_map(|template| template.files.keys().map(String::as_str))
        .collect();
    let by_path: HashMap<&str, (u64, &Stored)> = files
        .stored
        .iter()
        .map(|(uid, stored)| (stored.path.as_str(), (*uid, stored)))
        .collect();
    enum Read {
        Scene,
        Script,
    }
    let mut wanted: BTreeMap<String, Read> = BTreeMap::new();
    for rel in changed {
        let game = super::GAME_ROOTS
            .iter()
            .any(|name| rel.starts_with(&format!("{name}/")));
        let readable = (rel.starts_with(&scene_prefix) || game)
            && *rel != scene_root_file
            && !instanced.contains(rel.as_str());
        if !readable {
            return Ok(None);
        }
        if let Some(at) = rel.find(".data/") {
            wanted.insert(format!("{}.json", &rel[..at]), Read::Scene);
            continue;
        }
        let Some(file_name) = rel.rsplit('/').next() else {
            return Ok(None);
        };
        if file_name.starts_with("init.") || file_name == SCENE_FILE {
            return Ok(None);
        }
        match classify(file_name, false) {
            Entry::Scene { .. } => {
                wanted.insert(rel.clone(), Read::Scene);
            }
            Entry::Script { .. } => {
                wanted.insert(rel.clone(), Read::Script);
            }
            Entry::Meta => {
                let script = format!("{}.astra", rel.trim_end_matches(".meta.json"));
                wanted.insert(script, Read::Script);
            }
            _ => return Ok(None),
        }
    }
    let vfs = Vfs {
        root,
        overlay: None,
        prefix: "",
    };
    let mut next = files.clone();
    let mut records: Vec<PropRecord> = Vec::new();
    let mut roots = Vec::new();
    for (rel, read) in &wanted {
        let scope = scope_of(rel, &files.key);
        let Some((directory, file_name)) = rel.rsplit_once('/') else {
            return Ok(None);
        };
        let parent_uid = match by_path
            .get(directory)
            .filter(|(_, stored)| matches!(stored.storage, Storage::Directory | Storage::Service))
        {
            Some((uid, _)) => *uid,
            None => {
                let Some(service) = Some(directory)
                    .filter(|name| scope == Scope::Game && super::GAME_ROOTS.contains(name))
                else {
                    return Ok(None);
                };
                let elsewhere = by_path
                    .get(service)
                    .filter(|(_, stored)| stored.storage == Storage::Service)
                    .map(|(uid, _)| *uid);
                elsewhere.unwrap_or_else(|| derived_id(&files.project_id, "", service))
            }
        };
        let path = root.join(rel);
        next.stored.retain(|_, stored| stored.path != *rel);
        next.files.remove(rel);
        next.pending.remove(rel);
        match read {
            Read::Scene => {
                let stem = file_name.strip_suffix(".json").unwrap_or(file_name);
                let data_prefix = format!("{}.data/", rel.trim_end_matches(".json"));
                let old_data: Vec<String> = next
                    .files
                    .range(data_prefix.clone()..)
                    .take_while(|(path, _)| path.starts_with(&data_prefix))
                    .map(|(path, _)| path.clone())
                    .collect();
                for path in old_data {
                    next.files.remove(&path);
                }
                let Ok(bytes) = asterune_platform::fs::read(&path) else {
                    continue;
                };
                let meta = asterune_platform::fs::metadata(&path).ok();
                next.files
                    .insert(rel.clone(), Stamp::of(&bytes, meta.as_ref()));
                let json = parse_file(&path, &bytes)?;
                let mut mint = crate::instance::fresh_unique_id;
                let name = unescape_stem(stem);
                let mut file = read_scene(&json, Some(&name), None, None, &mut mint)
                    .map_err(|error| LayoutError::Scene(path.clone(), error))?;
                let Some(first) = file.instances.first() else {
                    continue;
                };
                let root_uid = first.record.id;
                if file.instances.iter().any(|read| read.minted) {
                    next.pending.insert(rel.clone());
                }
                let mut warnings = Vec::new();
                for (data, stamp) in
                    read_data(&vfs, &path, rel, stem, &mut file.instances, &mut warnings)?
                {
                    next.files.insert(data, stamp);
                }
                next.warnings.extend(warnings);
                next.stored.insert(
                    root_uid,
                    Stored {
                        path: rel.clone(),
                        storage: Storage::Scene,
                        scope: scope.clone(),
                    },
                );
                roots.push((root_uid, parent_uid));
                records.extend(file.instances.into_iter().map(|read| read.record));
            }
            Read::Script => {
                let Entry::Script { stem, kind } = classify(file_name, false) else {
                    return Ok(None);
                };
                let meta_name = meta_of(file_name);
                let meta_rel = join(directory, &meta_name);
                next.files.remove(&meta_rel);
                if !asterune_platform::fs::is_file(&path) {
                    continue;
                }
                let mut builder = Builder::new(root, vfs, &files.project_id, &files.key);
                let uid = builder.read_script(
                    &path,
                    rel,
                    &root.join(&meta_rel),
                    &meta_rel,
                    &unescape_stem(&stem),
                    kind,
                    parent_uid,
                    &scope,
                    rel,
                )?;
                next.files.extend(builder.files.files);
                next.stored.insert(
                    uid,
                    Stored {
                        path: rel.clone(),
                        storage: Storage::Script,
                        scope: scope.clone(),
                    },
                );
                roots.push((uid, parent_uid));
                records.extend(builder.records);
            }
        }
    }
    if records.iter().any(|record| {
        record
            .props
            .contains_key(crate::serialize::props::SCENE_RAW_PROP)
    }) {
        let mut missing = false;
        let mut template_of = |key: &str| {
            files.templates.get(key).cloned().ok_or_else(|| {
                missing = true;
                format!("{key} is not read yet")
            })
        };
        let mut warnings = Vec::new();
        records = crate::scene::expand::expand(records, &mut template_of, "", &mut warnings);
        if missing {
            return Ok(None);
        }
        next.warnings.extend(warnings);
    }
    let store = BlobStore::of_project(root);
    let lazy = crate::blobs::project_dir().is_some_and(|dir| same_dir(&dir, root));
    let mut read_blobs = HashMap::new();
    crate::serialize::json::resolve_blobs_with(
        &mut records,
        &store,
        &mut read_blobs,
        lazy.then_some(&store),
    )
    .map_err(LayoutError::Blob)?;
    let arena_of: HashMap<u64, InstanceId> = records
        .iter()
        .enumerate()
        .map(|(index, record)| (record.id, index as InstanceId + 1))
        .collect();
    let file_roots: HashSet<u64> = roots.iter().map(|(uid, _)| *uid).collect();
    for record in &mut records {
        if file_roots.contains(&record.id) {
            record.parent = None;
        }
    }
    let outside: std::sync::Mutex<HashMap<u64, InstanceId>> = Default::default();
    let next_stand_in = std::sync::atomic::AtomicU64::new(records.len() as u64 + 1);
    let resolve = |uid: u64| -> Option<InstanceId> {
        if let Some(id) = arena_of.get(&uid) {
            return Some(*id);
        }
        let mut outside = outside
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Some(*outside.entry(uid).or_insert_with(|| {
            next_stand_in.fetch_add(1, std::sync::atomic::Ordering::Relaxed) as InstanceId
        }))
    };
    let mut all = arena_records(records, &resolve);
    let outside = outside
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let stand_ins: Vec<PropRecord> = outside
        .keys()
        .map(|uid| {
            let mut props = PropMap::new();
            props.insert("Name", PropVal::String(encode_id(*uid)));
            props.insert(
                crate::serialize::props::UNIQUE_ID_PROP,
                PropVal::String(crate::serialize::props::encode_unique_id(*uid)),
            );
            PropRecord {
                id: *uid,
                class: ClassId::Folder.name().to_owned(),
                parent: None,
                props,
            }
        })
        .collect();
    all.extend(arena_records(stand_ins, &|uid| outside.get(&uid).copied()));
    if lazy {
        let project: std::sync::Arc<Path> = std::sync::Arc::from(root);
        for record in &mut all {
            if let crate::place::Component::Object(object) = &mut record.component
                && let Some(geometry) = object.mesh_mut()
                && geometry.mesh_ref.is_some()
            {
                geometry.mesh_project = Some(std::sync::Arc::clone(&project));
            }
        }
    }
    let arena = crate::place::arena_from_records(all).map_err(LayoutError::Record)?;
    for node in arena.iter() {
        let Some(uid) = node.unique_id else { continue };
        match &node.component {
            crate::instance::InstanceComponent::Terrain(terrain) => {
                next.terrain.insert(uid, Arc::new(terrain.field.clone()));
            }
            crate::instance::InstanceComponent::Foliage(foliage) => {
                next.foliage.insert(uid, Arc::clone(&foliage.cells));
            }
            _ => {}
        }
    }
    Ok(Some(ChangedScenes {
        arena,
        roots,
        files: next,
    }))
}

pub fn package_project_id(name: &str) -> String {
    format!("package.{}", name.trim_start_matches('@').replace('/', "."))
}
