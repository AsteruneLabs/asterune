use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

#[allow(dead_code)]
#[path = "src/scheme.rs"]
mod scheme;

use scheme::{Channel, Pre, Version};

const OFFICIAL_URL: &str = "https://updates.asterune.com";

fn var(name: &str) -> Option<String> {
    println!("cargo:rerun-if-env-changed={name}");
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn main() {
    let text = var("ASTERUNE_VERSION").unwrap_or_else(|| env("CARGO_PKG_VERSION"));
    let version = Version::parse(&text).unwrap_or_else(|error| panic!("ASTERUNE_VERSION: {error}"));
    let channel = version.channel();
    if let Some(named) = var("ASTERUNE_CHANNEL") {
        assert_eq!(
            named,
            channel.id(),
            "ASTERUNE_CHANNEL={named} but version {text} is on channel {channel}"
        );
    }
    let official = var("ASTERUNE_OFFICIAL").is_some_and(|value| value != "0");
    let development = !official && env("PROFILE") == "debug";
    let commit = var("ASTERUNE_BUILD_COMMIT")
        .or_else(|| if development { None } else { from_git() })
        .unwrap_or_else(|| "unknown".to_owned());
    let date = var("ASTERUNE_BUILD_DATE").or(match version.pre {
        Pre::Nightly { date, .. } => Some(format!(
            "{:04}-{:02}-{:02}",
            date / 10000,
            date / 100 % 100,
            date % 100
        )),
        _ => None,
    });
    let key_file = Path::new(&env("CARGO_MANIFEST_DIR")).join("updates.pub");
    let watched_key = if key_file.is_file() {
        key_file.clone()
    } else {
        PathBuf::from(env("CARGO_MANIFEST_DIR"))
    };
    println!("cargo:rerun-if-changed={}", watched_key.display());
    let updates = match (
        var("ASTERUNE_BUILD_UPDATE_URL"),
        var("ASTERUNE_BUILD_UPDATE_KEY"),
    ) {
        (Some(url), Some(key)) => Some((url, key)),
        (Some(_), None) | (None, Some(_)) => {
            panic!(
                "ASTERUNE_BUILD_UPDATE_URL and ASTERUNE_BUILD_UPDATE_KEY turn updates on together"
            )
        }
        (None, None) if official => {
            let key = std::fs::read_to_string(&key_file).unwrap_or_else(|_| {
                panic!(
                    "an official build checks for updates with the key in {}, which is missing \
                     (docs/releasing.md, \"The signing key\")",
                    key_file.display()
                )
            });
            Some((OFFICIAL_URL.to_owned(), public_key_line(&key)))
        }
        (None, None) => None,
    };
    let updates = updates.filter(|_| channel != Channel::Dev);
    let full = match version.pre {
        Pre::Nightly { .. } if commit != "unknown" => {
            format!("{version}+{}", &commit[..commit.len().min(7)])
        }
        _ => version.to_string(),
    };

    let mut out = String::new();
    let pre = match version.pre {
        Pre::None => "Pre::None".to_owned(),
        Pre::Beta(n) => format!("Pre::Beta({n})"),
        Pre::Nightly { date, n } => format!("Pre::Nightly {{ date: {date}, n: {n} }}"),
        Pre::Dev => "Pre::Dev".to_owned(),
    };
    let channel = match channel {
        Channel::Stable => "Stable",
        Channel::Beta => "Beta",
        Channel::Nightly => "Nightly",
        Channel::Dev => "Dev",
    };
    writeln!(
        out,
        "pub const BUILD: Build = Build {{\n    \
             version: Version::new({}, {}, {}, {pre}),\n    \
             channel: Channel::{channel},\n    \
             full: {full:?},\n    \
             commit: {commit:?},\n    \
             date: {date:?},\n    \
             official: {official},\n    \
             updates: {},\n\
         }};",
        version.year,
        version.release,
        version.patch,
        match &updates {
            Some((url, key)) => format!("Some(Updates {{ url: {url:?}, key: {key:?} }})"),
            None => "None".to_owned(),
        }
    )
    .unwrap();
    let path = PathBuf::from(env("OUT_DIR")).join("build.rs");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(out.as_str()) {
        std::fs::write(path, out).unwrap();
    }
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

fn public_key_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("untrusted comment:"))
        .expect("updates.pub holds no key")
        .to_owned()
}

fn from_git() -> Option<String> {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR")?);
    let git = root
        .ancestors()
        .map(|ancestor| ancestor.join(".git"))
        .find(|path| path.exists())?;
    let git = if git.is_file() {
        let contents = std::fs::read_to_string(&git).ok()?;
        let named = contents.strip_prefix("gitdir:")?.trim();
        let named = Path::new(named);
        if named.is_absolute() {
            named.to_path_buf()
        } else {
            git.parent()?.join(named)
        }
    } else {
        git
    };
    let head = git.join("HEAD");
    println!("cargo:rerun-if-changed={}", head.display());
    if let Some(reference) = std::fs::read_to_string(&head)
        .ok()
        .and_then(|contents| contents.trim().strip_prefix("ref: ").map(str::to_owned))
    {
        let common = std::fs::read_to_string(git.join("commondir"))
            .ok()
            .map(|common| git.join(common.trim()))
            .unwrap_or_else(|| git.clone());
        let loose = common.join(&reference);
        if let Some(watched) = loose.ancestors().find(|path| path.exists()) {
            println!("cargo:rerun-if-changed={}", watched.display());
        }
        let packed = common.join("packed-refs");
        if packed.is_file() {
            println!("cargo:rerun-if-changed={}", packed.display());
        }
    }
    let output = Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .current_dir(&root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let commit = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (!commit.is_empty()).then_some(commit)
}
