fn main() {
    let manifest =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    asterune_astra_project::bundled::build_script(
        &manifest.join("../.."),
        "crate::bundled",
        &[
            ("engine/assets/scripts/runtime", "RUNTIME"),
            ("engine/assets/scripts/astrux", "ASTRUX"),
            ("engine/assets/scripts/hooks", "HOOKS"),
        ],
        "asterune_packages.rs",
    );
}
