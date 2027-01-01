use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const DIRECTORY: &str = "natives";

pub const LIST_FILE: &str = "natives.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeLibrary {
    pub name: String,
    pub platform: String,
    pub file: String,
    pub sha256: String,
}

pub fn platform_key() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux-x86_64"),
        ("linux", "aarch64") => Some("linux-aarch64"),
        ("windows", "x86_64") => Some("windows-x86_64"),
        ("macos", "x86_64") => Some("macos-x86_64"),
        ("macos", "aarch64") => Some("macos-aarch64"),
        _ => None,
    }
}

pub fn is_inside(file: &str) -> bool {
    let path = Path::new(file);
    !file.is_empty()
        && !path.is_absolute()
        && !path.components().any(|part| {
            matches!(
                part,
                Component::ParentDir | Component::Prefix(_) | Component::RootDir
            )
        })
}

pub fn for_this_platform(
    natives: &[NativeLibrary],
    base: &Path,
) -> Vec<(String, PathBuf, Option<String>)> {
    let platform = platform_key();
    natives
        .iter()
        .filter(|native| Some(native.platform.as_str()) == platform && is_inside(&native.file))
        .map(|native| {
            (
                native.name.clone(),
                base.join(&native.file),
                Some(native.sha256.clone()),
            )
        })
        .collect()
}

pub fn read_list(path: &Path) -> Result<Vec<NativeLibrary>, String> {
    let bytes = asterune_platform::fs::read(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let natives: Vec<NativeLibrary> =
        serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    if let Some(outside) = natives.iter().find(|native| !is_inside(&native.file)) {
        return Err(format!(
            "{}: '{}' is outside its folder",
            path.display(),
            outside.file
        ));
    }
    Ok(natives)
}

pub fn write_list(path: &Path, natives: &[NativeLibrary]) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(natives).expect("plain JSON");
    asterune_fs::atomic::write(path, format!("{json}\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(platform: &str, file: &str) -> NativeLibrary {
        NativeLibrary {
            name: "noise".into(),
            platform: platform.into(),
            file: file.into(),
            sha256: "ab".into(),
        }
    }

    #[test]
    fn natives_load_only_for_current_platform() {
        let here = platform_key().expect("tests run on an export platform");
        let other = if here == "linux-x86_64" {
            "windows-x86_64"
        } else {
            "linux-x86_64"
        };
        let natives = [
            library(other, "natives/noise.dll"),
            library(here, "natives/noise.so"),
        ];
        let base = Path::new("/game");
        assert_eq!(
            for_this_platform(&natives, base),
            [(
                "noise".to_owned(),
                base.join("natives/noise.so"),
                Some("ab".to_owned())
            )]
        );
    }

    #[test]
    fn list_naming_file_outside_refused() {
        let folder = std::env::temp_dir().join(format!("asterune-natives-{}", std::process::id()));
        asterune_platform::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(LIST_FILE);
        let here = platform_key().unwrap();
        write_list(&path, &[library(here, "natives/noise.so")]).unwrap();
        assert_eq!(
            read_list(&path).unwrap(),
            [library(here, "natives/noise.so")]
        );
        write_list(&path, &[library(here, "../elsewhere/noise.so")]).unwrap();
        let error = read_list(&path).unwrap_err();
        assert!(
            error.contains("'../elsewhere/noise.so' is outside"),
            "{error}"
        );
        asterune_platform::fs::remove_dir_all(folder).unwrap();
    }
}
