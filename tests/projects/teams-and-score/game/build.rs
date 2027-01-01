fn main() {
    println!("cargo::rustc-check-cfg=cfg(asterune_role, values(\"client\", \"server\", \"offline\"))");
    println!("cargo::rustc-check-cfg=cfg(asterune_client)");
    println!("cargo::rustc-check-cfg=cfg(asterune_server)");
    let roles: Vec<&str> = ["client", "server", "offline"]
        .into_iter()
        .filter(|role| std::env::var_os(format!("CARGO_FEATURE_{}", role.to_uppercase())).is_some())
        .collect();
    let role = match roles.as_slice() {
        [role] => *role,
        [] => "offline",
        many => panic!(
            "a build plays one role, and this one has {many:?}: add --no-default-features to pick client or server (asterune build picks one)"
        ),
    };
    println!("cargo::rustc-cfg=asterune_role=\"{role}\"");
    if role != "server" {
        println!("cargo::rustc-cfg=asterune_client");
    }
    if role != "client" {
        println!("cargo::rustc-cfg=asterune_server");
    }
}
