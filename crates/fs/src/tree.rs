use asterune_platform::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Directory,
    File,
    Symlink,
    Other,
}

#[derive(Debug)]
pub struct Entry {
    path: PathBuf,
    relative: PathBuf,
    kind: Kind,
}

impl Entry {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn relative(&self) -> &Path {
        &self.relative
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }
}

#[derive(Debug)]
pub struct Error {
    path: PathBuf,
    source: io::Error,
}

impl Error {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn io_error(&self) -> &io::Error {
        &self.source
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.source)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

pub struct Walk {
    pending: Vec<(PathBuf, PathBuf, Option<fs::FileType>)>,
    skip_hidden: bool,
}

impl Walk {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            pending: vec![(root.as_ref().to_path_buf(), PathBuf::new(), None)],
            skip_hidden: false,
        }
    }

    pub fn skip_hidden(mut self) -> Self {
        self.skip_hidden = true;
        self
    }

    fn visit(
        &mut self,
        path: &Path,
        relative: PathBuf,
        known: Option<fs::FileType>,
    ) -> io::Result<Entry> {
        let file_type = match known {
            Some(file_type) => file_type,
            None => fs::symlink_metadata(path)?.file_type(),
        };
        let kind = if file_type.is_dir() {
            Kind::Directory
        } else if file_type.is_file() {
            Kind::File
        } else if file_type.is_symlink() {
            Kind::Symlink
        } else {
            Kind::Other
        };
        if relative.as_os_str().is_empty() && !matches!(kind, Kind::Directory | Kind::Symlink) {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "tree root is not a directory",
            ));
        }
        if kind == Kind::Directory {
            let mut children = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
            children.sort_by_key(|entry| entry.file_name());
            for child in children.into_iter().rev() {
                let name = child.file_name();
                if self.skip_hidden && name.to_string_lossy().starts_with('.') {
                    continue;
                }
                let file_type = child.file_type()?;
                self.pending
                    .push((child.path(), relative.join(name), Some(file_type)));
            }
        }
        Ok(Entry {
            path: path.to_path_buf(),
            relative,
            kind,
        })
    }
}

impl Iterator for Walk {
    type Item = Result<Entry, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let (path, relative, known) = self.pending.pop()?;
        Some(self.visit(&path, relative, known).map_err(|source| {
            self.pending.clear();
            Error { path, source }
        }))
    }
}

impl std::iter::FusedIterator for Walk {}

#[cfg(test)]
mod tests;
