fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg=/STACK:8388608");
    }
    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("wasm") {
        println!("cargo:rustc-link-arg-bins=-zstack-size=8388608");
    }
    #[cfg(target_os = "windows")]
    {
        let icon_path = "../../engine/assets/branding/asterune.ico";
        println!("cargo:rerun-if-changed={icon_path}");
        let mut res = winresource::WindowsResource::new();
        res.set_icon(icon_path);
        if let Err(err) = res.compile() {
            println!("cargo:warning=winresource compile failed: {err}");
        }
    }
}
