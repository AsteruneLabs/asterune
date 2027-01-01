use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::Error;

#[cfg(not(target_family = "wasm"))]
mod requests;
#[cfg(not(target_family = "wasm"))]
pub use requests::{Client, client, download, fetch};

#[cfg(target_family = "wasm")]
mod page {
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::manifest::Artifact;

    pub struct Client;

    fn unavailable() -> Error {
        Error::Network("a web page is updated by the site it comes from".into())
    }

    pub fn client() -> Result<Client, Error> {
        Err(unavailable())
    }

    pub fn fetch(_: &Client, _: &str, _: u64) -> Result<Vec<u8>, Error> {
        Err(unavailable())
    }

    pub fn download(
        _: &Client,
        _: &Artifact,
        _: &Path,
        _: &mut dyn FnMut(Progress),
        _: &AtomicBool,
    ) -> Result<(), Error> {
        Err(unavailable())
    }
}
#[cfg(target_family = "wasm")]
pub use page::{Client, client, download, fetch};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.done as f64 / self.total as f64).clamp(0.0, 1.0) as f32
        }
    }
}

pub fn part_path(destination: &Path) -> PathBuf {
    let mut name = destination.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    destination.with_file_name(name)
}

pub fn sha256_file(path: &Path) -> Result<String, Error> {
    let mut hasher = Sha256::new();
    let mut file = asterune_platform::fs::File::open(path)?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

pub fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
