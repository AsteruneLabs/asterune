use std::path::PathBuf;

use super::BuildError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desktop {
    LinuxX64,
    LinuxArm64,
    WindowsX64,
    MacX64,
    MacArm64,
}

impl Desktop {
    pub const ALL: [Desktop; 5] = [
        Desktop::LinuxX64,
        Desktop::LinuxArm64,
        Desktop::WindowsX64,
        Desktop::MacX64,
        Desktop::MacArm64,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Desktop::LinuxX64 => "linux-x86_64",
            Desktop::LinuxArm64 => "linux-aarch64",
            Desktop::WindowsX64 => "windows-x86_64",
            Desktop::MacX64 => "macos-x86_64",
            Desktop::MacArm64 => "macos-aarch64",
        }
    }

    pub fn parse(key: &str) -> Option<Desktop> {
        Desktop::ALL
            .into_iter()
            .find(|desktop| desktop.key() == key)
    }

    pub fn triple(self) -> &'static str {
        match self {
            Desktop::LinuxX64 => "x86_64-unknown-linux-gnu",
            Desktop::LinuxArm64 => "aarch64-unknown-linux-gnu",
            Desktop::WindowsX64 => "x86_64-pc-windows-msvc",
            Desktop::MacX64 => "x86_64-apple-darwin",
            Desktop::MacArm64 => "aarch64-apple-darwin",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Desktop::LinuxX64 => "Linux 64-bit",
            Desktop::LinuxArm64 => "Linux ARM 64-bit",
            Desktop::WindowsX64 => "Windows 64-bit",
            Desktop::MacX64 => "macOS Intel",
            Desktop::MacArm64 => "macOS Apple silicon",
        }
    }

    pub fn host() -> Option<Desktop> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("linux", "x86_64") => Some(Desktop::LinuxX64),
            ("linux", "aarch64") => Some(Desktop::LinuxArm64),
            ("windows", "x86_64") => Some(Desktop::WindowsX64),
            ("macos", "x86_64") => Some(Desktop::MacX64),
            ("macos", "aarch64") => Some(Desktop::MacArm64),
            _ => None,
        }
    }

    fn is_mac(self) -> bool {
        matches!(self, Desktop::MacX64 | Desktop::MacArm64)
    }

    fn is_windows(self) -> bool {
        self == Desktop::WindowsX64
    }

    pub fn exe_suffix(self) -> &'static str {
        if self.is_windows() { ".exe" } else { "" }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Toolchain {
    pub program: PathBuf,
    pub subcommand: Vec<String>,
    pub triple: &'static str,
    pub env: Vec<(String, String)>,
}

pub struct Found {
    pub programs: Vec<String>,
    pub targets: Vec<String>,
}

impl Found {
    pub fn here() -> Found {
        let wanted = [
            "cargo-xwin",
            "cargo-zigbuild",
            "zig",
            "clang",
            "lld-link",
            "x86_64-w64-mingw32-gcc",
            "aarch64-linux-gnu-gcc",
        ];
        let programs = wanted
            .iter()
            .filter(|name| super::android::find_program(name).is_some())
            .map(|name| (*name).to_owned())
            .collect();
        let targets = std::process::Command::new("rustup")
            .args(["target", "list", "--installed"])
            .output()
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(|line| line.trim().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        Found { programs, targets }
    }

    fn has(&self, program: &str) -> bool {
        self.programs.iter().any(|have| have == program)
    }

    fn has_target(&self, triple: &str) -> bool {
        self.targets.iter().any(|have| have == triple)
    }
}

pub fn toolchain(
    target: Desktop,
    host: Desktop,
    found: &Found,
) -> Result<Option<Toolchain>, BuildError> {
    if target == host {
        return Ok(None);
    }
    if target.is_mac() {
        if !host.is_mac() {
            return Err(BuildError::Sdk(format!(
                "a {} build needs Apple's SDK, which is only licensed on a Mac: export it from a Mac",
                target.label()
            )));
        }
        let triple = mac_triple(target);
        return with_target(found, triple, || Toolchain {
            program: cargo(),
            subcommand: vec!["build".into()],
            triple,
            env: Vec::new(),
        });
    }
    let program =
        |name: &str| super::android::find_program(name).unwrap_or_else(|| PathBuf::from(name));
    match target {
        Desktop::WindowsX64 => {
            if found.has("cargo-xwin") && found.has("clang") && found.has("lld-link") {
                let triple = "x86_64-pc-windows-msvc";
                return with_target(found, triple, || Toolchain {
                    program: program("cargo-xwin"),
                    subcommand: vec!["xwin".into(), "build".into()],
                    triple,
                    env: Vec::new(),
                });
            }
            if found.has("x86_64-w64-mingw32-gcc") {
                let triple = "x86_64-pc-windows-gnu";
                return with_target(found, triple, || Toolchain {
                    program: cargo(),
                    subcommand: vec!["build".into()],
                    triple,
                    env: vec![
                        (
                            "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER".into(),
                            "x86_64-w64-mingw32-gcc".into(),
                        ),
                        (
                            "CC_x86_64_pc_windows_gnu".into(),
                            "x86_64-w64-mingw32-gcc".into(),
                        ),
                        (
                            "CXX_x86_64_pc_windows_gnu".into(),
                            "x86_64-w64-mingw32-g++".into(),
                        ),
                    ],
                });
            }
            Err(missing(
                target,
                &[
                    "rustup target add x86_64-pc-windows-msvc",
                    "cargo install cargo-xwin   (fetches Microsoft's CRT and Windows SDK the first time; using it accepts Microsoft's license)",
                    "clang and lld (lld-link), from the system's packages",
                ],
            ))
        }
        Desktop::LinuxArm64 | Desktop::LinuxX64 => {
            let triple = if target == Desktop::LinuxArm64 {
                "aarch64-unknown-linux-gnu"
            } else {
                "x86_64-unknown-linux-gnu"
            };
            if found.has("cargo-zigbuild") && found.has("zig") {
                return with_target(found, triple, || Toolchain {
                    program: program("cargo-zigbuild"),
                    subcommand: vec!["zigbuild".into()],
                    triple,
                    env: Vec::new(),
                });
            }
            let gcc = if target == Desktop::LinuxArm64 {
                "aarch64-linux-gnu-gcc"
            } else {
                "x86_64-linux-gnu-gcc"
            };
            if found.has(gcc) && host.is_linux() {
                let upper = triple.to_uppercase().replace('-', "_");
                let lower = triple.replace('-', "_");
                return with_target(found, triple, || Toolchain {
                    program: cargo(),
                    subcommand: vec!["build".into()],
                    triple,
                    env: vec![
                        (format!("CARGO_TARGET_{upper}_LINKER"), gcc.into()),
                        (format!("CC_{lower}"), gcc.into()),
                    ],
                });
            }
            let rustup = format!("rustup target add {triple}");
            Err(missing(
                target,
                &[
                    rustup.as_str(),
                    "cargo install cargo-zigbuild",
                    "zig, from ziglang.org or the system's packages",
                ],
            ))
        }
        Desktop::MacX64 | Desktop::MacArm64 => unreachable!("handled above"),
    }
}

impl Desktop {
    fn is_linux(self) -> bool {
        matches!(self, Desktop::LinuxX64 | Desktop::LinuxArm64)
    }
}

fn mac_triple(target: Desktop) -> &'static str {
    if target == Desktop::MacArm64 {
        "aarch64-apple-darwin"
    } else {
        "x86_64-apple-darwin"
    }
}

fn cargo() -> PathBuf {
    std::env::var_os("CARGO")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("cargo"))
}

fn with_target(
    found: &Found,
    triple: &str,
    toolchain: impl FnOnce() -> Toolchain,
) -> Result<Option<Toolchain>, BuildError> {
    if !found.has_target(triple) {
        return Err(BuildError::Sdk(format!(
            "Rust cannot build for {triple} yet: `rustup target add {triple}`"
        )));
    }
    Ok(Some(toolchain()))
}

fn missing(target: Desktop, steps: &[&str]) -> BuildError {
    BuildError::Sdk(format!(
        "a {} build from this machine needs:\n{}",
        target.label(),
        steps
            .iter()
            .map(|step| format!("  - {step}"))
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(programs: &[&str], targets: &[&str]) -> Found {
        Found {
            programs: programs.iter().map(|name| (*name).to_owned()).collect(),
            targets: targets.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    #[test]
    fn desktop_build_validates_target_toolchain() {
        let linux = Desktop::LinuxX64;
        assert_eq!(toolchain(linux, linux, &found(&[], &[])).unwrap(), None);
        let Err(BuildError::Sdk(text)) = toolchain(Desktop::WindowsX64, linux, &found(&[], &[]))
        else {
            panic!("Windows needs tools");
        };
        assert!(
            text.contains("cargo install cargo-xwin") && text.contains("rustup target add"),
            "{text}"
        );
        let Err(BuildError::Sdk(text)) = toolchain(Desktop::MacArm64, linux, &found(&[], &[]))
        else {
            panic!("macOS needs a Mac");
        };
        assert!(text.contains("export it from a Mac"), "{text}");

        let xwin = found(
            &["cargo-xwin", "clang", "lld-link"],
            &["x86_64-pc-windows-msvc"],
        );
        let windows = toolchain(Desktop::WindowsX64, linux, &xwin)
            .unwrap()
            .unwrap();
        assert_eq!(windows.triple, "x86_64-pc-windows-msvc");
        assert_eq!(windows.subcommand, ["xwin", "build"]);
        let Err(BuildError::Sdk(text)) = toolchain(
            Desktop::WindowsX64,
            linux,
            &found(&["cargo-xwin", "clang", "lld-link"], &[]),
        ) else {
            panic!("the Rust target too");
        };
        assert!(
            text.contains("rustup target add x86_64-pc-windows-msvc"),
            "{text}"
        );

        let mingw = found(&["x86_64-w64-mingw32-gcc"], &["x86_64-pc-windows-gnu"]);
        let gnu = toolchain(Desktop::WindowsX64, linux, &mingw)
            .unwrap()
            .unwrap();
        assert_eq!(gnu.triple, "x86_64-pc-windows-gnu");
        assert!(
            gnu.env
                .iter()
                .any(|(name, _)| name == "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER")
        );

        let zig = found(&["cargo-zigbuild", "zig"], &["aarch64-unknown-linux-gnu"]);
        let arm = toolchain(Desktop::LinuxArm64, linux, &zig)
            .unwrap()
            .unwrap();
        assert_eq!(
            (arm.triple, arm.subcommand.as_slice()),
            (
                "aarch64-unknown-linux-gnu",
                ["zigbuild".to_owned()].as_slice()
            )
        );

        let mac = Desktop::MacArm64;
        let intel = toolchain(Desktop::MacX64, mac, &found(&[], &["x86_64-apple-darwin"]))
            .unwrap()
            .unwrap();
        assert_eq!(intel.triple, "x86_64-apple-darwin");
    }
}
