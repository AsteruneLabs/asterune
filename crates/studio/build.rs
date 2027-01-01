use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let checkout = manifest.join("../..");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg=/STACK:8388608");
        }
        windows_icon(&checkout);
    }
    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("wasm") {
        println!("cargo:rustc-link-arg-bins=-zstack-size=8388608");
        page_files(&checkout.canonicalize().expect("the checkout"));
    }
    asterune_astra_project::bundled::build_script(
        &checkout,
        "asterune_game_core::bundled",
        &[("engine/assets/studio", "STUDIO")],
        "studio_program.rs",
    );
}

fn page_files(checkout: &std::path::Path) {
    let packages = checkout.join("engine/packages");
    println!("cargo:rerun-if-changed={}", packages.display());
    let mut files = Vec::new();
    list(&packages, &mut files);

    let mut out = String::from("pub static PACKAGES: &[(&str, &[u8])] = &[\n");
    for path in files {
        let within = path.strip_prefix(&packages).expect("listed under it");
        let within = within.to_string_lossy().replace('\\', "/");
        out += &format!("    ({within:?}, include_bytes!({path:?})),\n");
    }
    out += "];\n";
    let to = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets it")).join("page_files.rs");
    std::fs::write(to, out).expect("the page's files are listed");
}

fn list(folder: &std::path::Path, into: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap_or_else(|error| panic!("{}: {error}", folder.display()))
        .map(|entry| entry.expect("a readable folder").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            list(&path, into);
        } else {
            into.push(path.canonicalize().expect("a listed file"));
        }
    }
}

fn windows_icon(checkout: &std::path::Path) {
    println!("cargo:rerun-if-env-changed=ASTERUNE_VERSION");
    let version = std::env::var("ASTERUNE_VERSION")
        .ok()
        .filter(|version| !version.trim().is_empty())
        .unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap_or_default());
    let channel = if version.contains("-beta.") {
        "beta"
    } else if version.contains("-nightly.") {
        "nightly"
    } else {
        "stable"
    };
    let icon = checkout
        .join("engine/platform/icons")
        .join(channel)
        .join("icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    #[cfg(target_os = "windows")]
    {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon(&icon.to_string_lossy());
        if let Err(error) = resource.compile() {
            println!("cargo:warning=winresource failed: {error}");
        }
    }
}
