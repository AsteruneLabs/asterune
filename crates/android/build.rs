use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        return;
    }
    let compiler = cc::Build::new().get_compiler();
    let output = Command::new(compiler.path())
        .args(["-rtlib=compiler-rt", "-print-libgcc-file-name"])
        .output()
        .expect("run the NDK clang to find compiler-rt");
    let archive = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    assert!(
        output.status.success() && archive.is_file(),
        "no compiler-rt builtins at {archive:?} (from {:?})",
        compiler.path()
    );
    let name = archive
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.strip_prefix("lib"))
        .expect("compiler-rt archive is lib<name>.a");
    println!(
        "cargo:rustc-link-search=native={}",
        archive.parent().unwrap().display()
    );
    println!("cargo:rustc-link-lib=static={name}");
}
