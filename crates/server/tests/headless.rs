use std::collections::BTreeSet;
use std::process::Command;

const FORBIDDEN: &[(&str, &str)] = &[
    ("wgpu", "a GPU renderer"),
    ("wgpu-core", "a GPU renderer"),
    ("wgpu-hal", "a GPU renderer"),
    ("winit", "a desktop window"),
    ("sctk-adwaita", "a desktop window's title bar"),
    ("arboard", "the desktop clipboard"),
    ("cpal", "an audio output device"),
    ("rodio", "an audio output device"),
    ("asterune-audio", "the engine's audio stack"),
    (
        "asterune-engine",
        "the client engine: renderer, window, input and all",
    ),
    ("gltf", "the authoring-time model importer"),
    ("resvg", "an SVG rasterizer, which is an interface concern"),
    ("swash", "a text shaper, which is an interface concern"),
];

fn linked_crates(package: &str) -> BTreeSet<String> {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml");
    let output = Command::new(env!("CARGO"))
        .args([
            "tree",
            "--manifest-path",
            manifest,
            "--package",
            package,
            "--edges",
            "normal",
            "--prefix",
            "none",
        ])
        .output()
        .expect("cargo tree runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| !name.is_empty() && *name != "(*)")
        .map(str::to_owned)
        .collect()
}

#[test]
fn server_links_no_client_crates() {
    let linked = linked_crates("asterune-server");
    assert!(
        linked.contains("asterune-server-core"),
        "the dependency walk found nothing; it is the test that is broken, not the server"
    );
    assert!(
        linked.contains("asterune-game-core"),
        "a server without the world is not a server"
    );
    assert!(linked.contains("asterune-net-udp"));
    assert!(
        linked.contains("rapier3d"),
        "a server that could not simulate could not be authoritative"
    );

    refuse(&linked, "asterune-server");
}

fn refuse(linked: &BTreeSet<String>, what: &str) {
    let found: Vec<String> = FORBIDDEN
        .iter()
        .filter(|(crate_name, _)| linked.contains(*crate_name))
        .map(|(crate_name, what)| format!("{crate_name} ({what})"))
        .collect();
    assert!(
        found.is_empty(),
        "{what} links {}. A server runs on a machine with no GPU, no sound card and no display; \
         see this file's header.",
        found.join(", ")
    );
}
