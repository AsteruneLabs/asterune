use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

pub const MAX_DEPENDENCY_BYTES: u64 = 64 * 1024 * 1024;

pub fn beside(base: &Path, name: &str) -> Option<PathBuf> {
    if name.starts_with(['/', '\\']) {
        return None;
    }
    let mut path = base.to_path_buf();
    let mut any = false;
    for segment in name.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." || segment.contains(':') || segment.contains('\0') {
            return None;
        }
        path.push(segment);
        any = true;
    }
    any.then_some(path)
}

pub fn uri_is_beside(uri: &str) -> bool {
    if uri.starts_with("data:") {
        return true;
    }
    if uri.contains(':') {
        return false;
    }
    beside(Path::new(""), &percent_decode(uri)).is_some()
}

pub(crate) fn percent_decode(text: &str) -> String {
    let hex = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    };
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && at + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[at + 1]), hex(bytes[at + 2]))
        {
            out.push(high * 16 + low);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn read(path: &Path) -> Result<Vec<u8>> {
    let metadata = asterune_platform::fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        bail!(
            "{} is a symbolic link, which a model may not read through",
            path.display()
        );
    }
    if metadata.len() > MAX_DEPENDENCY_BYTES {
        bail!(
            "{} is larger than a model's dependency can be",
            path.display()
        );
    }
    Ok(asterune_platform::fs::read(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependency_path_confined() {
        let base = Path::new("/models/crate");
        assert_eq!(beside(base, "crate.mtl"), Some(base.join("crate.mtl")));
        assert_eq!(
            beside(base, "textures\\wood.png"),
            Some(base.join("textures").join("wood.png"))
        );
        assert_eq!(
            beside(base, "./maps/wood.png"),
            Some(base.join("maps").join("wood.png"))
        );
        assert_eq!(beside(base, "../secret.mtl"), None);
        assert_eq!(beside(base, "/etc/passwd"), None);
        assert_eq!(beside(base, "C:\\Windows\\win.ini"), None);
        assert_eq!(beside(base, ""), None);
    }

    #[test]
    fn gltf_uri_path_confined() {
        assert!(uri_is_beside("buffer.bin"));
        assert!(uri_is_beside("data:application/octet-stream;base64,AAAA"));
        assert!(uri_is_beside("maps/wood%20grain.png"));
        assert!(!uri_is_beside("../buffer.bin"));
        assert!(!uri_is_beside("%2e%2e/buffer.bin"));
        assert!(!uri_is_beside("file:///etc/passwd"));
        assert!(!uri_is_beside("file:/etc/passwd"));
    }

    #[test]
    fn malformed_escapes_next_to_unicode_do_not_panic() {
        assert_eq!(percent_decode("café%€%.png"), "café%€%.png");
        assert_eq!(percent_decode("caf%C3%A9.png"), "café.png");
    }
}
