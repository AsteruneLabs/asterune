use std::path::{Path, PathBuf};

use super::*;

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout")
}

#[test]
fn environment_names_are_unique_and_prefixed() {
    let mut seen = std::collections::BTreeSet::new();
    for var in all() {
        assert!(seen.insert(var.name()), "{} is declared twice", var.name());
        assert!(
            var.name()
                .strip_prefix("ASTERUNE_")
                .is_some_and(|rest| !rest.is_empty()
                    && rest
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')),
            "{} is not ASTERUNE_ in capitals",
            var.name()
        );
        assert!(!var.doc().trim().is_empty(), "{} has no doc", var.name());
    }
}

#[test]
fn values_read_as_documented() {
    const PROBE: Var = Var {
        name: "ASTERUNE_ENV_SELF_TEST",
        doc: "",
    };
    let read = |value: Option<&str>| {
        // SAFETY: each test runs in a process of its own (nextest), and this
        // variable is this test's alone.
        unsafe {
            match value {
                Some(value) => std::env::set_var(PROBE.name(), value),
                None => std::env::remove_var(PROBE.name()),
            }
        }
        (
            PROBE.toggle(),
            PROBE.string(),
            PROBE.parse::<u32>(),
            PROBE.is_set(),
        )
    };
    assert_eq!(read(None), (None, None, None, false));
    assert_eq!(read(Some("")), (Some(false), None, None, true));
    assert_eq!(
        read(Some(" 4 ")),
        (Some(true), Some("4".into()), Some(4), true)
    );
    assert_eq!(
        read(Some("Off")),
        (Some(false), Some("Off".into()), None, true)
    );
    assert_eq!(
        read(Some("simulate")),
        (Some(true), Some("simulate".into()), None, true)
    );
}

#[test]
fn reference_is_current() {
    let path = checkout().join("docs/technical/environment.md");
    let fresh = reference();
    if BLESS.flag() {
        std::fs::write(&path, &fresh).expect("write the reference");
        return;
    }
    let written = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        written == fresh,
        "docs/technical/environment.md is stale: run ASTERUNE_BLESS=1 cargo test -p asterune-env"
    );
}

#[test]
fn every_name_is_declared_here() {
    fn walk(directory: &Path, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(&checkout().join("crates"), &mut files);
    let own = checkout().join("crates/env/src");
    let mut strays = Vec::new();
    for file in files {
        if file.starts_with(&own) || file.ends_with("build.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        for (index, _) in text.match_indices("\"ASTERUNE_") {
            let rest = &text[index + 1..];
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
                .collect();
            let built_in = text[..index].ends_with("env!(");
            if rest[name.len()..].starts_with('"') && !built_in {
                let line = text[..index].lines().count();
                strays.push(format!("{}:{line}: {name}", file.display()));
            }
        }
    }
    assert!(
        strays.is_empty(),
        "read these through asterune_env (declare them there first):\n{}",
        strays.join("\n")
    );
}
