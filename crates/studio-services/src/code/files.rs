use asterune_platform::fs;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};

pub const CODE_BASE: u64 = 1 << 48;

pub fn debug_uid(relative: &str) -> u64 {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(relative.as_bytes());
    let mut bytes = [0u8; 8];
    bytes[..6].copy_from_slice(&hash[..6]);
    RUST_UID | u64::from_le_bytes(bytes)
}

pub const RUST_UID: u64 = 1 << 62;

pub fn is_code(id: u64) -> bool {
    (CODE_BASE..CODE_BASE * 2).contains(&id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Package,
    Module,
    Folder,
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Shared,
    Client,
    Server,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: u64,
    pub name: String,
    /// Relative to the project, with `/`.
    pub path: String,
    pub depth: usize,
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    pub editable: bool,
    pub parent: bool,
    pub expanded: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub folder: bool,
}

#[derive(Default)]
pub struct CodeFiles {
    root: PathBuf,
    packages: Vec<PathBuf>,
    ids: HashMap<PathBuf, u64>,
    paths: HashMap<u64, PathBuf>,
    next: u64,
}

fn skipped(name: &str) -> bool {
    (name.starts_with('.') && !matches!(name, ".cargo" | ".rustfmt.toml" | ".clippy.toml"))
        || name == "target"
}

const PROJECT_FILES: &[&str] = &[
    "Cargo.toml",
    "rust-toolchain.toml",
    "rust-toolchain",
    "rustfmt.toml",
    ".rustfmt.toml",
    "clippy.toml",
    ".clippy.toml",
    ".cargo/config.toml",
];

pub fn is_folder_module(text: &str) -> bool {
    let mut in_install = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if in_install {
            if line == "}" {
                in_install = false;
            } else if !(line == "Ok(())"
                || line == "let _ = app;"
                || (line.ends_with("::install(app)?;") && !line.contains(' ')))
                && !line.starts_with("#[cfg")
            {
                return false;
            }
            continue;
        }
        let declaration = line
            .trim_start_matches("pub(crate) ")
            .trim_start_matches("pub ");
        if line.starts_with("use ")
            || line.starts_with("#[cfg")
            || (declaration.starts_with("mod ") && declaration.ends_with(';'))
        {
            continue;
        }
        if line.starts_with("pub fn install(") && line.ends_with('{') {
            in_install = true;
            continue;
        }
        return false;
    }
    true
}

const EDITABLE: &[&str] = &["rs", "toml", "md", "txt", "json", "wgsl", "ron", "lock"];

pub fn is_module(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "rs")
        && path
            .ancestors()
            .skip(1)
            .any(|folder| folder.file_name().is_some_and(|name| name == "src"))
}

fn editable(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| EDITABLE.contains(&extension))
}

fn snake_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let mut previous: Option<char> = None;
    for c in name.chars() {
        if c == ' ' || c == '-' || c == '_' {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
        } else if c.is_uppercase() {
            if previous.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit())
                && !out.ends_with('_')
            {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
        previous = Some(c);
    }
    out.trim_end_matches('_').to_owned()
}

pub fn module_name(name: &str) -> Result<String> {
    let name = snake_case(name.trim().trim_end_matches(".rs"));
    let mut chars = name.chars();
    let starts = chars
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic());
    if !starts || !chars.all(|c| c == '_' || c.is_ascii_alphanumeric()) || name == "_" {
        bail!(
            "invalid module name {name:?}: expected ASCII letters, digits, and '_', not starting with a digit"
        );
    }
    const KEYWORDS: &[&str] = &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
        "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
        "true", "type", "unsafe", "use", "where", "while", "abstract", "become", "box", "do",
        "final", "macro", "override", "priv", "typeof", "unsized", "virtual", "yield", "try",
        "gen", "lib", "main", "mod_rs",
    ];
    if KEYWORDS.contains(&name.as_str()) {
        bail!("invalid module name {name:?}: reserved Rust keyword");
    }
    Ok(name)
}

impl CodeFiles {
    pub fn new(root: &Path, package: &str) -> Self {
        Self {
            root: root.to_path_buf(),
            packages: workspace_packages(root, package),
            ..Self::default()
        }
    }

    pub fn rediscover(&mut self) {
        let package = self.packages[0]
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.packages = workspace_packages(&self.root, &package);
    }

    pub fn package(&self) -> &Path {
        &self.packages[0]
    }

    pub fn id(&mut self, path: &Path) -> u64 {
        if let Some(id) = self.ids.get(path) {
            return *id;
        }
        let id = CODE_BASE + self.next;
        self.next += 1;
        self.ids.insert(path.to_path_buf(), id);
        self.paths.insert(id, path.to_path_buf());
        id
    }

    pub fn path(&self, id: u64) -> Option<&Path> {
        self.paths.get(&id).map(PathBuf::as_path)
    }

    pub fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    }

    pub fn locate(&mut self, file: &Path) -> Option<u64> {
        let candidates: Vec<PathBuf> = if file.is_absolute() {
            vec![file.to_path_buf()]
        } else {
            std::iter::once(self.root.join(file))
                .chain(self.packages.iter().map(|package| package.join(file)))
                .collect()
        };
        let root = asterune_fs::canonicalize(&self.root).ok()?;
        for candidate in candidates {
            let Ok(found) = asterune_fs::canonicalize(&candidate) else {
                continue;
            };
            if let Ok(inside) = found.strip_prefix(&root) {
                let path = self.root.join(inside);
                if fs::is_file(&path) {
                    return Some(self.id(&path));
                }
            }
        }
        None
    }

    pub fn rows(&mut self, open: &[u64], closed: &[u64]) -> Vec<Row> {
        let shown = Shown { open, closed };
        let mut rows = Vec::new();
        let packages = self.packages.clone();
        for package in packages {
            if !fs::is_file(package.join("Cargo.toml")) {
                continue;
            }
            let id = self.id(&package);
            let expanded = shown.expanded(id, true);
            rows.push(Row {
                id,
                name: package
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path: self.relative(&package),
                depth: 0,
                kind: Kind::Package,
                side: side_of_package(&package),
                editable: false,
                parent: true,
                expanded,
                folder: false,
            });
            if expanded {
                self.folder(&package, 1, None, &shown, &mut rows);
            }
        }
        for name in PROJECT_FILES {
            let path = self.root.join(name);
            if !fs::is_file(&path) {
                continue;
            }
            let id = self.id(&path);
            rows.push(Row {
                id,
                name: (*name).to_owned(),
                path: self.relative(&path),
                depth: 0,
                kind: Kind::File,
                side: None,
                editable: editable(&path),
                parent: false,
                expanded: false,
                folder: false,
            });
        }
        rows
    }

    fn folder(
        &mut self,
        folder: &Path,
        depth: usize,
        side: Option<Side>,
        shown: &Shown<'_>,
        rows: &mut Vec<Row>,
    ) {
        let Ok(read) = fs::read_dir(folder) else {
            return;
        };
        let mut entries: BTreeMap<String, (Option<PathBuf>, Option<PathBuf>)> = BTreeMap::new();
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if skipped(&name) {
                continue;
            }
            let path = entry.path();
            if fs::is_dir(&path) {
                entries.entry(name).or_default().1 = Some(path);
            } else if let Some(stem) = name.strip_suffix(".rs") {
                entries.entry(stem.to_owned()).or_default().0 = Some(path);
            } else {
                entries.entry(name).or_default().0 = Some(path);
            }
        }
        let mut ordered: Vec<(String, Option<PathBuf>, Option<PathBuf>)> = entries
            .into_iter()
            .map(|(name, (file, dir))| (name, file, dir))
            .collect();
        ordered.sort_by_key(|(name, file, dir)| {
            let rank = match (name.as_str(), file, dir) {
                ("Cargo.toml", ..) => 0,
                ("src", None, Some(_)) => 1,
                ("lib" | "main", Some(file), _) if is_module(file) => 3,
                ("shared" | "client" | "server", Some(file), _) if is_module(file) => 4,
                (_, Some(file), _) if is_module(file) => 5,
                (_, None, Some(_)) => 2,
                _ => 6,
            };
            (rank, name.clone())
        });
        for (name, file, dir) in ordered {
            let module = file.as_ref().is_some_and(|file| is_module(file));
            let side = side.or_else(|| match name.as_str() {
                "shared" if module || dir.is_some() => Some(Side::Shared),
                "client" if module || dir.is_some() => Some(Side::Client),
                "server" if module || dir.is_some() => Some(Side::Server),
                _ => None,
            });
            let path = file
                .clone()
                .or_else(|| dir.clone())
                .expect("one of the two");
            let id = self.id(&path);
            let has_rows = dir
                .as_ref()
                .is_some_and(|dir| fs::read_dir(dir).is_ok_and(|mut read| read.next().is_some()));
            let expanded = has_rows && shown.expanded(id, name == "src");
            let label = match &file {
                Some(file) => file
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or(name.clone()),
                None => name.clone(),
            };
            rows.push(Row {
                id,
                name: label,
                path: self.relative(&path),
                depth,
                kind: if module {
                    Kind::Module
                } else if file.is_some() {
                    Kind::File
                } else {
                    Kind::Folder
                },
                side: if module || dir.is_some() { side } else { None },
                editable: file.as_ref().is_some_and(|file| editable(file)),
                parent: has_rows,
                expanded,
                folder: module
                    && !matches!(
                        name.as_str(),
                        "lib" | "main" | "shared" | "client" | "server"
                    )
                    && file
                        .as_ref()
                        .and_then(|file| fs::read_to_string(file).ok())
                        .is_some_and(|text| is_folder_module(&text)),
            });
            if expanded && let Some(dir) = dir {
                self.folder(&dir, depth + 1, side, shown, rows);
            }
        }
    }

    pub fn sources(&mut self) -> Vec<(u64, String, PathBuf)> {
        fn walk(folder: &Path, found: &mut Vec<PathBuf>) {
            let Ok(read) = fs::read_dir(folder) else {
                return;
            };
            for entry in read.flatten() {
                let name = entry.file_name();
                if skipped(&name.to_string_lossy()) {
                    continue;
                }
                let path = entry.path();
                if fs::is_dir(&path) {
                    walk(&path, found);
                } else if editable(&path) && path.extension().is_some_and(|e| e != "lock") {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        for package in self.packages.clone() {
            walk(&package, &mut found);
        }
        found.sort();
        found
            .into_iter()
            .map(|path| (self.id(&path), self.relative(&path), path))
            .collect()
    }

    pub fn save(&self, id: u64, text: &str) -> Result<PathBuf> {
        let path = self.path(id).ok_or_else(|| anyhow!("no such file"))?;
        if !fs::is_file(path) {
            bail!("file no longer exists: {}", self.relative(path));
        }
        crate::atomic_file::write(path, text.as_bytes())?;
        Ok(path.to_path_buf())
    }

    pub fn create_module(&mut self, parent: u64, name: &str) -> Result<u64> {
        self.create(parent, name, new_module)
    }

    pub fn create_folder(&mut self, parent: u64, name: &str) -> Result<u64> {
        let at = self
            .path(parent)
            .ok_or_else(|| anyhow!("no such folder"))?
            .to_path_buf();
        if self.insertion(&at).is_err() && fs::is_dir(&at) {
            let name = name.trim();
            if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
                bail!("invalid folder name {name:?}");
            }
            let folder = at.join(name);
            if fs::exists(&folder) {
                bail!("folder {name:?} already exists");
            }
            fs::create_dir_all(&folder)?;
            return Ok(self.id(&folder));
        }
        self.create(parent, name, new_folder)
    }

    fn create(&mut self, parent: u64, name: &str, text: fn(&str) -> String) -> Result<u64> {
        let name = module_name(name)?;
        let parent = self
            .path(parent)
            .ok_or_else(|| anyhow!("no such module"))?
            .to_path_buf();
        let (folder, owner) = self.insertion(&parent)?;
        let source = fs::read_to_string(&owner)?;
        let wired = declare(&source, &name);
        let file = folder.join(format!("{name}.rs"));
        if fs::exists(&file) || fs::exists(folder.join(&name).join("mod.rs")) {
            bail!("module {name:?} already exists");
        }
        fs::create_dir_all(&folder).with_context(|| folder.display().to_string())?;
        crate::atomic_file::write(&file, text(&name).as_bytes())?;
        if wired != source {
            crate::atomic_file::write(&owner, wired.as_bytes())?;
        }
        Ok(self.id(&file))
    }

    fn insertion(&self, parent: &Path) -> Result<(PathBuf, PathBuf)> {
        let (folder, owner) = if fs::is_file(parent) {
            if !is_module(parent) {
                bail!("select a Rust module or src directory to create a module");
            }
            let stem = parent
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            if matches!(stem.as_str(), "lib" | "main" | "mod") {
                (
                    parent.parent().map(Path::to_path_buf).unwrap_or_default(),
                    Some(parent.to_path_buf()),
                )
            } else {
                (parent.with_file_name(&stem), Some(parent.to_path_buf()))
            }
        } else if fs::is_file(parent.join("Cargo.toml"))
            || parent.file_name().is_some_and(|name| name == "src")
        {
            let src = if fs::is_file(parent.join("Cargo.toml")) {
                parent.join("src")
            } else {
                parent.to_path_buf()
            };
            let owner = [src.join("lib.rs"), src.join("main.rs")]
                .into_iter()
                .find(|file| fs::is_file(file));
            (src, owner)
        } else {
            let owner = [parent.with_extension("rs"), parent.join("mod.rs")]
                .into_iter()
                .find(|file| fs::is_file(file));
            (parent.to_path_buf(), owner)
        };
        let owner = owner.ok_or_else(|| {
            anyhow!("No parent module found here. Select a Rust module or a src directory")
        })?;
        Ok((folder, owner))
    }

    pub fn rename(&mut self, id: u64, name: &str) -> Result<u64> {
        let path = self
            .path(id)
            .ok_or_else(|| anyhow!("no such file"))?
            .to_path_buf();
        let module = path.extension().is_some_and(|e| e == "rs") && fs::is_file(&path);
        if !module {
            let name = name.trim();
            if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
                bail!("invalid file name {name:?}");
            }
            let to = path.with_file_name(name);
            if fs::exists(&to) {
                bail!("file {name:?} already exists");
            }
            fs::rename(&path, &to)?;
            self.forget(&path);
            return Ok(self.id(&to));
        }
        let old = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        if matches!(old.as_str(), "lib" | "main" | "mod") {
            bail!("cannot rename package entry file {old}.rs");
        }
        let name = module_name(name)?;
        let to = path.with_file_name(format!("{name}.rs"));
        let folder = path.with_file_name(&old);
        let to_folder = path.with_file_name(&name);
        if fs::exists(&to) || fs::exists(&to_folder) {
            bail!("module {name:?} already exists");
        }
        fs::rename(&path, &to)?;
        if fs::is_dir(&folder) {
            fs::rename(&folder, &to_folder)?;
        }
        if let Some(owner) = owner_of(&path) {
            let source = fs::read_to_string(&owner)?;
            let renamed = rename_declaration(&source, &old, &name);
            if renamed != source {
                crate::atomic_file::write(&owner, renamed.as_bytes())?;
            }
        }
        self.forget(&path);
        self.forget(&folder);
        Ok(self.id(&to))
    }

    #[cfg(test)]
    pub fn move_to_side(&mut self, id: u64, side: Side) -> Result<u64> {
        let owner = self.side_module(id, side)?;
        self.move_into(id, owner)
    }

    pub fn side_module(&mut self, id: u64, side: Side) -> Result<u64> {
        let path = self
            .path(id)
            .ok_or_else(|| anyhow!("no such module"))?
            .to_path_buf();
        let package = self
            .packages
            .iter()
            .find(|package| path.starts_with(package))
            .cloned()
            .ok_or_else(|| anyhow!("This module is outside the game's packages"))?;
        let side_name = match side {
            Side::Shared => "shared",
            Side::Client => "client",
            Side::Server => "server",
        };
        let owner = package.join("src").join(format!("{side_name}.rs"));
        if !fs::is_file(&owner) {
            bail!("The destination package has no {side_name}.rs entry point");
        }
        Ok(self.id(&owner))
    }

    pub fn move_into(&mut self, id: u64, parent: u64) -> Result<u64> {
        let path = self
            .path(id)
            .ok_or_else(|| anyhow!("no such module"))?
            .to_path_buf();
        if !(fs::is_file(&path) && path.extension().is_some_and(|e| e == "rs")) {
            bail!("Only Rust modules can be moved");
        }
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let entry = path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "src")
            && matches!(stem.as_str(), "shared" | "client" | "server");
        if matches!(stem.as_str(), "lib" | "main" | "mod") || entry {
            bail!("Cannot move the package entry file {stem}.rs");
        }
        let target = self
            .path(parent)
            .ok_or_else(|| anyhow!("no such module"))?
            .to_path_buf();
        let own_folder = path.with_file_name(&stem);
        if target == path || target.starts_with(&own_folder) {
            bail!("Cannot move a module into itself");
        }
        let (folder, owner) = self.insertion(&target)?;
        let to = folder.join(format!("{stem}.rs"));
        if to == path {
            return Ok(id);
        }
        let to_folder = folder.join(&stem);
        if fs::exists(&to) || fs::exists(&to_folder) {
            bail!("The destination already contains a module named {stem}");
        }
        let old_owner = owner_of(&path);
        fs::create_dir_all(&folder)?;
        fs::rename(&path, &to)?;
        if fs::is_dir(&own_folder) {
            fs::rename(&own_folder, &to_folder)?;
        }
        if let Some(old_owner) = old_owner {
            let source = fs::read_to_string(&old_owner)?;
            let removed = undeclare(&source, &stem);
            if removed != source {
                crate::atomic_file::write(&old_owner, removed.as_bytes())?;
            }
        }
        let source = fs::read_to_string(&owner)?;
        let wired = declare(&source, &stem);
        if wired != source {
            crate::atomic_file::write(&owner, wired.as_bytes())?;
        }
        self.forget(&path);
        self.forget(&own_folder);
        Ok(self.id(&to))
    }

    pub fn delete(&mut self, id: u64) -> Result<PathBuf> {
        let path = self
            .path(id)
            .ok_or_else(|| anyhow!("no such file"))?
            .to_path_buf();
        if self.packages.contains(&path) {
            bail!("Delete packages outside Studio");
        }
        let stamp = asterune_platform::time::SystemTime::now()
            .duration_since(asterune_platform::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        let aside = self.root.join(".asterune/deleted").join(stamp.to_string());
        let relative = path.strip_prefix(&self.root).unwrap_or(&path).to_path_buf();
        let target = aside.join(&relative);
        fs::create_dir_all(target.parent().unwrap_or(&aside))?;
        fs::rename(&path, &target)?;
        let module = path.extension().is_some_and(|e| e == "rs");
        if module {
            let stem = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            let folder = path.with_file_name(&stem);
            if fs::is_dir(&folder) {
                let target = aside.join(folder.strip_prefix(&self.root).unwrap_or(&folder));
                fs::rename(&folder, target)?;
            }
            if let Some(owner) = owner_of(&path) {
                let source = fs::read_to_string(&owner)?;
                let removed = undeclare(&source, &stem);
                if removed != source {
                    crate::atomic_file::write(&owner, removed.as_bytes())?;
                }
            }
            self.forget(&folder);
        }
        self.forget(&path);
        Ok(target)
    }

    pub fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(folder: &Path, found: &mut BTreeMap<PathBuf, Vec<u8>>) {
            let Ok(read) = fs::read_dir(folder) else {
                return;
            };
            for entry in read.flatten() {
                let name = entry.file_name();
                if skipped(&name.to_string_lossy()) {
                    continue;
                }
                let path = entry.path();
                if fs::is_dir(&path) {
                    walk(&path, found);
                } else if entry.metadata().is_ok_and(|meta| meta.len() <= 4 << 20)
                    && let Ok(bytes) = fs::read(&path)
                {
                    found.insert(path, bytes);
                }
            }
        }
        let mut found = BTreeMap::new();
        for package in &self.packages {
            walk(package, &mut found);
        }
        for file in ["Cargo.toml", "Cargo.lock"] {
            let path = self.root.join(file);
            if let Ok(bytes) = fs::read(&path) {
                found.insert(path, bytes);
            }
        }
        found
    }

    pub fn owner(&self, id: u64) -> Option<PathBuf> {
        owner_of(self.path(id)?)
    }

    pub fn moved(&mut self, path: &Path) {
        self.forget(path);
    }

    fn forget(&mut self, path: &Path) {
        let gone: Vec<PathBuf> = self
            .ids
            .keys()
            .filter(|known| known.starts_with(path))
            .cloned()
            .collect();
        for known in gone {
            if let Some(id) = self.ids.remove(&known) {
                self.paths.remove(&id);
            }
        }
    }
}

pub fn module_path(file: &Path) -> Option<(PathBuf, Vec<String>)> {
    let src = file
        .ancestors()
        .find(|folder| folder.file_name().is_some_and(|name| name == "src"))?
        .to_path_buf();
    let relative = file.strip_prefix(&src).ok()?;
    let mut parts: Vec<String> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    let last = parts.pop()?;
    let stem = last.strip_suffix(".rs")?.to_owned();
    if !(parts.is_empty() && matches!(stem.as_str(), "lib" | "main")) && stem != "mod" {
        parts.push(stem);
    }
    Some((src, parts))
}

pub type NotFixed = Vec<String>;

impl CodeFiles {
    pub fn rewrite_paths(
        &self,
        from: &Path,
        to: &Path,
        old_owner: Option<PathBuf>,
        moved: bool,
    ) -> Result<NotFixed> {
        let (Some((src, old)), Some((_, new))) = (module_path(from), module_path(to)) else {
            return Ok(Vec::new());
        };
        let new_name = new.last().cloned().unwrap_or_default();
        let old_scope = old_owner
            .as_ref()
            .map(
                |owner| match owner.file_stem().and_then(|stem| stem.to_str()) {
                    Some("lib" | "main" | "mod") => {
                        owner.parent().map(Path::to_path_buf).unwrap_or_default()
                    }
                    _ => owner.with_extension(""),
                },
            )
            .unwrap_or_default();
        let old_path = format!("crate::{}", old.join("::"));
        let new_path = format!("crate::{}", new.join("::"));
        let old_name = old.last().cloned().unwrap_or_default();
        let mut not_fixed = Vec::new();
        let mut files = Vec::new();
        let mut stack = vec![src.clone()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if fs::is_dir(&path) {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    files.push(path);
                }
            }
        }
        files.sort();
        let ident = |c: char| c.is_alphanumeric() || c == '_';
        let moved_folder = to.with_file_name(to.file_stem().unwrap_or_default());
        for file in files {
            let Ok(text) = fs::read_to_string(&file) else {
                continue;
            };
            let mut out = String::with_capacity(text.len());
            let mut rest = text.as_str();
            while let Some(at) = rest.find(&old_path) {
                let after = rest[at + old_path.len()..].chars().next();
                let before = rest[..at].chars().next_back();
                out.push_str(&rest[..at]);
                if after.is_some_and(ident) || before.is_some_and(ident) {
                    out.push_str(&old_path);
                } else {
                    out.push_str(&new_path);
                }
                rest = &rest[at + old_path.len()..];
            }
            out.push_str(rest);
            if out != text {
                crate::atomic_file::write(&file, out.as_bytes())?;
            }
            let ours = file == to || file.starts_with(&moved_folder);
            let in_scope = if moved {
                !ours && (Some(&file) == old_owner.as_ref() || file.starts_with(&old_scope))
            } else {
                true
            };
            for (number, line) in out.lines().enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                let names_old = code
                    .match_indices(&format!("{old_name}::"))
                    .any(|(at, _)| !code[..at].chars().next_back().is_some_and(ident));
                if in_scope && names_old && (moved || old_name != new_name) {
                    not_fixed.push(format!(
                        "{}:{}: still references {old_name}",
                        self.relative(&file),
                        number + 1
                    ));
                }
                if moved && ours && code.contains("super::") {
                    not_fixed.push(format!(
                        "{}:{}: super:: now refers to the new parent module",
                        self.relative(&file),
                        number + 1
                    ));
                }
            }
        }
        Ok(not_fixed)
    }
}

struct Shown<'a> {
    open: &'a [u64],
    closed: &'a [u64],
}

impl Shown<'_> {
    fn expanded(&self, id: u64, by_default: bool) -> bool {
        if self.closed.contains(&id) {
            false
        } else {
            by_default || self.open.contains(&id)
        }
    }
}

fn workspace_packages(root: &Path, package: &str) -> Vec<PathBuf> {
    let gameplay = root.join(package);
    let mut found: Vec<PathBuf> = Vec::new();
    let manifest = |dir: &Path| -> Option<toml_edit::DocumentMut> {
        fs::read_to_string(dir.join("Cargo.toml"))
            .ok()?
            .parse()
            .ok()
    };
    let strings = |item: Option<&toml_edit::Item>| -> Vec<String> {
        item.and_then(toml_edit::Item::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    if let Some(workspace) = manifest(root).and_then(|doc| doc.get("workspace").cloned()) {
        let excluded: Vec<PathBuf> = strings(workspace.get("exclude"))
            .iter()
            .map(|path| root.join(path))
            .collect();
        for member in strings(workspace.get("members")) {
            let matcher = globset::Glob::new(&member)
                .ok()
                .map(|glob| glob.compile_matcher());
            let base: PathBuf = member
                .split('/')
                .take_while(|part| !part.contains(['*', '?', '[']))
                .collect();
            if base.as_os_str().len() == member.len() {
                found.push(root.join(&member));
                continue;
            }
            let Some(matcher) = matcher else {
                continue;
            };
            let mut stack = vec![root.join(&base)];
            while let Some(dir) = stack.pop() {
                let Ok(read) = fs::read_dir(&dir) else {
                    continue;
                };
                for entry in read.flatten() {
                    let path = entry.path();
                    if !fs::is_dir(&path) || skipped(&entry.file_name().to_string_lossy()) {
                        continue;
                    }
                    if let Ok(relative) = path.strip_prefix(root)
                        && matcher.is_match(relative)
                    {
                        found.push(path.clone());
                    }
                    stack.push(path);
                }
            }
        }
        found.retain(|dir| !excluded.iter().any(|out| dir.starts_with(out)));
    } else {
        for part in ["shared", "client", "server"] {
            found.push(root.join(format!("{package}-{part}")));
        }
    }
    found.insert(0, gameplay.clone());
    let mut index = 0;
    while index < found.len() {
        let dir = found[index].clone();
        index += 1;
        let Some(doc) = manifest(&dir) else {
            continue;
        };
        for table in ["dependencies", "dev-dependencies", "build-dependencies"] {
            let Some(deps) = doc.get(table).and_then(toml_edit::Item::as_table_like) else {
                continue;
            };
            for (_, dependency) in deps.iter() {
                let Some(path) = dependency.get("path").and_then(toml_edit::Item::as_str) else {
                    continue;
                };
                let Ok(path) = asterune_fs::canonicalize(dir.join(path)) else {
                    continue;
                };
                let Ok(inside) = path
                    .strip_prefix(asterune_fs::canonicalize(root).unwrap_or(root.to_path_buf()))
                else {
                    continue;
                };
                found.push(root.join(inside));
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut packages: Vec<PathBuf> = found
        .into_iter()
        .filter(|dir| fs::is_file(dir.join("Cargo.toml")) || *dir == gameplay)
        .filter(|dir| seen.insert(dir.clone()))
        .collect();
    packages[1..].sort();
    packages
}

fn side_of_package(package: &Path) -> Option<Side> {
    let name = package.file_name()?.to_string_lossy();
    if name.ends_with("-shared") {
        Some(Side::Shared)
    } else if name.ends_with("-client") {
        Some(Side::Client)
    } else if name.ends_with("-server") {
        Some(Side::Server)
    } else {
        None
    }
}

fn owner_of(path: &Path) -> Option<PathBuf> {
    let folder = path.parent()?;
    if folder.file_name().is_some_and(|name| name == "src") {
        return [folder.join("lib.rs"), folder.join("main.rs")]
            .into_iter()
            .find(|file| fs::is_file(file) && file != path);
    }
    [folder.with_extension("rs"), folder.join("mod.rs")]
        .into_iter()
        .find(|file| fs::is_file(file) && file != path)
}

pub fn new_module(name: &str) -> String {
    format!(
        "//! {name}.\n\
         \n\
         use asterune::prelude::*;\n\
         \n\
         pub fn install(app: &mut App) -> Result {{\n\
         \x20   let _ = app;\n\
         \x20   Ok(())\n\
         }}\n"
    )
}

pub fn new_folder(name: &str) -> String {
    format!(
        "//! The {name} folder: the modules in it are declared and installed here.\n\
         \n\
         use asterune::prelude::*;\n\
         \n\
         pub fn install(app: &mut App) -> Result {{\n\
         \x20   let _ = app;\n\
         \x20   Ok(())\n\
         }}\n"
    )
}

pub fn declare(source: &str, name: &str) -> String {
    let mut lines: Vec<String> = source.lines().map(str::to_owned).collect();
    let declared = lines.iter().any(|line| is_declaration(line, name));
    if !declared {
        let items = top_level_items(&lines);
        let last = |prefixes: &[&str]| {
            items
                .iter()
                .rev()
                .find(|(start, _)| {
                    let line = lines[*start].trim_start();
                    prefixes.iter().any(|prefix| line.starts_with(prefix))
                })
                .map(|(start, end)| (*start, *end))
        };
        let after = last(&["mod ", "pub mod ", "pub(crate) mod "])
            .or_else(|| last(&["use ", "pub use ", "pub(crate) use "]));
        match after {
            Some((start, index)) => {
                let after_use = !lines[start].contains("mod ");
                let mut insert = vec![format!("mod {name};")];
                if after_use {
                    insert.insert(0, String::new());
                }
                for (offset, line) in insert.into_iter().enumerate() {
                    lines.insert(index + 1 + offset, line);
                }
            }
            None => {
                let first_code = lines
                    .iter()
                    .position(|line| !line.trim_start().starts_with("//!"))
                    .unwrap_or(lines.len());
                lines.insert(first_code, format!("mod {name};"));
                if first_code > 0 {
                    lines.insert(first_code, String::new());
                }
            }
        }
    }
    let call = format!("{name}::install(app)?;");
    if !lines.iter().any(|line| line.trim() == call)
        && let Some(start) = lines
            .iter()
            .position(|line| line.contains("fn install(") && line.contains("App"))
    {
        let body = lines[start..]
            .iter()
            .position(|line| line.trim() == "Ok(())")
            .map(|offset| start + offset);
        if let Some(ok) = body {
            let indent: String = lines[ok]
                .chars()
                .take_while(|c| c.is_whitespace())
                .collect();
            lines[start] = lines[start].replace("_app: &mut App", "app: &mut App");
            if ok > 0 && lines[ok - 1].trim() == "let _ = app;" {
                lines[ok - 1] = format!("{indent}{call}");
            } else {
                lines.insert(ok, format!("{indent}{call}"));
            }
        }
    }
    let mut out = lines.join("\n");
    if source.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn is_declaration(line: &str, name: &str) -> bool {
    let line = line.split_once("//").map_or(line, |(code, _)| code).trim();
    let line = line.strip_prefix("pub ").unwrap_or(line);
    let line = line.strip_prefix("pub(crate) ").unwrap_or(line);
    let Some(rest) = line.strip_prefix("mod ") else {
        return false;
    };
    rest.strip_suffix(';')
        .is_some_and(|declared| declared.trim() == name)
}

fn top_level_items(lines: &[String]) -> Vec<(usize, usize)> {
    let mut items = Vec::new();
    let mut depth = 0i32;
    let mut in_block_comment = false;
    let mut open: Option<usize> = None;
    for (index, line) in lines.iter().enumerate() {
        let starts_at_top = depth == 0 && !in_block_comment;
        let trimmed = line.trim_start();
        if starts_at_top
            && open.is_none()
            && !trimmed.is_empty()
            && !trimmed.starts_with("//")
            && !trimmed.starts_with("#[")
        {
            open = Some(index);
        }
        let mut ends = false;
        let mut chars = line.chars().peekable();
        let mut in_string = false;
        while let Some(c) = chars.next() {
            if in_block_comment {
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    in_block_comment = false;
                }
                continue;
            }
            if in_string {
                match c {
                    '\\' => {
                        chars.next();
                    }
                    '"' => in_string = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '/' if chars.peek() == Some(&'/') => break,
                '/' if chars.peek() == Some(&'*') => {
                    chars.next();
                    in_block_comment = true;
                }
                '"' => in_string = true,
                '\'' => {
                    let mut ahead = chars.clone();
                    match (ahead.next(), ahead.next()) {
                        (Some('\\'), _) => {
                            chars.next();
                            chars.next();
                            while chars.next_if(|c| *c != '\'').is_some() {}
                            chars.next();
                        }
                        (Some(_), Some('\'')) => {
                            chars.next();
                            chars.next();
                        }
                        _ => {}
                    }
                }
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        ends = true;
                    }
                }
                ';' if depth == 0 => ends = true,
                _ => {}
            }
        }
        if ends
            && depth == 0
            && let Some(start) = open.take()
        {
            items.push((start, index));
        }
    }
    items
}

pub fn undeclare(source: &str, name: &str) -> String {
    let call = format!("{name}::install(app)?;");
    let mut out: Vec<&str> = Vec::new();
    for line in source.lines() {
        if is_declaration(line, name) || line.trim() == call {
            if out
                .last()
                .is_some_and(|previous| previous.trim_start().starts_with("#[cfg"))
            {
                out.pop();
            }
            continue;
        }
        out.push(line);
    }
    let mut text = out.join("\n");
    if source.ends_with('\n') {
        text.push('\n');
    }
    text
}

pub fn rename_declaration(source: &str, old: &str, new: &str) -> String {
    let mut text = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();
        if is_declaration(trimmed, old) {
            text.push_str(&line.replace(&format!("mod {old};"), &format!("mod {new};")));
        } else if trimmed.starts_with(&format!("{old}::")) {
            text.push_str(&line.replacen(&format!("{old}::"), &format!("{new}::"), 1));
        } else {
            text.push_str(line);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let root = asterune_platform::fs::temp_dir().join(format!(
                "asterune-code-{tag}-{}-{}",
                asterune_platform::process_id(),
                rand::random::<u32>()
            ));
            fs::create_dir_all(&root).unwrap();
            for (path, text) in asterune_build::native::scaffold("game", false) {
                let path = root.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            Self(root)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn names(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| format!("{}{}", "  ".repeat(row.depth), row.name))
            .collect()
    }

    #[test]
    fn workspace_tree_groups_modules_by_package() {
        let scratch = Scratch::new("tree");
        fs::write(scratch.0.join("game/src/config.rs"), "").unwrap();
        fs::create_dir_all(scratch.0.join("game/src/server")).unwrap();
        fs::write(scratch.0.join("game/src/server/combat.rs"), "").unwrap();
        let mut code = CodeFiles::new(&scratch.0, "game");
        let rows = code.rows(&[], &[]);
        assert_eq!(
            names(&rows),
            [
                "game",
                "  Cargo.toml",
                "  src",
                "    lib.rs",
                "    client.rs",
                "    server.rs",
                "    shared.rs",
                "    actions.rs",
                "    assets.rs",
                "    config.rs",
                "  build.rs",
                "Cargo.toml",
            ]
        );
        let build = rows.iter().find(|row| row.name == "build.rs").unwrap();
        assert_eq!(build.kind, Kind::File, "a build script is no module");
        let server = rows.iter().find(|row| row.name == "server.rs").unwrap();
        assert_eq!(server.side, Some(Side::Server));
        assert_eq!(server.kind, Kind::Module);
        assert!(server.editable && is_code(server.id));
        assert_eq!(
            code.path(server.id),
            Some(scratch.0.join("game/src/server.rs").as_path())
        );
        assert_eq!(
            code.rows(&[], &[])
                .iter()
                .find(|row| row.name == "server.rs")
                .unwrap()
                .id,
            server.id,
            "ids hold"
        );
    }

    #[test]
    fn module_move_updates_build_role() {
        let root = asterune_testkit::scratch_path("code-move-side");
        let src = root.join("game/src");
        fs::create_dir_all(src.join("server")).unwrap();
        fs::write(root.join("game/Cargo.toml"), "[package]\nname = \"game\"\n").unwrap();
        fs::write(src.join("lib.rs"), "mod shared;\nmod server;\n").unwrap();
        fs::write(
            src.join("shared.rs"),
            "use asterune::prelude::*;\n\npub fn install(app: &mut App) -> Result {\n    Ok(())\n}\n",
        )
        .unwrap();
        fs::write(
            src.join("server.rs"),
            "use asterune::prelude::*;\n\nmod loot;\n\npub fn install(app: &mut App) -> Result {\n    loot::install(app)?;\n    Ok(())\n}\n",
        )
        .unwrap();
        fs::write(src.join("server/loot.rs"), new_module("loot")).unwrap();
        let mut files = CodeFiles::new(&root, "game");
        let id = files.id(&src.join("server/loot.rs"));
        let moved = files.move_to_side(id, Side::Shared).unwrap();
        assert_eq!(
            files.path(moved),
            Some(src.join("shared/loot.rs").as_path())
        );
        let server = fs::read_to_string(src.join("server.rs")).unwrap();
        let shared = fs::read_to_string(src.join("shared.rs")).unwrap();
        assert!(!server.contains("loot"), "{server}");
        assert!(
            shared.contains("mod loot;") && shared.contains("loot::install(app)?;"),
            "{shared}"
        );
        let side_root = files.id(&src.join("shared.rs"));
        assert!(files.move_to_side(side_root, Side::Server).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn new_module_is_declared_and_installed_by_parent() {
        let scratch = Scratch::new("create");
        let mut code = CodeFiles::new(&scratch.0, "game");
        let rows = code.rows(&[], &[]);
        let server = rows.iter().find(|row| row.name == "server.rs").unwrap().id;
        let refused = code.create_module(server, "9 doors").unwrap_err();
        assert!(
            refused.to_string().contains("invalid module name"),
            "{refused}"
        );
        let doors = code.create_module(server, "Doors ").unwrap();
        let file = scratch.0.join("game/src/server/doors.rs");
        assert_eq!(code.path(doors), Some(file.as_path()));
        assert!(
            fs::read_to_string(&file)
                .unwrap()
                .contains("pub fn install(app: &mut App) -> Result")
        );
        let server_rs = fs::read_to_string(scratch.0.join("game/src/server.rs")).unwrap();
        assert!(server_rs.contains("\nmod doors;\n"), "{server_rs}");
        assert!(
            server_rs.contains("    doors::install(app)?;\n    Ok(())"),
            "{server_rs}"
        );
        assert!(
            server_rs.contains("pub fn install(app: &mut App)"),
            "{server_rs}"
        );
        let rows = code.rows(&[server], &[]);
        let shown = names(&rows);
        let at = shown
            .iter()
            .position(|row| row.trim() == "server.rs")
            .unwrap();
        assert_eq!(shown[at + 1].trim(), "doors.rs");
        assert_eq!(rows[at + 1].side, Some(Side::Server));
        assert!(
            code.create_module(server, "doors").is_err(),
            "one of a name"
        );

        let package = rows[0].id;
        code.create_module(package, "ui").unwrap();
        let lib = fs::read_to_string(scratch.0.join("game/src/lib.rs")).unwrap();
        assert!(
            lib.contains("mod ui;") && lib.contains("    ui::install(app)?;\n    Ok(())"),
            "{lib}"
        );

        let gates = code.rename(doors, "gates").unwrap();
        let server_rs = fs::read_to_string(scratch.0.join("game/src/server.rs")).unwrap();
        assert!(
            server_rs.contains("mod gates;") && server_rs.contains("gates::install(app)?;"),
            "{server_rs}"
        );
        assert!(!server_rs.contains("doors"), "{server_rs}");
        assert!(code.path(doors).is_none(), "the old id means nothing now");
        let aside = code.delete(gates).unwrap();
        assert!(aside.is_file());
        let server_rs = fs::read_to_string(scratch.0.join("game/src/server.rs")).unwrap();
        assert!(!server_rs.contains("gates"), "{server_rs}");
        assert!(!scratch.0.join("game/src/server/gates.rs").exists());
    }

    #[test]
    fn src_insertion_updates_crate_root() {
        let scratch = Scratch::new("insert-src");
        let src = scratch.0.join("game/src");
        let mut files = CodeFiles::new(&scratch.0, "game");
        let parent = files.id(&src);
        let id = files.create_module(parent, "combat").unwrap();
        assert_eq!(files.path(id), Some(src.join("combat.rs").as_path()));
        let source = fs::read_to_string(src.join("lib.rs")).unwrap();
        assert!(source.contains("mod combat;"), "{source}");
        assert!(source.contains("combat::install(app)?;"), "{source}");

        fs::rename(src.join("lib.rs"), src.join("main.rs")).unwrap();
        let parent = files.id(&scratch.0.join("game"));
        files.create_module(parent, "inventory").unwrap();
        let source = fs::read_to_string(src.join("main.rs")).unwrap();
        assert!(source.contains("mod inventory;"), "{source}");
        assert!(source.contains("inventory::install(app)?;"), "{source}");
    }

    #[test]
    fn invalid_module_destinations_leave_no_files() {
        let scratch = Scratch::new("insert-invalid");
        let mut files = CodeFiles::new(&scratch.0, "game");
        for relative in ["game/Cargo.toml", "game/build.rs", "game/assets"] {
            let path = scratch.0.join(relative);
            if relative.ends_with("assets") {
                fs::create_dir_all(&path).unwrap();
            }
            let parent = files.id(&path);
            assert!(files.create_module(parent, "combat").is_err(), "{relative}");
        }
        assert!(!scratch.0.join("game/Cargo/combat.rs").exists());
        assert!(!scratch.0.join("game/build/combat.rs").exists());
        assert!(!scratch.0.join("game/assets/combat.rs").exists());
    }

    #[test]
    fn saving_writes_file() {
        let scratch = Scratch::new("save");
        let mut code = CodeFiles::new(&scratch.0, "game");
        let rows = code.rows(&[], &[]);
        let shared = rows.iter().find(|row| row.name == "shared.rs").unwrap().id;
        code.save(shared, "// changed\n").unwrap();
        assert_eq!(
            fs::read_to_string(scratch.0.join("game/src/shared.rs")).unwrap(),
            "// changed\n"
        );
        assert_eq!(code.locate(Path::new("src/shared.rs")), Some(shared));
        assert_eq!(code.locate(Path::new("game/src/shared.rs")), Some(shared));
        assert_eq!(
            code.locate(&scratch.0.join("game/src/shared.rs")),
            Some(shared)
        );
        assert_eq!(code.locate(Path::new("/elsewhere/x.rs")), None);
    }

    #[test]
    fn folder_contains_modules() {
        let scratch = Scratch::new("folder");
        let src = scratch.0.join("game/src");
        let mut files = CodeFiles::new(&scratch.0, "game");
        let server = files.id(&src.join("server.rs"));
        let combat = files.create_folder(server, "Combat").unwrap();
        assert_eq!(
            files.path(combat),
            Some(src.join("server/combat.rs").as_path())
        );
        let parent = fs::read_to_string(src.join("server.rs")).unwrap();
        assert!(parent.contains("mod combat;") && parent.contains("combat::install(app)?;"));
        let row = |files: &mut CodeFiles, name: &str| {
            files
                .rows(&[server, combat], &[])
                .into_iter()
                .find(|row| row.name == name)
                .unwrap()
        };
        assert!(row(&mut files, "combat.rs").folder, "drawn as a folder");
        let hit = files.create_module(combat, "hit").unwrap();
        assert_eq!(
            files.path(hit),
            Some(src.join("server/combat/hit.rs").as_path())
        );
        assert!(
            row(&mut files, "combat.rs").folder,
            "still only holding modules"
        );
        assert!(
            !row(&mut files, "server.rs").folder,
            "a side's entry is never one"
        );
        fs::write(
            src.join("server/combat.rs"),
            fs::read_to_string(src.join("server/combat.rs")).unwrap()
                + "\nconst DAMAGE: u32 = 4;\n",
        )
        .unwrap();
        assert!(
            !row(&mut files, "combat.rs").folder,
            "code of its own: a module"
        );
        fs::create_dir_all(scratch.0.join("game/assets")).unwrap();
        let assets = files.id(&scratch.0.join("game/assets"));
        let sounds = files.create_folder(assets, "sounds").unwrap();
        assert!(files.path(sounds).unwrap().is_dir());
    }

    #[test]
    fn module_move_rewrites_crate_paths() {
        let scratch = Scratch::new("move-into");
        let src = scratch.0.join("game/src");
        let mut files = CodeFiles::new(&scratch.0, "game");
        let shared = files.id(&src.join("shared.rs"));
        let loot = files.create_module(shared, "loot").unwrap();
        fs::write(
            src.join("client.rs"),
            fs::read_to_string(src.join("client.rs")).unwrap()
                + "\nfn _uses() { let _ = crate::shared::loot::install; let _ = crate::shared::looted; }\n",
        )
        .unwrap();
        fs::write(
            src.join("shared/loot.rs"),
            fs::read_to_string(src.join("shared/loot.rs")).unwrap()
                + "\nuse super::install as _parent;\n",
        )
        .unwrap();
        let server = files.id(&src.join("server.rs"));
        let from = files.path(loot).unwrap().to_path_buf();
        let owner = files.owner(loot);
        let moved = files.move_into(loot, server).unwrap();
        let to = files.path(moved).unwrap().to_path_buf();
        assert_eq!(to, src.join("server/loot.rs"));
        let not_fixed = files.rewrite_paths(&from, &to, owner, true).unwrap();
        let client = fs::read_to_string(src.join("client.rs")).unwrap();
        assert!(client.contains("crate::server::loot::install"), "{client}");
        assert!(
            client.contains("crate::shared::looted"),
            "a longer name is another: {client}"
        );
        assert!(
            not_fixed
                .iter()
                .any(|line| line.contains("server/loot.rs") && line.contains("super::")),
            "{not_fixed:?}"
        );
        assert!(
            !fs::read_to_string(src.join("shared.rs"))
                .unwrap()
                .contains("loot")
        );
        assert!(files.move_into(moved, moved).is_err(), "not into itself");
    }

    #[test]
    fn rename_without_analyzer_reports_remaining_references() {
        let scratch = Scratch::new("rename-paths");
        let src = scratch.0.join("game/src");
        let mut files = CodeFiles::new(&scratch.0, "game");
        let server = files.id(&src.join("server.rs"));
        let doors = files.create_module(server, "doors").unwrap();
        fs::write(
            src.join("server.rs"),
            fs::read_to_string(src.join("server.rs")).unwrap()
                + "\nfn _open() { doors::install; crate::server::doors::install; }\n",
        )
        .unwrap();
        let from = files.path(doors).unwrap().to_path_buf();
        let owner = files.owner(doors);
        let gates = files.rename(doors, "gates").unwrap();
        let to = files.path(gates).unwrap().to_path_buf();
        let not_fixed = files.rewrite_paths(&from, &to, owner, false).unwrap();
        let text = fs::read_to_string(src.join("server.rs")).unwrap();
        assert!(text.contains("crate::server::gates::install"), "{text}");
        assert_eq!(not_fixed.len(), 1, "{not_fixed:?}");
        assert!(
            not_fixed[0].starts_with("game/src/server.rs:"),
            "{not_fixed:?}"
        );
    }

    #[test]
    fn workspace_discovery_finds_project() {
        let scratch = Scratch::new("workspace");
        let root = &scratch.0;
        for (dir, name) in [("crates/common", "game-common"), ("tools/levels", "levels")] {
            fs::create_dir_all(root.join(dir).join("src")).unwrap();
            fs::write(
                root.join(dir).join("Cargo.toml"),
                format!("[package]\nname = {name:?}\n"),
            )
            .unwrap();
            fs::write(root.join(dir).join("src/lib.rs"), "").unwrap();
        }
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"game\", \"crates/*\"]\nexclude = [\".asterune\"]\n",
        )
        .unwrap();
        fs::write(
            root.join("game/Cargo.toml"),
            fs::read_to_string(root.join("game/Cargo.toml")).unwrap()
                + "levels = { path = \"../tools/levels\" }\n",
        )
        .unwrap();
        fs::write(root.join("rustfmt.toml"), "max_width = 100\n").unwrap();
        fs::create_dir_all(root.join(".cargo")).unwrap();
        fs::write(root.join(".cargo/config.toml"), "").unwrap();
        let mut files = CodeFiles::new(root, "game");
        let names: Vec<String> = files
            .rows(&[], &[])
            .into_iter()
            .filter(|row| row.depth == 0)
            .map(|row| row.path)
            .collect();
        assert_eq!(
            names,
            [
                "game",
                "crates/common",
                "tools/levels",
                "Cargo.toml",
                "rustfmt.toml",
                ".cargo/config.toml"
            ]
        );
    }

    #[test]
    fn file_undo_restores_snapshot() {
        let scratch = Scratch::new("step");
        let mut files = CodeFiles::new(&scratch.0, "game");
        let before = files.snapshot();
        let server = files.id(&scratch.0.join("game/src/server.rs"));
        files.create_module(server, "doors").unwrap();
        let after = files.snapshot();
        let step = crate::code::FileStep::between(&before, &after);
        assert_eq!(step.files.len(), 2, "the module and its parent");
        step.apply(true).unwrap();
        assert_eq!(files.snapshot(), before);
        assert!(
            !scratch.0.join("game/src/server").exists(),
            "its emptied folder goes"
        );
        step.apply(false).unwrap();
        assert_eq!(files.snapshot(), after);
        let parent = scratch.0.join("game/src/server.rs");
        let child = scratch.0.join("game/src/server/doors.rs");
        let edited = format!("{}// kept\n", fs::read_to_string(&parent).unwrap());
        fs::write(&parent, &edited).unwrap();
        fs::write(&child, "pub fn open() {}\n").unwrap();
        assert!(step.apply(true).is_err());
        assert_eq!(fs::read_to_string(&parent).unwrap(), edited);
        assert_eq!(fs::read_to_string(&child).unwrap(), "pub fn open() {}\n");
    }

    #[test]
    fn module_declaration_preserves_existing_items() {
        let source = "use asterune::prelude::*;\n\
                      use std::collections::{\n    HashMap,\n    HashSet,\n};\n\
                      \n\
                      pub fn install(app: &mut App) -> Result {\n\
                      \x20   use std::fmt::Write;\n\
                      \x20   let brace = '{';\n\
                      \x20   let _ = (app, brace, \"}\");\n\
                      \x20   Ok(())\n\
                      }\n";
        let wired = declare(source, "doors");
        let lines: Vec<&str> = wired.lines().collect();
        let at = lines.iter().position(|line| *line == "mod doors;").unwrap();
        assert_eq!(lines[at - 2], "};", "after the whole `use`: {wired}");
        assert!(
            lines[..at].iter().all(|line| !line.contains("fn install")),
            "not inside a function: {wired}"
        );
        let commented = "mod doors; // the doors\n";
        assert!(is_declaration(commented.trim_end(), "doors"));
        assert!(undeclare(commented, "doors").trim().is_empty());
        assert_eq!(
            rename_declaration(commented, "doors", "gates"),
            "mod gates; // the doors\n"
        );
        assert!(!is_declaration("mod doorsill;", "doors"));
    }

    #[test]
    fn module_names_are_identifiers() {
        assert_eq!(module_name("doors").unwrap(), "doors");
        assert_eq!(module_name("doors.rs").unwrap(), "doors");
        assert_eq!(module_name("DoorController").unwrap(), "door_controller");
        assert_eq!(module_name("door controller").unwrap(), "door_controller");
        assert_eq!(module_name("my-mod").unwrap(), "my_mod");
        assert_eq!(module_name("HTTPClient").unwrap(), "httpclient");
        assert!(module_name("9lives").is_err());
        assert!(module_name("a/b").is_err());
        assert!(module_name("fn").is_err());
        assert!(module_name("").is_err());
    }
}
