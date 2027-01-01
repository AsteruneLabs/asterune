use asterune_platform::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    Options::default().write(path, bytes)
}

pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    Options::default().private(true).write(path, bytes)
}

pub fn copy(path: &Path, source: &Path) -> io::Result<()> {
    Options::default().write_with(path, |file| {
        io::copy(&mut File::open(source)?, file).map(|_| ())
    })
}

pub fn write_with(path: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    Options::default().write_with(path, fill)
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    private: bool,
    sync: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            private: false,
            sync: true,
        }
    }
}

impl Options {
    pub fn private(mut self, private: bool) -> Self {
        self.private = private;
        self
    }

    pub fn sync(mut self, sync: bool) -> Self {
        self.sync = sync;
        self
    }

    pub fn write(self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.write_with(path, |file| file.write_all(bytes))
    }

    pub fn write_with(
        self,
        path: &Path,
        fill: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut temporary = Temporary::create(path, self.private)?;
        let file = temporary.file.as_mut().expect("temporary is open");
        fill(file)?;
        if self.sync {
            file.sync_all()?;
        }
        drop(temporary.file.take());
        replace(&temporary.path, path)?;
        temporary.committed = true;
        Ok(())
    }
}

fn replace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let deadline = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs(2);
        let mut pause = asterune_platform::time::Duration::from_millis(1);
        loop {
            match fs::rename(from, to) {
                Err(error)
                    if error.kind() == io::ErrorKind::PermissionDenied
                        && asterune_platform::time::Instant::now() < deadline =>
                {
                    asterune_platform::thread::sleep(pause);
                    pause = (pause * 2).min(asterune_platform::time::Duration::from_millis(100));
                }
                other => return other,
            }
        }
    }
    #[cfg(not(windows))]
    {
        fs::rename(from, to)
    }
}

struct Temporary {
    path: PathBuf,
    file: Option<File>,
    committed: bool,
}

impl Temporary {
    fn create(destination: &Path, private: bool) -> io::Result<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        if destination.file_name().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a file name",
            ));
        }
        let directory = destination.parent().unwrap_or_else(|| Path::new(""));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        #[cfg(not(unix))]
        let _ = private;
        loop {
            let path = directory.join(format!(
                ".asterune-{}-{}.tmp",
                asterune_platform::process_id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            match options.open(&path) {
                Ok(file) => {
                    return Ok(Self {
                        path,
                        file: Some(file),
                        committed: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.committed {
            drop(self.file.take());
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests;
