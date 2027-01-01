mod error;
mod format;
mod key;
pub mod keyslot;
mod read;
mod write;

pub use error::Error;
pub use format::{BLOCK_SIZE, EXTENSION, FORMAT_VERSION};
pub use key::Key;
pub use read::{Entry, EntryReader, Volume};
pub use write::{Packing, Target, WriteOptions, Writer, Written, WrittenEntry};

pub type Result<T> = std::result::Result<T, Error>;

pub fn volume_path(first: &std::path::Path, index: u16) -> std::path::PathBuf {
    if index == 0 {
        return first.to_path_buf();
    }
    let stem = first
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "volume".to_owned());
    first.with_file_name(format!("{stem}.{index:03}.{EXTENSION}"))
}

pub fn normalize_path(path: &str) -> Result<String> {
    let path = path.replace('\\', "/");
    let trimmed = path.trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(Error::Path(path.clone()));
    }
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains('\0') {
            return Err(Error::Path(path.clone()));
        }
    }
    Ok(trimmed.to_owned())
}

#[cfg(test)]
mod tests;
