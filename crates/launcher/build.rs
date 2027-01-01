fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_icon(&manifest.join("../.."));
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
