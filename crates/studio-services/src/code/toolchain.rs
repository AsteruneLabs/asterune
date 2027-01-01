use std::path::PathBuf;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Toolchain {
    pub cargo: Option<String>,
    pub rustup: bool,
    pub analyzer: Option<PathBuf>,
}

fn first_line(command: &mut Command) -> Option<String> {
    let output = asterune_spawn::output(command.stdin(Stdio::null())).ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .map(str::to_owned)
}

pub fn cargo() -> PathBuf {
    if let Some(cargo) = std::env::var_os("CARGO") {
        return cargo.into();
    }
    if which("cargo").is_some() {
        return "cargo".into();
    }
    cargo_home()
        .map(|home| home.join("bin").join(exe("cargo")))
        .filter(|cargo| asterune_platform::fs::is_file(cargo))
        .unwrap_or_else(|| "cargo".into())
}

pub fn rustfmt() -> Option<PathBuf> {
    if which("rustfmt").is_some() {
        return Some("rustfmt".into());
    }
    cargo_home()
        .map(|home| home.join("bin").join(exe("rustfmt")))
        .filter(|path| asterune_platform::fs::is_file(path))
}

pub fn format_rust(path: &std::path::Path, text: &str) -> Result<String, String> {
    let binary = rustfmt().ok_or("rustfmt is not installed (rustup component add rustfmt)")?;
    let output = asterune_spawn::output_with_input(
        Command::new(binary)
            .args(["--edition", "2024", "--emit", "stdout", "--quiet"])
            .current_dir(path.parent().unwrap_or(std::path::Path::new("."))),
        text.as_bytes(),
    )
    .map_err(|error| format!("rustfmt did not run: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let said = String::from_utf8_lossy(&output.stderr);
        Err(said
            .lines()
            .find(|line| line.starts_with("error"))
            .unwrap_or("rustfmt could not format the source")
            .trim_start_matches("error: ")
            .to_owned())
    }
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn cargo_home() -> Option<PathBuf> {
    std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".cargo")))
}

fn which(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(exe(name)))
        .find(|candidate| asterune_platform::fs::is_file(candidate))
}

fn rustup() -> Option<PathBuf> {
    which("rustup").or_else(|| {
        cargo_home()
            .map(|home| home.join("bin").join(exe("rustup")))
            .filter(|rustup| asterune_platform::fs::is_file(rustup))
    })
}

pub fn analyzer() -> Option<PathBuf> {
    let candidates = asterune_env::RUST_ANALYZER
        .path()
        .into_iter()
        .chain(rustup().and_then(|rustup| {
            first_line(Command::new(rustup).args(["which", "rust-analyzer"])).map(PathBuf::from)
        }))
        .chain(which("rust-analyzer"));
    candidates
        .into_iter()
        .find(|candidate| first_line(Command::new(candidate).arg("--version")).is_some())
}

pub fn probe() -> Toolchain {
    Toolchain {
        cargo: first_line(Command::new(cargo()).arg("--version")),
        rustup: rustup().is_some(),
        analyzer: analyzer(),
    }
}

pub fn install_command(toolchain: &Toolchain) -> Option<Command> {
    if toolchain.cargo.is_none() {
        return Some(rustup_installer());
    }
    if toolchain.analyzer.is_none() {
        let rustup = rustup()?;
        let mut command = Command::new(rustup);
        command.args(["component", "add", "rust-analyzer"]);
        return Some(command);
    }
    None
}

fn rustup_installer() -> Command {
    if cfg!(windows) {
        let mut command = Command::new("powershell");
        command.args([
            "-NoProfile",
            "-Command",
            "$f = Join-Path $env:TEMP 'rustup-init.exe'; \
             Invoke-WebRequest -UseBasicParsing https://win.rustup.rs/x86_64 -OutFile $f; \
             & $f -y --default-toolchain stable --component rust-analyzer",
        ]);
        command
    } else {
        let mut command = Command::new("sh");
        command.args([
            "-c",
            "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | \
             sh -s -- -y --default-toolchain stable --component rust-analyzer",
        ]);
        command
    }
}
