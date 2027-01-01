use asterune_game_core::datamodel::{DataModel, RuntimeContext};

use super::*;
use crate::app::core_ui::{CoreUi, CoreUiDebugStats, SessionStatus};
use crate::render;
use crate::render::GpuPassTimings;
use crate::render::schedule::Pass;

#[test]
fn unchanged_status_not_republished() {
    let mut model = DataModel::new(RuntimeContext::Client);
    let ui = CoreUi::install(&mut model, false).unwrap();
    ui.sync(&mut model.instances, &SessionStatus::Playing);
    let revision = model.instances.mutation_revision(ui.engine_ui);
    for _ in 0..8 {
        ui.sync(&mut model.instances, &SessionStatus::Playing);
    }
    assert_eq!(model.instances.mutation_revision(ui.engine_ui), revision);
}

#[test]
#[ignore]
fn capture_core_ui_png() {
    use crate::render::GuiRenderData;

    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write UI captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let viewport = (1280u32, 720u32);
    let backdrop = [0.16, 0.20, 0.28, 1.0];

    let write = |name: &str, model: &DataModel, _ui: &CoreUi, hovered: Option<u64>| {
        let data = GuiRenderData::from_arena_with_interaction_and_caret(
            &model.instances,
            viewport,
            (0.0, 0.0, 0.0, 0.0),
            hovered,
            None,
            None,
            true,
        );
        let Some(pixels) = render::render_gui_to_rgba(&data, viewport, backdrop) else {
            eprintln!("no GPU adapter; skipping {name}");
            return;
        };
        let image =
            image::RgbaImage::from_raw(viewport.0, viewport.1, pixels).expect("rgba buffer");
        let path = dir.join(name);
        image.save(&path).expect("save png");
        eprintln!("wrote {}", path.display());
    };

    let mut model = DataModel::new(RuntimeContext::Client);
    let ui = CoreUi::install(&mut model, false).unwrap();
    ui.sync(&mut model.instances, &SessionStatus::Playing);
    for _ in 0..8 {
        ui.sync_debug(
            &mut model.instances,
            CoreUiDebugStats {
                frame_ms: 1000.0 / 221.0,
                ..Default::default()
            },
        );
    }
    write("core-ui-hud.png", &model, &ui, None);

    ui.toggle_debug(&mut model.instances);
    let mut gpu = GpuPassTimings::default();
    for (pass, ms) in [
        (Pass::Opaque, 2.1),
        (Pass::Glow, 1.2),
        (Pass::TemporalResolve, 0.31),
        (Pass::Tonemap, 0.12),
        (Pass::Translucent, 3.1),
    ] {
        gpu.pass_ms[pass.index()] = ms;
    }
    let stats = CoreUiDebugStats {
        frame_ms: 14.2,
        gpu: Some(gpu),
        gpu_errors: 0,
        render_scale: 0.67,
        physics_ms: 1.1,
        systems: Default::default(),
        render_ms: 3.4,
        part_count: 312,
        batch_count: 18,
        draw_count: 41,
    };
    for _ in 0..48 {
        ui.sync_debug(&mut model.instances, stats);
    }
    let budget = get_text(&model.instances, ui.debug_budgets[0]);
    assert!(
        budget.starts_with("Transparency and water 3.1 ms at ") && budget.ends_with("(budget 1.9)"),
        "{budget}"
    );
    write("core-ui-perf.png", &model, &ui, None);
}

#[test]
fn stats_panel_reports_frame() {
    let mut model = DataModel::new(RuntimeContext::Client);
    let ui = CoreUi::install(&mut model, false).unwrap();
    ui.toggle_debug(&mut model.instances);
    ui.sync_debug(
        &mut model.instances,
        CoreUiDebugStats {
            frame_ms: 16.0,
            gpu: None,
            render_scale: 1.0,
            ..Default::default()
        },
    );
    assert!(get_text(&model.instances, ui.debug_fps).contains("62.5"));
    assert!(get_text(&model.instances, ui.debug_gpu).contains("not reported"));
}

#[test]
fn engine_and_game_notices_share_log() {
    use asterune_game_core::world::World;
    use asterune_game_core::world_api::{Notice, WorldEdit, WorldRead};
    let mut world = World::new_with_context(RuntimeContext::Client);
    let ui = CoreUi::install(&mut world.data_model, false).unwrap();
    ui.notify(
        &mut world,
        "avatar",
        "warning",
        "Your hat couldn't be loaded.",
    );
    WorldEdit::new(&mut world).notify(Notice {
        category: "game".into(),
        severity: "success".into(),
        title: Some("Round over".into()),
        message: "Blue wins".into(),
        duration: None,
    });
    ui.sync_notices(&mut world);
    let (seen, _) = WorldRead::new(&world).notices_since(0);
    let messages: Vec<&str> = seen.iter().map(|notice| notice.message.as_str()).collect();
    assert_eq!(messages, ["Your hat couldn't be loaded.", "Blue wins"]);
    let notices = |world: &asterune_game_core::World| -> String {
        match world
            .instances()
            .attribute(ui.engine_ui, crate::app::core_ui::NOTICES_ATTRIBUTE)
        {
            Some(asterune_game_core::reflection::Variant::String(value)) => value.clone(),
            other => panic!("EngineNotices is a string attribute, not {other:?}"),
        }
    };
    let value = notices(&world);
    let records: Vec<serde_json::Value> = serde_json::from_str(&value).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["id"], 1);
    assert_eq!(records[1]["id"], 2);
    assert_eq!(records[1]["title"], "Round over");
    ui.sync_notices(&mut world);
    let again: Vec<serde_json::Value> = serde_json::from_str(&notices(&world)).unwrap();
    assert_eq!(again.len(), 2, "each notice once");
}
