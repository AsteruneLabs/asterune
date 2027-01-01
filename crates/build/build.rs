use std::hash::{DefaultHasher, Hasher};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(sdk_archive)");
    println!("cargo:rerun-if-env-changed=ASTERUNE_SDK_ARCHIVE");
    let Some(archive) = std::env::var_os("ASTERUNE_SDK_ARCHIVE").filter(|path| !path.is_empty())
    else {
        return;
    };
    let archive = std::path::PathBuf::from(archive);
    println!("cargo:rerun-if-changed={}", archive.display());
    let bytes = std::fs::read(&archive)
        .unwrap_or_else(|error| panic!("ASTERUNE_SDK_ARCHIVE {}: {error}", archive.display()));
    let mut hasher = DefaultHasher::new();
    hasher.write(&bytes);
    println!("cargo:rustc-cfg=sdk_archive");
    println!("cargo:rustc-env=ASTERUNE_SDK_ID={:016x}", hasher.finish());
}
