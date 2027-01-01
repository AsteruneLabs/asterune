#![cfg(feature = "astra")]

use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::{ScriptHost, World, WorldRef};

#[test]
fn graphics_write_persists_to_settings_store() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    // SAFETY: set before anything in this process reads settings.
    unsafe { std::env::set_var(asterune_env::SETTINGS_PATH.name(), &file) };

    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let host = ScriptHost::new(world.clone(), "Graphics").unwrap();
    host.run(
        r#"
        local Graphics = game:GetService("Graphics")
        Graphics:SetSetting("vsync", false)
        Graphics:SetSetting("renderScale", 75)
        "#,
        "graphics",
    )
    .unwrap();

    let settings =
        asterune_engine::store_requested(&mut world.borrow_mut()).expect("the settings changed");
    assert!(!settings.vsync);
    assert_eq!(settings.render_scale, Some(0.75));

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(saved["vsync"], serde_json::json!(false));
    assert_eq!(saved["renderScale"], serde_json::json!("75"));
    assert!(
        asterune_engine::store_requested(&mut world.borrow_mut()).is_none(),
        "each request is stored once"
    );
}
