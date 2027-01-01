use crate::runtime::types::Runtime;

const MAX_CONTENT_FILE_BYTES: u64 = 64 * 1024 * 1024;

fn content_type_for_path(path: &std::path::Path) -> Option<String> {
    let value = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp3" => "audio/mpeg",
        "glb" => "model/gltf-binary",
        "astx" => "application/x-asterune-astx",
        "mesh" => "application/x-asterune-mesh",
        _ => "application/octet-stream",
    };
    Some(value.to_owned())
}

fn safe_asset_path(root: &std::path::Path, content_id: &str) -> Result<std::path::PathBuf, String> {
    if let Some(id) = content_id.strip_prefix("astassetid://") {
        if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("asset id is invalid".to_owned());
        }
        let direct = root.join(id);
        if direct.is_file() {
            return Ok(direct);
        }
        for extension in [
            "astx", "glb", "png", "jpg", "jpeg", "webp", "gif", "ogg", "wav", "mp3", "mesh", "bin",
        ] {
            let candidate = root.join(format!("{id}.{extension}"));
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        return Err(format!("asset {id} is unavailable"));
    }
    if let Some(relative) = content_id.strip_prefix("astasset://") {
        let relative = std::path::Path::new(relative);
        if relative.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        }) {
            return Err("content path escapes the asset directory".to_owned());
        }
        return Ok(root.join(relative));
    }
    Err("remote content fetch is not configured; WB-07 supplies the asset endpoint".to_owned())
}

fn read_development_content(
    root: Option<&std::path::PathBuf>,
    content_id: &str,
) -> Result<asterune_game_core::ContentResponse, String> {
    let root = root
        .ok_or_else(|| "ContentProvider is not configured (set ASTERUNE_CONTENT_DIR)".to_owned())?;
    let path = safe_asset_path(root, content_id)?;
    let canonical_root = asterune_fs::canonicalize(root)
        .map_err(|error| format!("content directory is unavailable: {error}"))?;
    let path = asterune_fs::canonicalize(&path)
        .map_err(|error| format!("content {content_id} is unavailable: {error}"))?;
    if !path.starts_with(&canonical_root) {
        return Err("content path escapes the asset directory".to_owned());
    }
    let metadata = std::fs::metadata(&path)
        .map_err(|error| format!("content {content_id} is unavailable: {error}"))?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_CONTENT_FILE_BYTES {
        return Err(format!("content {content_id} has an invalid size or type"));
    }
    let bytes = std::fs::read(&path)
        .map_err(|error| format!("content {content_id} could not be read: {error}"))?;
    Ok(asterune_game_core::ContentResponse {
        bytes,
        content_type: content_type_for_path(&path),
    })
}

#[derive(Clone, Debug, Default)]
pub struct DevelopmentContent {
    root: Option<std::path::PathBuf>,
}

impl DevelopmentContent {
    pub fn from_env() -> Self {
        Self {
            root: asterune_env::CONTENT_DIR
                .os()
                .or_else(|| asterune_env::ASSET_DIR.os())
                .map(std::path::PathBuf::from),
        }
    }

    pub fn at(root: std::path::PathBuf) -> Self {
        Self { root: Some(root) }
    }
}

impl asterune_game_core::providers::ContentProvider for DevelopmentContent {
    fn load(
        &mut self,
        content_id: &str,
    ) -> asterune_game_core::providers::Answer<asterune_game_core::ContentResponse> {
        read_development_content(self.root.as_ref(), content_id)
            .map_err(asterune_game_core::providers::ServiceError::Failed)
    }
}

impl Runtime {
    pub(super) fn flush_content_requests(&mut self) {
        self.providers.settle_content(&mut self.world.borrow_mut());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn development_content_resolver_sandboxed() {
        let root = asterune_testkit::scratch_path("content");
        std::fs::create_dir_all(root.join("textures")).unwrap();
        std::fs::write(root.join("10.png"), b"real-png-bytes").unwrap();
        std::fs::write(root.join("textures/icon.bin"), b"asset-bytes").unwrap();

        let numeric = read_development_content(Some(&root), "astassetid://10").unwrap();
        assert_eq!(numeric.bytes, b"real-png-bytes");
        assert_eq!(numeric.content_type.as_deref(), Some("image/png"));
        let bundled =
            read_development_content(Some(&root), "astasset://textures/icon.bin").unwrap();
        assert_eq!(bundled.bytes, b"asset-bytes");
        assert!(safe_asset_path(&root, "astasset://../secret").is_err());
        assert!(read_development_content(Some(&root), "https://example.com/a.png").is_err());
        assert!(read_development_content(Some(&root), "example://10").is_err());
        assert!(read_development_content(Some(&root), "example://textures/icon.bin").is_err());

        std::fs::remove_dir_all(root).unwrap();
    }
}
