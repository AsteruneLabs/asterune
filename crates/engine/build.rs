fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(openxr)");
    println!("cargo::rustc-check-cfg=cfg(desktop)");
    let target = |key: &str, value: &str| std::env::var(key).is_ok_and(|found| found == value);
    if target("CARGO_CFG_TARGET_OS", "android") || target("CARGO_CFG_TARGET_FAMILY", "wasm") {
        return;
    }
    println!("cargo::rustc-cfg=desktop");
    if std::env::var_os("CARGO_FEATURE_XR").is_some() {
        println!("cargo::rustc-cfg=openxr");
    }
}
