use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::shared;
use crate::time::SystemTime;

#[derive(Clone)]
enum Node {
    Dir,
    File {
        bytes: Arc<Vec<u8>>,
        modified: SystemTime,
    },
}

#[derive(Default)]
struct Tree {
    nodes: BTreeMap<PathBuf, Node>,
    changed: BTreeSet<PathBuf>,
    locks: BTreeMap<PathBuf, Option<usize>>,
    writers: BTreeMap<PathBuf, usize>,
    hidden: BTreeSet<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Written(PathBuf, Arc<Vec<u8>>),
    Made(PathBuf),
    Removed(PathBuf),
}

impl Change {
    pub fn path(&self) -> &Path {
        match self {
            Self::Written(path, _) | Self::Made(path) | Self::Removed(path) => path,
        }
    }
}

static TREE: Mutex<Tree> = Mutex::new(Tree {
    nodes: BTreeMap::new(),
    changed: BTreeSet::new(),
    locks: BTreeMap::new(),
    writers: BTreeMap::new(),
    hidden: BTreeSet::new(),
});

fn tree() -> MutexGuard<'static, Tree> {
    TREE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn absolute(path: &Path) -> PathBuf {
    let mut full = PathBuf::from("/");
    for part in path.components() {
        match part {
            Component::Normal(name) => full.push(name),
            Component::ParentDir => {
                full.pop();
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    full
}

fn missing() -> io::Error {
    io::ErrorKind::NotFound.into()
}

impl Tree {
    fn get(&self, path: &Path) -> io::Result<Node> {
        if path == Path::new("/") {
            return Ok(Node::Dir);
        }
        self.nodes.get(path).cloned().ok_or_else(missing)
    }

    fn is_dir(&self, path: &Path) -> bool {
        matches!(self.get(path), Ok(Node::Dir))
    }

    fn file(&self, path: &Path) -> io::Result<Arc<Vec<u8>>> {
        match self.get(path)? {
            Node::File { bytes, .. } => Ok(bytes),
            Node::Dir => Err(io::ErrorKind::IsADirectory.into()),
        }
    }

    fn put_file(&mut self, path: &Path, bytes: Arc<Vec<u8>>) -> io::Result<()> {
        let parent = path.parent().ok_or(io::ErrorKind::IsADirectory)?;
        match self.get(parent)? {
            Node::Dir => {}
            Node::File { .. } => return Err(io::ErrorKind::NotADirectory.into()),
        }
        if self.is_dir(path) {
            return Err(io::ErrorKind::IsADirectory.into());
        }
        let modified = SystemTime::now();
        self.nodes
            .insert(path.to_owned(), Node::File { bytes, modified });
        self.changed.insert(path.to_owned());
        self.hidden.remove(path);
        Ok(())
    }

    fn create_dirs(&mut self, path: &Path) -> io::Result<()> {
        for made in self.add_dirs(path)? {
            self.changed.insert(made);
        }
        Ok(())
    }

    fn add_dirs(&mut self, path: &Path) -> io::Result<Vec<PathBuf>> {
        let mut added = Vec::new();
        let mut at = PathBuf::new();
        for part in path.components() {
            at.push(part);
            match self.get(&at) {
                Ok(Node::Dir) => {}
                Ok(Node::File { .. }) => return Err(io::ErrorKind::NotADirectory.into()),
                Err(_) => {
                    self.nodes.insert(at.clone(), Node::Dir);
                    added.push(at.clone());
                }
            }
        }
        Ok(added)
    }

    fn below(&self, path: &Path) -> Vec<PathBuf> {
        self.nodes
            .range::<Path, _>((std::ops::Bound::Excluded(path), std::ops::Bound::Unbounded))
            .take_while(|(found, _)| found.starts_with(path))
            .map(|(found, _)| found.clone())
            .collect()
    }

    fn remove(&mut self, path: &Path) {
        if self.nodes.remove(path).is_some() {
            self.changed.insert(path.to_owned());
        }
    }
}

pub fn put(path: impl AsRef<Path>, bytes: Vec<u8>) -> io::Result<()> {
    let path = absolute(path.as_ref());
    let mut tree = tree();
    if let Some(parent) = path.parent() {
        tree.add_dirs(parent)?;
    }
    tree.put_file(&path, Arc::new(bytes))?;
    tree.changed.remove(&path);
    Ok(())
}

pub fn put_dir(path: impl AsRef<Path>) -> io::Result<()> {
    tree().add_dirs(&absolute(path.as_ref())).map(|_| ())
}

pub fn take_changes(folder: impl AsRef<Path>) -> Vec<Change> {
    take(folder.as_ref(), |_, _| true)
}

pub fn take_finished(folder: impl AsRef<Path>) -> Vec<Change> {
    take(folder.as_ref(), |tree, path| {
        !tree.writers.contains_key(path)
    })
}

pub fn not_kept(paths: impl IntoIterator<Item = PathBuf>) {
    tree().changed.extend(paths);
}

fn take(folder: &Path, wanted: impl Fn(&Tree, &Path) -> bool) -> Vec<Change> {
    let folder = absolute(folder);
    let mut tree = tree();
    let changed: Vec<PathBuf> = tree
        .changed
        .range(folder.clone()..)
        .take_while(|path| path.starts_with(&folder))
        .filter(|path| wanted(&tree, path))
        .cloned()
        .collect();
    changed
        .into_iter()
        .map(|path| {
            tree.changed.remove(&path);
            match tree.get(&path) {
                Ok(Node::File { bytes, .. }) => Change::Written(path, bytes),
                Ok(Node::Dir) => Change::Made(path),
                Err(_) => Change::Removed(path),
            }
        })
        .collect()
}

fn borrowed<T>(path: &Path, ask: fn(&Path) -> Option<T>) -> Option<T> {
    let hidden = tree().hidden.contains(path);
    if hidden { None } else { ask(path) }
}

fn contents(path: &Path) -> io::Result<Arc<Vec<u8>>> {
    let found = tree().file(path);
    match found {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            borrowed(path, shared::contents).map(Arc::new).ok_or(error)
        }
        found => found,
    }
}

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let bytes = contents(&absolute(path.as_ref()))?;
    Ok(Arc::try_unwrap(bytes).unwrap_or_else(|shared| shared.as_ref().clone()))
}

pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    String::from_utf8(read(path)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    let path = absolute(path.as_ref());
    adopt_folder(&path)?;
    tree().put_file(&path, Arc::new(bytes.as_ref().to_vec()))
}

fn adopt_folder(path: &Path) -> io::Result<()> {
    if let Some(folder) = path.parent()
        && tree().get(folder).is_err()
        && shared::metadata(folder).is_some_and(|found| found.is_dir())
    {
        tree().add_dirs(folder)?;
    }
    Ok(())
}

pub fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let path = absolute(path.as_ref());
    adopt_folder(&path)?;
    if metadata(&path).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let mut tree = tree();
    if !path.parent().is_some_and(|parent| tree.is_dir(parent)) {
        return Err(missing());
    }
    tree.changed.insert(path.clone());
    tree.nodes.insert(path, Node::Dir);
    Ok(())
}

pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    tree().create_dirs(&absolute(path.as_ref()))
}

pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    let path = absolute(path.as_ref());
    let around = borrowed(&path, shared::metadata);
    let mut tree = tree();
    match (tree.file(&path), &around) {
        (Err(error), Some(around)) if error.kind() == io::ErrorKind::NotFound => {
            if around.is_dir() {
                return Err(io::ErrorKind::IsADirectory.into());
            }
        }
        (found, _) => {
            found?;
            tree.remove(&path);
        }
    }
    if around.is_some() {
        if path.starts_with(super::temp_dir()) {
            drop(tree);
            shared::gone(&path);
        } else {
            tree.hidden.insert(path);
        }
    }
    Ok(())
}

pub fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let path = absolute(path.as_ref());
    let mut tree = tree();
    match tree.get(&path)? {
        Node::File { .. } => return Err(io::ErrorKind::NotADirectory.into()),
        Node::Dir if !tree.below(&path).is_empty() => {
            return Err(io::ErrorKind::DirectoryNotEmpty.into());
        }
        Node::Dir => {}
    }
    tree.remove(&path);
    Ok(())
}

pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = absolute(path.as_ref());
    let mut tree = tree();
    if let Node::File { .. } = tree.get(&path)? {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    for gone in tree.below(&path) {
        tree.remove(&gone);
    }
    tree.remove(&path);
    Ok(())
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    let (from, to) = (absolute(from.as_ref()), absolute(to.as_ref()));
    adopt_folder(&to)?;
    let mut tree = tree();
    let node = tree.get(&from)?;
    if from == to {
        return Ok(());
    }
    match node {
        Node::File { bytes, .. } => {
            tree.put_file(&to, bytes)?;
            tree.remove(&from);
        }
        Node::Dir => {
            if to.starts_with(&from) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            if !to.parent().is_some_and(|parent| tree.is_dir(parent)) {
                return Err(missing());
            }
            match tree.get(&to) {
                Ok(Node::File { .. }) => return Err(io::ErrorKind::NotADirectory.into()),
                Ok(Node::Dir) if !tree.below(&to).is_empty() => {
                    return Err(io::ErrorKind::DirectoryNotEmpty.into());
                }
                _ => {}
            }
            let moved = tree.below(&from);
            tree.nodes.insert(to.clone(), Node::Dir);
            tree.changed.insert(to.clone());
            for old in moved {
                let new = to.join(old.strip_prefix(&from).expect("a path below the folder"));
                let node = tree.nodes[&old].clone();
                tree.changed.insert(new.clone());
                tree.nodes.insert(new, node);
                tree.remove(&old);
            }
            tree.remove(&from);
        }
    }
    Ok(())
}

pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    let bytes = contents(&absolute(from.as_ref()))?;
    let length = bytes.len() as u64;
    let to = absolute(to.as_ref());
    adopt_folder(&to)?;
    tree().put_file(&to, bytes)?;
    Ok(length)
}

pub fn hard_link(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    if metadata(&to).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    copy(from, to).map(|_| ())
}

pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    let path = absolute(path.as_ref());
    metadata(&path).map(|_| path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileType {
    dir: bool,
}

impl FileType {
    pub fn is_dir(&self) -> bool {
        self.dir
    }

    pub fn is_file(&self) -> bool {
        !self.dir
    }

    pub fn is_symlink(&self) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Permissions(());

impl Permissions {
    pub fn readonly(&self) -> bool {
        false
    }
}

#[derive(Clone, Debug)]
pub struct Metadata {
    kind: FileType,
    length: u64,
    modified: Option<SystemTime>,
}

impl Metadata {
    pub(super) fn new(dir: bool, length: u64, modified: SystemTime) -> Self {
        Self {
            kind: FileType { dir },
            length,
            modified: (!dir).then_some(modified),
        }
    }

    fn of(node: &Node) -> Self {
        match node {
            Node::Dir => Self {
                kind: FileType { dir: true },
                length: 0,
                modified: None,
            },
            Node::File { bytes, modified } => Self {
                kind: FileType { dir: false },
                length: bytes.len() as u64,
                modified: Some(*modified),
            },
        }
    }

    pub fn file_type(&self) -> FileType {
        self.kind
    }

    pub fn is_dir(&self) -> bool {
        self.kind.dir
    }

    pub fn is_file(&self) -> bool {
        !self.kind.dir
    }

    pub fn is_symlink(&self) -> bool {
        false
    }

    pub fn len(&self) -> u64 {
        self.length
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    pub fn permissions(&self) -> Permissions {
        Permissions(())
    }

    pub fn created(&self) -> io::Result<SystemTime> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn accessed(&self) -> io::Result<SystemTime> {
        self.created()
    }

    pub fn modified(&self) -> io::Result<SystemTime> {
        self.modified
            .ok_or_else(|| io::ErrorKind::Unsupported.into())
    }
}

pub fn metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    let path = absolute(path.as_ref());
    let found = tree().get(&path).map(|node| Metadata::of(&node));
    match found {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            borrowed(&path, shared::metadata).ok_or(error)
        }
        found => found,
    }
}

pub fn read_link(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    metadata(path)?;
    Err(io::ErrorKind::InvalidInput.into())
}

pub fn symlink_metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    metadata(path)
}

#[derive(Debug)]
pub struct DirEntry {
    path: PathBuf,
    metadata: Metadata,
}

impl DirEntry {
    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }

    pub fn file_name(&self) -> OsString {
        self.path.file_name().unwrap_or_default().to_owned()
    }

    pub fn file_type(&self) -> io::Result<FileType> {
        Ok(self.metadata.file_type())
    }

    pub fn metadata(&self) -> io::Result<Metadata> {
        Ok(self.metadata.clone())
    }
}

#[derive(Debug)]
pub struct ReadDir(std::vec::IntoIter<DirEntry>);

impl Iterator for ReadDir {
    type Item = io::Result<DirEntry>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(Ok)
    }
}

pub fn read_dir(path: impl AsRef<Path>) -> io::Result<ReadDir> {
    let given = path.as_ref();
    let path = absolute(given);
    if metadata(&path)?.is_file() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let mut names: BTreeSet<PathBuf> = shared::names(&path).into_iter().collect();
    names.extend(
        tree()
            .below(&path)
            .iter()
            .filter(|found| found.parent() == Some(&path))
            .filter_map(|found| found.file_name().map(PathBuf::from)),
    );
    let entries: Vec<_> = names
        .into_iter()
        .filter_map(|name| {
            Some(DirEntry {
                metadata: metadata(path.join(&name)).ok()?,
                path: given.join(name),
            })
        })
        .collect();
    Ok(ReadDir(entries.into_iter()))
}

#[derive(Clone, Debug, Default)]
pub struct OpenOptions {
    read: bool,
    write: bool,
    append: bool,
    truncate: bool,
    create: bool,
    create_new: bool,
}

macro_rules! options {
    ($($name:ident),*) => {
        $(pub fn $name(&mut self, on: bool) -> &mut Self {
            self.$name = on;
            self
        })*
    };
}

impl OpenOptions {
    pub fn new() -> Self {
        Self::default()
    }

    options!(read, write, append, truncate, create, create_new);

    pub fn open(&self, path: impl AsRef<Path>) -> io::Result<File> {
        let path = absolute(path.as_ref());
        let writes = self.write || self.append;
        adopt_folder(&path)?;
        let mut tree = tree();
        if tree.get(&path).is_err()
            && !(writes && self.truncate)
            && !tree.hidden.contains(&path)
            && let Some(bytes) = shared::contents(&path)
        {
            if self.create_new {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            if writes {
                tree.put_file(&path, Arc::new(bytes))?;
            } else {
                return Ok(File {
                    path,
                    borrowed: Some(Arc::new(bytes)),
                    at: Mutex::new(0),
                    read: self.read,
                    write: false,
                    append: false,
                    lock: Mutex::new(None),
                });
            }
        }
        let found = match tree.get(&path) {
            Ok(_) if self.create_new => return Err(io::ErrorKind::AlreadyExists.into()),
            Ok(Node::Dir) => return Err(io::ErrorKind::IsADirectory.into()),
            Ok(Node::File { .. }) if !(writes && self.truncate) => true,
            Err(error) if !(writes && (self.create || self.create_new)) => return Err(error),
            _ => false,
        };
        if !found {
            tree.put_file(&path, Arc::default())?;
        }
        if writes {
            *tree.writers.entry(path.clone()).or_default() += 1;
        }
        Ok(File {
            path,
            borrowed: None,
            at: Mutex::new(0),
            read: self.read,
            write: writes,
            append: self.append,
            lock: Mutex::new(None),
        })
    }
}

#[derive(Debug)]
pub struct File {
    path: PathBuf,
    borrowed: Option<Arc<Vec<u8>>>,
    at: Mutex<u64>,
    read: bool,
    write: bool,
    append: bool,
    lock: Mutex<Option<bool>>,
}

pub use std::fs::TryLockError;

impl File {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::options().read(true).open(path)
    }

    pub fn create(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::options()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
    }

    pub fn create_new(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)
    }

    pub fn options() -> OpenOptions {
        OpenOptions::new()
    }

    pub fn metadata(&self) -> io::Result<Metadata> {
        metadata(&self.path)
    }

    pub fn sync_all(&self) -> io::Result<()> {
        Ok(())
    }

    pub fn sync_data(&self) -> io::Result<()> {
        Ok(())
    }

    pub fn set_len(&self, length: u64) -> io::Result<()> {
        self.change(|bytes| {
            bytes.resize(length as usize, 0);
            Ok(())
        })
    }

    pub fn set_modified(&self, time: SystemTime) -> io::Result<()> {
        match tree().nodes.get_mut(&self.path) {
            Some(Node::File { modified, .. }) => {
                *modified = time;
                Ok(())
            }
            _ => Err(missing()),
        }
    }

    pub fn lock(&self) -> io::Result<()> {
        self.try_lock().map_err(io::Error::from)
    }

    pub fn lock_shared(&self) -> io::Result<()> {
        self.try_lock_shared().map_err(io::Error::from)
    }

    pub fn try_lock(&self) -> Result<(), TryLockError> {
        self.take_lock(false)
    }

    pub fn try_lock_shared(&self) -> Result<(), TryLockError> {
        self.take_lock(true)
    }

    pub fn unlock(&self) -> io::Result<()> {
        let mut mine = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if mine.take().is_some() {
            let mut tree = tree();
            match tree.locks.get_mut(&self.path) {
                Some(Some(holders)) if *holders > 1 => *holders -= 1,
                _ => {
                    tree.locks.remove(&self.path);
                }
            }
        }
        Ok(())
    }

    fn take_lock(&self, shared: bool) -> Result<(), TryLockError> {
        self.unlock().map_err(TryLockError::Error)?;
        let mut tree = tree();
        let held = match tree.locks.get(&self.path) {
            None if shared => Some(1),
            None => None,
            Some(Some(holders)) if shared => Some(holders + 1),
            Some(_) => return Err(TryLockError::WouldBlock),
        };
        tree.locks.insert(self.path.clone(), held);
        *self.lock.lock().unwrap_or_else(PoisonError::into_inner) = Some(shared);
        Ok(())
    }

    pub fn read_exact_at(&self, buffer: &mut [u8], offset: u64) -> io::Result<()> {
        if !self.read {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let bytes = self.contents()?;
        let found = usize::try_from(offset)
            .ok()
            .and_then(|start| bytes.get(start..start.checked_add(buffer.len())?))
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        buffer.copy_from_slice(found);
        Ok(())
    }

    fn change<T>(&self, edit: impl FnOnce(&mut Vec<u8>) -> io::Result<T>) -> io::Result<T> {
        if !self.write {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut tree = tree();
        let Some(Node::File { bytes, modified }) = tree.nodes.get_mut(&self.path) else {
            return Err(missing());
        };
        let done = edit(Arc::make_mut(bytes))?;
        *modified = SystemTime::now();
        tree.changed.insert(self.path.clone());
        Ok(done)
    }

    fn contents(&self) -> io::Result<Arc<Vec<u8>>> {
        match &self.borrowed {
            Some(bytes) => Ok(Arc::clone(bytes)),
            None => tree().file(&self.path),
        }
    }

    fn at(&self) -> MutexGuard<'_, u64> {
        self.at.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = self.unlock();
        if self.write {
            let mut tree = tree();
            match tree.writers.get_mut(&self.path) {
                Some(writers) if *writers > 1 => *writers -= 1,
                _ => {
                    tree.writers.remove(&self.path);
                }
            }
        }
    }
}

impl Read for &File {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if !self.read {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let bytes = self.contents()?;
        let mut at = self.at();
        let rest = bytes.get(*at as usize..).unwrap_or_default();
        let count = rest.len().min(buffer.len());
        buffer[..count].copy_from_slice(&rest[..count]);
        *at += count as u64;
        Ok(count)
    }
}

impl Write for &File {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let mut at = self.at();
        self.change(|bytes| {
            let start = if self.append {
                bytes.len()
            } else {
                *at as usize
            };
            let end = start + buffer.len();
            if bytes.len() < end {
                bytes.resize(end, 0);
            }
            bytes[start..end].copy_from_slice(buffer);
            *at = end as u64;
            Ok(buffer.len())
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for &File {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let length = self.contents()?.len() as u64;
        let mut at = self.at();
        let wanted = match to {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(offset) => length.checked_add_signed(offset),
            SeekFrom::Current(offset) => at.checked_add_signed(offset),
        };
        *at = wanted.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(*at)
    }
}

impl Read for File {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (&*self).read(buffer)
    }
}

impl Write for File {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        (&*self).write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for File {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        (&*self).seek(to)
    }
}

#[cfg(test)]
mod tests;
