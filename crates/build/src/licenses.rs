use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

use asterune_platform::fs;
use serde_json::Value;

use crate::native::BuildError;

pub const FILE: &str = "asterune-licenses.txt";

const ENGINE: &str = include_str!("../../../LICENSE.md");

const MIT: &str = include_str!("../licenses/MIT.txt");
const APACHE: &str = include_str!("../licenses/Apache-2.0.txt");
const LLVM_EXCEPTION: &str = include_str!("../licenses/LLVM-exception.txt");

const STANDARD: &[(&str, &[&str])] = &[
    ("MIT", &[MIT]),
    ("Apache-2.0", &[APACHE]),
    ("Apache-2.0 WITH LLVM-exception", &[APACHE, LLVM_EXCEPTION]),
    ("BSL-1.0", &[include_str!("../licenses/BSL-1.0.txt")]),
    (
        "BSD-2-Clause",
        &[include_str!("../licenses/BSD-2-Clause.txt")],
    ),
    (
        "BSD-3-Clause",
        &[include_str!("../licenses/BSD-3-Clause.txt")],
    ),
];

struct Bundled {
    with: &'static str,
    on: &'static str,
    title: &'static str,
    texts: &'static [&'static str],
}

const BUNDLED: &[Bundled] = &[
    Bundled {
        with: "",
        on: "",
        title: "Rust standard library (https://www.rust-lang.org)",
        texts: &["Copyright (c) The Rust Project Contributors\n", MIT],
    },
    Bundled {
        with: "asterune-luau-vm",
        on: "",
        title: "Luau (https://luau.org)",
        texts: &[include_str!("../../luau-vm/tests/conformance/LICENSE.txt")],
    },
    Bundled {
        with: "asterune-luau",
        on: "",
        title: "mlua (https://github.com/mlua-rs/mlua)",
        texts: &[include_str!("../../luau/LICENSE-MLUA")],
    },
    Bundled {
        with: "asterune-text",
        on: "",
        title: "IBM Plex fonts (https://github.com/IBM/plex)",
        texts: &[include_str!("../../text/assets/fonts/fallback/OFL.txt")],
    },
    Bundled {
        with: "asterune-text",
        on: "",
        title: "Inter font (https://github.com/rsms/inter)",
        texts: &[include_str!(
            "../../text/assets/fonts/fallback/Inter-OFL.txt"
        )],
    },
    Bundled {
        with: "asterune-text",
        on: "",
        title: "Bricolage Grotesque font (https://github.com/ateliertriay/bricolage)",
        texts: &[include_str!(
            "../../text/assets/fonts/BricolageGrotesque-OFL.txt"
        )],
    },
    Bundled {
        with: "asterune-studio",
        on: "windows",
        title: "Funnel Display font (https://github.com/Dicotype/Funnel)",
        texts: &[include_str!(
            "../../../engine/platform/installer/fonts/FunnelDisplay-OFL.txt"
        )],
    },
    Bundled {
        with: "asterune-render",
        on: "",
        title: "SMAA (https://github.com/iryoku/smaa)",
        texts: &[include_str!("../../render/data/smaa/LICENSE.txt")],
    },
    Bundled {
        with: "asterune-render",
        on: "",
        title: "Depth of field from Godot Engine (https://godotengine.org)",
        texts: &[
            "Copyright (c) 2014-present Godot Engine contributors (see AUTHORS.md).\n\
             Copyright (c) 2007-2014 Juan Linietsky, Ariel Manzur.\n",
            MIT,
        ],
    },
    Bundled {
        with: "asterune-render",
        on: "",
        title: "Sharpening from AMD FidelityFX, by way of Bevy (https://bevy.org)",
        texts: &[
            "Copyright (c) 2022 Advanced Micro Devices, Inc. All rights reserved.\n",
            MIT,
        ],
    },
    Bundled {
        with: "asterune-render",
        on: "",
        title: "Text contrast from Windows Terminal (https://github.com/microsoft/terminal)",
        texts: &[
            "Copyright (c) Microsoft Corporation. All rights reserved.\n",
            MIT,
        ],
    },
    Bundled {
        with: "asterune-project-assets",
        on: "",
        title: "Phosphor icons (https://phosphoricons.com)",
        texts: &[include_str!("../../../engine/assets/icons/class/LICENSE")],
    },
    Bundled {
        with: "asterune-project-assets",
        on: "",
        title: "Twemoji (https://github.com/jdecked/twemoji)",
        texts: &[include_str!("../../../engine/assets/emoji/LICENSE")],
    },
    Bundled {
        with: "asterune-engine",
        on: "",
        title: "VR hand models (https://github.com/immersive-web/webxr-input-profiles)",
        texts: &[include_str!(
            "../../../engine/packages/asterune/vr/art/LICENSE.md"
        )],
    },
    Bundled {
        with: "asterune-render",
        on: "windows",
        title: "DirectX Shader Compiler (https://github.com/microsoft/DirectXShaderCompiler)",
        texts: &[include_str!("../licenses/DirectXShaderCompiler.txt")],
    },
];

#[derive(Clone, Copy, Debug)]
pub struct Program<'a> {
    pub directory: &'a Path,
    pub triple: &'a str,
    pub features: Option<&'a str>,
    pub config: Option<&'a str>,
}

#[derive(Debug)]
pub struct Notices {
    pub text: String,
    pub without_text: Vec<String>,
}

pub fn collect(program: &Program) -> Result<Notices, BuildError> {
    let wanted = linked(program)?;
    let metadata: Value = serde_json::from_str(&cargo(
        program,
        &[
            "metadata",
            "--format-version=1",
            "--filter-platform",
            program.triple,
        ],
    )?)
    .map_err(|error| BuildError::Cargo(format!("cargo metadata: {error}")))?;
    let packages = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Package::read)
        .filter(|package| wanted.contains(&(package.name.clone(), package.version.clone())));
    Ok(write(packages.collect(), |bundled| {
        program.triple.contains(bundled.on)
            && (bundled.with.is_empty() || wanted.iter().any(|(name, _)| name == bundled.with))
    }))
}

pub fn engine_only() -> String {
    write(Vec::new(), |_| true).text
}

fn linked(program: &Program) -> Result<BTreeSet<(String, String)>, BuildError> {
    let mut args = vec![
        "tree",
        "--target",
        program.triple,
        "--edges",
        "normal,no-proc-macro",
        "--prefix",
        "none",
        "--format",
        "{p}",
    ];
    if let Some(features) = program.features {
        args.extend(["--no-default-features", "--features", features]);
    }
    Ok(cargo(program, &args)?
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let name = words.next()?;
            let version = words.next()?.strip_prefix('v')?;
            Some((name.to_owned(), version.to_owned()))
        })
        .collect())
}

fn cargo(program: &Program, args: &[&str]) -> Result<String, BuildError> {
    let directory = std::path::absolute(program.directory)
        .map_err(|error| BuildError::Cargo(error.to_string()))?;
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args(args)
        .args(
            program
                .config
                .into_iter()
                .flat_map(|config| ["--config", config]),
        )
        .arg("--manifest-path")
        .arg(directory.join("Cargo.toml"))
        .current_dir(&directory)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| BuildError::Cargo(format!("cannot start cargo: {error}")))?;
    if !output.status.success() {
        return Err(BuildError::Cargo(format!(
            "cargo {} failed: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

struct Package {
    name: String,
    version: String,
    license: String,
    authors: Vec<String>,
    directory: PathBuf,
    published: bool,
}

impl Package {
    fn read(package: &Value) -> Option<Self> {
        let text = |key: &str| package[key].as_str().unwrap_or_default().to_owned();
        Some(Self {
            name: text("name"),
            version: text("version"),
            license: text("license"),
            authors: package["authors"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|author| {
                    author
                        .split('<')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_owned()
                })
                .filter(|author| !author.is_empty())
                .collect(),
            directory: Path::new(package["manifest_path"].as_str()?)
                .parent()?
                .to_owned(),
            published: !package["source"].is_null(),
        })
    }

    fn is_engine(&self) -> bool {
        self.name == "asterune" || self.name.starts_with("asterune-")
    }

    fn title(&self) -> String {
        let Self { name, version, .. } = self;
        if self.published {
            format!("{name} {version} (https://crates.io/crates/{name}/{version})")
        } else {
            format!("{name} {version}")
        }
    }

    fn texts(&self) -> Vec<String> {
        let mut own = Vec::new();
        let mut inside = Vec::new();
        find_texts(&self.directory, 0, self.published, &mut own, &mut inside);
        let name = |path: &PathBuf| {
            path.file_name()
                .map(|name| name.to_string_lossy().to_ascii_uppercase())
                .unwrap_or_default()
        };
        // A package offered under a choice of licenses is taken under MIT.
        if alternatives(&self.license).is_some_and(|all| all.contains(&"MIT"))
            && own.iter().any(|path| name(path).contains("MIT"))
        {
            own.retain(|path| {
                let name = name(path);
                ["MIT", "NOTICE", "COPYRIGHT"]
                    .iter()
                    .any(|kept| name.contains(kept))
            });
        }
        let texts: Vec<String> = own
            .iter()
            .chain(&inside)
            .filter_map(|path| fs::read(path).ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).replace('\r', ""))
            .filter(|text| !text.trim().is_empty())
            .collect();
        if own.is_empty() && self.published {
            return self.standard_text().into_iter().chain(texts).collect();
        }
        texts
    }

    fn standard_text(&self) -> Option<String> {
        let offered = alternatives(&self.license)?;
        let (_, texts) = STANDARD.iter().find(|(id, _)| offered.contains(id))?;
        let holders = if self.authors.is_empty() {
            format!("the {} authors", self.name)
        } else {
            self.authors.join(", ")
        };
        Some(format!("Copyright (c) {holders}\n\n{}", texts.join("\n")))
    }
}

fn alternatives(license: &str) -> Option<Vec<&str>> {
    (!license.contains(" AND ")).then(|| {
        license
            .split(" OR ")
            .flat_map(|part| part.split('/'))
            .map(str::trim)
            .collect()
    })
}

const NESTED: usize = 4;
const LARGEST: u64 = 256 * 1024;

fn find_texts(
    directory: &Path,
    depth: usize,
    nested: bool,
    own: &mut Vec<PathBuf>,
    inside: &mut Vec<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if fs::is_dir(&path) {
            let skipped = ["tests", "benches", "examples", "docs", "assets", "target"];
            if nested && depth < NESTED && !name.starts_with('.') && !skipped.contains(&&*name) {
                find_texts(&path, depth + 1, nested, own, inside);
            }
        } else if is_license_file(&name)
            && fs::metadata(&path).is_ok_and(|meta| meta.len() <= LARGEST)
        {
            if depth == 0 { &mut *own } else { &mut *inside }.push(path);
        }
    }
}

fn is_license_file(name: &str) -> bool {
    let text = match name.rsplit_once('.') {
        Some((_, extension)) => {
            !["rs", "py", "sh", "c", "h", "json", "toml", "html"].contains(&extension)
        }
        None => true,
    };
    text && [
        "license",
        "licence",
        "unlicense",
        "copying",
        "notice",
        "copyright",
    ]
    .iter()
    .any(|stem| name.starts_with(stem))
}

#[derive(Default)]
struct Texts {
    groups: BTreeMap<String, Group>,
}

struct Group {
    body: String,
    covers: Vec<(String, String)>,
}

impl Texts {
    fn add(&mut self, title: &str, text: &str) {
        const GRANT: &str = "Permission is hereby granted, free of charge";
        let (notice, body) = text.split_at(text.find(GRANT).unwrap_or(0));
        let same: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
        self.groups
            .entry(same)
            .or_insert_with(|| Group {
                body: body.trim().to_owned(),
                covers: Vec::new(),
            })
            .covers
            .push((title.to_owned(), notice.trim().to_owned()));
    }
}

fn write(mut packages: Vec<Package>, includes: impl Fn(&Bundled) -> bool) -> Notices {
    let mut texts = Texts::default();
    for bundled in BUNDLED.iter().filter(|bundled| includes(bundled)) {
        texts.add(bundled.title, &bundled.texts.join("\n"));
    }
    packages.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    let mut without_text = Vec::new();
    for package in packages.iter().filter(|package| !package.is_engine()) {
        let found = package.texts();
        if found.is_empty() && package.published {
            without_text.push(format!("{} ({})", package.title(), package.license));
        }
        for text in found {
            texts.add(&package.title(), &text);
        }
    }
    let rule = "=".repeat(80);
    let mut out = format!(
        "This program is made with Asterune (https://asterune.com), under this license:\n\n{}\n\n\
         {rule}\n\n\
         It also contains the software and content below, each under the license that follows it. \
         The source code of each package is at the address beside its name.\n",
        ENGINE.trim()
    );
    for group in texts.groups.values() {
        out.push_str(&format!("\n{rule}\n\n"));
        let mut by_notice: Vec<(&str, Vec<&str>)> = Vec::new();
        let mut at = HashMap::new();
        for (title, notice) in &group.covers {
            let index = *at.entry(notice.as_str()).or_insert_with(|| {
                by_notice.push((notice, Vec::new()));
                by_notice.len() - 1
            });
            let titles = &mut by_notice[index].1;
            if !titles.contains(&title.as_str()) {
                titles.push(title);
            }
        }
        for (notice, titles) in by_notice {
            for title in titles {
                out.push_str(&format!("- {title}\n"));
            }
            if !notice.is_empty() {
                out.push_str(&format!("\n{notice}\n"));
            }
            out.push('\n');
        }
        out.push_str(&group.body);
        out.push('\n');
    }
    if !without_text.is_empty() {
        out.push_str(&format!(
            "\n{rule}\n\nPackages that carry no license text:\n\n- {}\n",
            without_text.join("\n- ")
        ));
    }
    Notices {
        text: out,
        without_text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(directory: &Path, name: &str, license: &str, files: &[(&str, &str)]) -> Package {
        let directory = directory.join(name);
        for (path, text) in files {
            let path = directory.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Package {
            name: name.to_owned(),
            version: "1.2.3".to_owned(),
            license: license.to_owned(),
            authors: vec!["Ada".to_owned()],
            directory,
            published: true,
        }
    }

    #[test]
    fn notices_keep_every_copyright_and_share_license_text() {
        let root = tempfile::tempdir().unwrap();
        let grant = "Permission is hereby granted, free of charge, to all.\nNo warranty.";
        let rewrapped = grant.replace("free of charge, to", "free of charge,\n  to");
        let notices = write(
            vec![
                package(
                    root.path(),
                    "one",
                    "MIT OR Apache-2.0",
                    &[
                        ("LICENSE-MIT", &format!("Copyright One\n\n{grant}")),
                        ("LICENSE-APACHE", "Apache terms"),
                        ("vendored/COPYING", "Vendored terms"),
                    ],
                ),
                package(
                    root.path(),
                    "two",
                    "MIT",
                    &[("LICENSE", &format!("Copyright Two\n\n{rewrapped}"))],
                ),
            ],
            |_| false,
        );
        let text = &notices.text;
        for kept in [
            "Copyright (c) 2024-2026 Asterune Labs",
            "one 1.2.3 (https://crates.io/crates/one/1.2.3)",
            "Copyright One",
            "Copyright Two",
            "Vendored terms",
        ] {
            assert!(text.contains(kept), "{kept} is missing: {text}");
        }
        assert_eq!(text.matches("No warranty.").count(), 1);
        assert!(!text.contains("Apache terms"));
    }

    #[test]
    fn package_without_text_uses_standard_license_or_is_reported() {
        let root = tempfile::tempdir().unwrap();
        let notices = write(
            vec![
                package(root.path(), "plain", "Apache-2.0/MIT", &[]),
                package(root.path(), "odd", "Custom-1.0", &[]),
            ],
            |_| false,
        );
        assert!(notices.text.contains("Copyright (c) Ada"));
        assert!(notices.text.contains("THE SOFTWARE IS PROVIDED \"AS IS\""));
        assert_eq!(
            notices.without_text,
            ["odd 1.2.3 (https://crates.io/crates/odd/1.2.3) (Custom-1.0)"]
        );
    }

    #[test]
    fn shader_compiler_notice_covers_windows_only() {
        let covered = |triple| {
            collect(&Program {
                directory: &Path::new(env!("CARGO_MANIFEST_DIR")).join("../render"),
                triple,
                features: None,
                config: None,
            })
            .unwrap()
            .text
            .contains("- DirectX Shader Compiler ")
        };
        assert!(covered("x86_64-pc-windows-msvc"));
        assert!(!covered("x86_64-unknown-linux-gnu"));
    }

    #[test]
    fn server_notices_cover_linked_packages_only() {
        let notices = collect(&Program {
            directory: &Path::new(env!("CARGO_MANIFEST_DIR")).join("../server"),
            triple: "x86_64-unknown-linux-gnu",
            features: None,
            config: None,
        })
        .unwrap();
        assert!(
            notices.without_text.is_empty(),
            "{:?}",
            notices.without_text
        );
        let covers = |name: &str| notices.text.contains(&format!("- {name} "));
        assert!(covers("serde") && covers("Luau"));
        assert!(notices.text.contains("Roblox Corporation"));
        assert!(!covers("winit") && !covers("Phosphor"));
        assert!(!covers("serde_derive") && !covers("asterune-runtime"));
    }
}
