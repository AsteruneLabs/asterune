fn main() {
    let manifest =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    asterune_astra_project::bundled::build_script(
        &manifest.join("../.."),
        "asterune_game_core::bundled",
        &[
            ("engine/assets/scripts/core", "CORE"),
            ("engine/assets/scripts/game-ui", "GAME_UI"),
            ("engine/assets/scripts/ui", "UI"),
            ("engine/assets/scripts/console", "CONSOLE"),
            ("engine/assets/scripts/devtools", "DEVTOOLS"),
            ("engine/assets/scripts/shell", "SHELL"),
        ],
        "interface_packages.rs",
    );
}
