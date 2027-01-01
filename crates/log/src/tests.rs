use std::time::Duration;

#[test]
fn durations_use_human_readable_units() {
    assert_eq!(
        super::format_duration(Duration::from_millis(6_240)),
        "6.2 s"
    );
    assert_eq!(super::format_duration(Duration::from_secs(245)), "4m 05s");
    assert_eq!(
        super::format_duration(Duration::from_secs(3_723)),
        "1h 02m 03s"
    );
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn resident_memory_follows_touched_pages() {
    const SIZE: usize = 64 << 20;
    let before = super::resident_memory_bytes().expect("resident memory");
    let mut block = vec![0u8; SIZE];
    for page in block.chunks_mut(4096) {
        page[0] = 1;
    }
    let after = super::resident_memory_bytes().expect("resident memory");
    assert!(after >= before + SIZE as u64 / 2, "{before} -> {after}");
    let peak = super::peak_memory_bytes().expect("peak memory");
    assert!(peak >= after, "peak {peak} < resident {after}");
    std::hint::black_box(&block);
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[test]
fn cpu_has_name() {
    let name = super::cpu_name().expect("a CPU name");
    assert!(!name.trim().is_empty() && !name.contains('\0'), "{name:?}");
}

#[test]
fn home_is_written_as_tilde() {
    let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) else {
        return;
    };
    let home = home.to_string_lossy().into_owned();
    if home.len() <= 1 {
        return;
    }
    let text = format!("Cannot open {home}/Documents/game.astx: denied");
    assert_eq!(
        super::redact(&text),
        "Cannot open ~/Documents/game.astx: denied"
    );
    assert_eq!(super::redact("/opt/game"), "/opt/game");
}

#[test]
fn first_for_is_once_per_key() {
    let mut seen = Vec::new();
    for key in ["a", "b", "a", "c", "b"] {
        seen.push(crate::first_for!(key));
    }
    assert_eq!(seen, [true, true, false, true, false]);
}

#[test]
fn log_once_deduplicates_by_call_site() {
    for attempt in 0..3 {
        crate::once!(warn, "MSAA {attempt}x unsupported");
    }
}

#[test]
fn every_workspace_crate_is_area() {
    let crates = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap() {
        let Ok(manifest) = std::fs::read_to_string(entry.unwrap().path().join("Cargo.toml")) else {
            continue;
        };
        let name = manifest
            .lines()
            .find_map(|line| line.strip_prefix("name = \"")?.strip_suffix('"'))
            .and_then(|name| name.strip_prefix("asterune-"));
        if let Some(name) = name
            && !crate::filter::CRATES.contains(&name)
        {
            missing.push(name.to_owned());
        }
    }
    assert!(missing.is_empty(), "not in filter::CRATES: {missing:?}");
}
