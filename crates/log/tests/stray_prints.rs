use std::path::{Path, PathBuf};

const ALLOWED: &[(&str, &str)] = &[
    ("crates/studio/src/cli.rs", "command output"),
    ("crates/studio-services/src/cli/", "command output"),
    ("crates/studio-services/src/cli.rs", "command output"),
    ("crates/player/src/lib.rs", "--help and --version"),
    (
        "crates/server/src/lib.rs",
        "--help, --version, --list-profiles, early failures",
    ),
    ("crates/cli/src/", "`asterune` command output"),
    ("crates/release/src/main.rs", "release CI's command output"),
    (
        "crates/launcher/src/main.rs",
        "why Studio could not start, before any log exists",
    ),
    (
        "crates/asterune/src/lib.rs",
        "a headless Rust game's restore report, on the command line",
    ),
    (
        "crates/studio/src/astra_gate.rs",
        "the named modules' Astra problems (ASTERUNE_ASTRA_DEBT_OF)",
    ),
    ("crates/build/src/native.rs", "build-script directives"),
    (
        "crates/build/src/native/sdk_archive.rs",
        "an unpacked SDK that could not be removed, on the command line",
    ),
    (
        "crates/astra-project/src/bundled.rs",
        "build-script directives",
    ),
    (
        "crates/studio/src/test_support.rs",
        "why a test was skipped",
    ),
    (
        "crates/studio-document/src/document/collaborate_tests.rs",
        "a test's report",
    ),
    (
        "crates/studio/src/host/headless_bake.rs",
        "`asterune-studio bake` progress",
    ),
    ("crates/engine/src/prompt.rs", "dialog process"),
    ("crates/engine/src/splash.rs", "dialog process"),
    (
        "crates/engine/src/diagnostics/crash_dialog.rs",
        "dialog process",
    ),
    (
        "crates/engine/src/app/renderer_build.rs",
        "the error `main` ends with",
    ),
    (
        "crates/engine/src/diagnostics/native.rs",
        "native crash handler",
    ),
    (
        "crates/scripting/src/scripting/host/setup.rs",
        "script echo without a log",
    ),
    (
        "crates/scripting/src/scripting/host/runtime/executor.rs",
        "script echo without a log",
    ),
    ("crates/luau-vm/src/", "VM trace dumps"),
    (
        "crates/scripting/src/scripting/api_dump/",
        "API dump report",
    ),
    ("crates/studio/src/host/properties.rs", "test dump helper"),
    ("crates/android/src/stdio.rs", "stdio forwarding"),
    ("crates/android/src/lib.rs", "failure before the log starts"),
    ("crates/log/src/", "the logger"),
];

fn is_pipe_record(call: &str) -> bool {
    call.contains("\"{prefix}")
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the workspace root")
        .to_path_buf()
}

fn rust_files(directory: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" && name != "examples" && name != "benches" {
                rust_files(&path, out);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" {
            out.push(path);
        }
    }
}

fn runtime_part(source: &str) -> &str {
    let mut search = 0;
    while let Some(at) = source[search..].find("#[cfg(test)]") {
        let at = search + at;
        let after = source[at + "#[cfg(test)]".len()..].trim_start();
        if after.starts_with("mod ") {
            return &source[..at];
        }
        search = at + 1;
    }
    source
}

#[test]
fn runtime_code_logs_instead_of_printing() {
    let root = workspace();
    let mut files = Vec::new();
    let Ok(crates) = std::fs::read_dir(root.join("crates")) else {
        panic!("no crates directory under {}", root.display());
    };
    for krate in crates.filter_map(Result::ok) {
        rust_files(&krate.path().join("src"), &mut files);
    }
    assert!(files.len() > 100, "found only {} files", files.len());
    let mut stray = Vec::new();
    for file in files {
        let relative = file
            .strip_prefix(&root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        if ALLOWED
            .iter()
            .any(|(path, _)| relative.ends_with(path) || relative.contains(path))
        {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        let lines: Vec<&str> = runtime_part(&source).lines().collect();
        for (index, line) in lines.iter().enumerate() {
            let code = line.trim_start();
            let call = format!(
                "{code} {}",
                lines.get(index + 1).copied().unwrap_or_default()
            );
            if code.starts_with("//") {
                continue;
            }
            for macro_name in ["eprintln!(", "println!("] {
                if let Some(at) = code.find(macro_name)
                    && (at == 0 || !code.as_bytes()[at - 1].is_ascii_alphanumeric())
                    && !(macro_name == "println!(" && code[..at].ends_with('e'))
                    && !is_pipe_record(&call)
                {
                    stray.push(format!("{relative}:{}: {}", index + 1, code.trim()));
                }
            }
        }
    }
    assert!(
        stray.is_empty(),
        "these print instead of logging (use tracing::info!/warn!/error!, or add the \
         file to ALLOWED with a reason):\n{}",
        stray.join("\n")
    );
}
