use asterune_game_core::astrux::{Root, UDim2, Vec2};
use asterune_game_core::native::{App, CoreScript, ResMut, Result, Role, Stage, WorldEdit};
use asterune_game_core::world_api::BuiltInUI;

use super::hides_desktop_hud;
use super::ui;
use crate::native::game_ui::tokens::{hud as size, layer, text as type_size};
use crate::native::game_ui::{Fit, Weight, text};

pub const VERSION_TAG: CoreScript = CoreScript {
    id: "shell/VersionTag",
    package: None,
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("version_tag.rs"),
};

pub fn version_label() -> String {
    format!("Asterune {}", asterune_version::BUILD.label())
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct VersionTag {
    root: Root,
}

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.ShellVersionTag", VersionTag::default());
    app.add_system("core.ShellVersionTag", Stage::Render, version_tag)?;
    Ok(())
}

fn version_tag(mut scene: WorldEdit, mut tag: ResMut<VersionTag>) -> Result {
    let Some(player_ui) = ui::player_ui(&scene) else {
        return Ok(());
    };
    let touch = scene.input().prefers_touch();
    let shown = scene.built_in_enabled(BuiltInUI::VersionTag) && !hides_desktop_hud(scene.vr());
    let tree = ui::layer("ShellVersionTag", layer::VERSION).child(
        text(version_label(), type_size::MICRO, Weight::Medium)
            .key("VersionTag")
            .anchor_point(if touch {
                Vec2::new(0.5, 0.0)
            } else {
                Vec2::new(0.0, 1.0)
            })
            .automatic_size(Fit::X)
            .position(if touch {
                UDim2::new(0.5, 0, 0.0, 12)
            } else {
                UDim2::new(0.0, size::MARGIN, 1.0, -12)
            })
            .size(UDim2::from_offset(0, 16))
            .set("TextStrokeTransparency", 0.75_f32)
            .text_transparency(0.4)
            .visible(shown)
            .z_index(layer::VERSION),
    );
    tag.root.render(&mut scene, player_ui, tree)
}
