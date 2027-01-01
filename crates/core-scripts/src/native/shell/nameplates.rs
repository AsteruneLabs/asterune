use asterune_game_core::astrux::{El, Root, TextXAlignment, UDim2, billboard_gui};
use asterune_game_core::native::{App, CoreScript, ResMut, Result, Role, Stage, WorldEdit};
use asterune_game_core::reflection::Variant;
use asterune_game_core::world_api::{Handle, Object, Vec3, WorldRead};

use super::ui;
use crate::native::game_ui::tokens::{plate as size, text as type_size};
use crate::native::game_ui::{TextY, Weight, line};

pub const NAMEPLATES: CoreScript = CoreScript {
    id: "shell/Nameplates",
    package: Some("@asterune/hud"),
    parent: None,
    roles: &[Role::Client],
    install,
    source: include_str!("nameplates.rs"),
};

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Nameplates {
    root: Root,
}

pub fn plate_shows(distance: f32) -> bool {
    distance <= size::REACH
}

pub fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.ShellNameplates", Nameplates::default());
    app.add_system("core.ShellNameplates", Stage::Render, nameplates)?;
    Ok(())
}

fn head_of(read: &WorldRead, body: Handle<Object>) -> Option<Handle<Object>> {
    read.object(body)
        .ok()
        .and_then(|object| object.find_human_bone("Head".to_owned()).ok().flatten())
        .or_else(|| {
            read.movement(body)
                .ok()
                .and_then(|movement| movement.root())
        })
        .or_else(|| match read.property(body, "Animator.SkeletonRoot") {
            Ok(Variant::Instance(Some(root))) => Some(Handle::new(body.scene(), root)),
            _ => None,
        })
        .or(Some(body))
}

fn nameplates(mut scene: WorldEdit, mut state: ResMut<Nameplates>) -> Result {
    let Some(me) = scene.read().local_player_id() else {
        return Ok(());
    };
    let Some(player_ui) = ui::player_ui(&scene) else {
        return Ok(());
    };
    let allowed = crate::native::hud::enabled(&scene.read(), crate::native::hud::Piece::Nameplates);
    let plates: Vec<El> = {
        let read = scene.read();
        let camera = read.current_camera().and_then(|camera| {
            read.camera(camera)
                .ok()
                .map(|camera| camera.transform().position)
        });
        read.players()
            .into_iter()
            .filter(|player| *player != me)
            .filter_map(|player| {
                let body = read.body(player)?;
                let head = head_of(&read, body)?;
                let target = read.object(head).ok()?.position();
                let camera = camera?;
                let shows = allowed && plate_shows((camera - target).length());
                let name = read
                    .player(player)
                    .ok()
                    .map(|subject| subject.display_name())
                    .filter(|name| !name.is_empty())
                    .or_else(|| read.player_name(player))
                    .unwrap_or_default();
                Some(
                    plate(head, shows, name)
                        .key(format!("{player}-{}", body.id()))
                        .name(format!("Nameplate{player}")),
                )
            })
            .collect()
    };
    state.root.render(
        &mut scene,
        player_ui,
        asterune_game_core::astrux::fragment(plates),
    )
}

fn plate(head: Handle<Object>, shows: bool, name: String) -> El {
    billboard_gui()
        .set("Adornee", Variant::Instance(Some(head.id())))
        .set("AlwaysOnTop", false)
        .set("Enabled", shows)
        .set("Size", UDim2::from_offset(size::WIDTH, size::HEIGHT))
        .set("ViewOffset", Vec3::new(0.0, size::LIFT, 0.0))
        .child(
            line(name, type_size::LABEL, Weight::SemiBold)
                .key("name")
                .name("DisplayName")
                .size(UDim2::new(1.0, 0, 1.0, -4))
                .set("TextStrokeTransparency", 0.4_f32)
                .text_x_alignment(TextXAlignment::Center)
                .text_y_alignment(TextY::Bottom),
        )
}
