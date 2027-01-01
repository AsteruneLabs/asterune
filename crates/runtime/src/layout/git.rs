use std::path::Path;

const LFS_ASSETS: [&str; 19] = [
    "png", "jpg", "jpeg", "webp", "ktx2", "dds", "hdr", "exr", "tga", "ogg", "wav", "flac", "mp3",
    "mp4", "webm", "ttf", "otf", "astbake", "glb",
];

pub fn gitignore(rust: bool) -> String {
    let mut text = String::from(
        "# Made by Asterune: caches, history, run snapshots and per-user state.\n/.asterune/\n/sourcemap.json\n",
    );
    if rust {
        text.push_str("/target/\n/.cargo/config.toml\n");
    }
    text
}

pub fn gitattributes(lfs: bool) -> String {
    let mut text = String::from(
        "# Made by Asterune.\n*.json text eol=lf\n*.astra text eol=lf\nscenes/**/*.json merge=asterune\nServer/**/*.json merge=asterune\nClient/**/*.json merge=asterune\nShared/**/*.json merge=asterune\nMaterials/**/*.json merge=asterune\n",
    );
    if lfs {
        text.push_str("blobs/** filter=lfs diff=lfs merge=lfs -text\n*.region filter=lfs diff=lfs merge=lfs -text\n*.cell filter=lfs diff=lfs merge=lfs -text\n");
        for extension in LFS_ASSETS {
            text.push_str(&format!(
                "assets/**/*.{extension} filter=lfs diff=lfs merge=lfs -text\n"
            ));
        }
    } else {
        text.push_str("blobs/** binary\n*.region binary\n*.cell binary\n");
    }
    text
}

fn repository_of(root: &Path) -> Option<std::path::PathBuf> {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(root)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let top = std::path::PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    let own = asterune_fs::canonicalize(root).ok()? == asterune_fs::canonicalize(&top).ok()?;
    (!own).then_some(top)
}

pub fn lfs_available() -> bool {
    std::process::Command::new("git-lfs")
        .arg("version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub fn write_git_files(root: &Path, rust: bool) -> std::io::Result<()> {
    let ignore = root.join(".gitignore");
    let mut text = gitignore(rust);
    if let Ok(existing) = asterune_platform::fs::read_to_string(&ignore) {
        for line in existing.lines() {
            if !text.lines().any(|ours| ours == line) && !line.starts_with("# Made by Asterune") {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    asterune_fs::atomic::write(&ignore, text.as_bytes())?;
    let attributes = root.join(".gitattributes");
    let lfs = match asterune_platform::fs::read_to_string(&attributes) {
        Ok(existing) if existing.contains("filter=lfs") => true,
        _ => match repository_of(root) {
            Some(top) => asterune_platform::fs::read_to_string(top.join(".gitattributes"))
                .is_ok_and(|text| text.contains("filter=lfs")),
            None => lfs_available(),
        },
    };
    asterune_fs::atomic::write(&attributes, gitattributes(lfs).as_bytes())
}

pub const MERGE_DRIVER: &str = "asterune merge-driver %O %A %B %P";

pub fn init_merge_driver(root: &Path, driver: &str) -> std::io::Result<bool> {
    let inside = std::process::Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(root)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !inside {
        return Ok(false);
    }
    for (key, value) in [
        (
            "merge.asterune.name",
            "Asterune scene files, merged per instance",
        ),
        ("merge.asterune.driver", driver),
    ] {
        std::process::Command::new("git")
            .args(["config", key, value])
            .current_dir(root)
            .status()?;
    }
    Ok(true)
}
