use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::gui::resolve_gui_layout;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceOrigin, ScriptComponent};
use asterune_game_core::{ScriptHost, World};
use glam::Vec3;

use crate::app::client_scripts::ensure_core_scripts;
use crate::app::core_ui::CoreUi;
use crate::render;

const BENCH_VIEWPORT: (u32, u32) = (1280, 5500);

const BENCH_SCRIPT: &str = r#"
local CoreScripts = game:GetService("EngineUI"):WaitForChild("CoreScripts")
local Bench = require(CoreScripts:WaitForChild("UIBench"))
Bench.mount(script.Parent)
"#;

#[test]
#[ignore]
fn capture_ui_bench() {
    use crate::render::GuiRenderData;

    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write bench captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);

    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);

    let screen = {
        let mut world = world.borrow_mut();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        let screen = world.instances_mut().allocate(
            ClassId::ScreenGui,
            "BenchGui",
            InstanceComponent::GuiLayer(Default::default()),
        );
        let _ = world.instances_mut().set_parent(screen, Some(engine_ui));
        let script = world.instances_mut().allocate(
            ClassId::Script,
            "BenchScript",
            InstanceComponent::Script(ScriptComponent {
                source: BENCH_SCRIPT.to_owned(),
                disabled: false,
                runs_on: asterune_game_core::side::RUNS_ON_CLIENT,
                ..Default::default()
            }),
        );
        let _ = world.instances_mut().set_parent(script, Some(screen));
        screen
    };

    let host = ScriptHost::new_client(world.clone(), "UI bench").unwrap();
    host.set_gui_viewport(BENCH_VIEWPORT);
    for _ in 0..120 {
        host.step(1.0 / 60.0);
    }
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "the bench script logged: {logs:?}");

    let viewport = BENCH_VIEWPORT;
    let world_ref = world.borrow();
    let layouts = resolve_gui_layout(
        world_ref.instances(),
        screen,
        viewport,
        (0.0, 0.0, 0.0, 0.0),
    );
    let cases: Vec<(String, [f32; 4])> = layouts
        .iter()
        .filter_map(|layout| {
            let node = world_ref.node(layout.instance_id)?;
            let id = node.name.strip_prefix("Case_")?;
            Some((id.to_owned(), [layout.x, layout.y, layout.w, layout.h]))
        })
        .collect();
    assert!(!cases.is_empty(), "the bench mounted no cases");

    let driven: Vec<(u64, bool, i32, i32)> = layouts
        .iter()
        .filter_map(|layout| {
            let node = world_ref.node(layout.instance_id)?;
            let pressed = if node.name.ends_with("__press") {
                true
            } else if node.name.ends_with("__hover") {
                false
            } else {
                return None;
            };
            let x = (layout.x + layout.w / 2.0).round() as i32;
            let y = (layout.y + layout.h / 2.0).round() as i32;
            Some((layout.instance_id, pressed, x, y))
        })
        .collect();
    assert!(
        !driven.is_empty(),
        "the state matrices should name cells to hover and press"
    );
    drop(world_ref);
    for (target, pressed, x, y) in &driven {
        host.fire_gui_pointer_signal(*target, "PointerEntered", *x, *y);
        if *pressed {
            host.fire_gui_pointer_signal(*target, "Pressed", *x, *y);
        }
    }
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "driving the state matrix logged: {logs:?}");

    let world_ref = world.borrow();

    let mut data = GuiRenderData::from_arena_with_interaction_and_caret(
        world_ref.instances(),
        viewport,
        (0.0, 0.0, 0.0, 0.0),
        None,
        None,
        None,
        false,
    );
    let (color, thickness) = world_ref.focus_ring_style();
    let focus_cells: Vec<u64> = layouts
        .iter()
        .filter(|layout| {
            world_ref
                .node(layout.instance_id)
                .is_some_and(|node| node.name.ends_with("__focus"))
        })
        .map(|layout| layout.instance_id)
        .collect();
    assert!(
        !focus_cells.is_empty(),
        "the state matrices should name cells to show focused"
    );
    for target in focus_cells {
        data.push_focus_ring(
            world_ref.instances(),
            viewport,
            (0.0, 0.0, 0.0, 0.0),
            crate::render::GuiFocusRing {
                target,
                color,
                thickness,
            },
        );
    }
    drop(world_ref);

    let Some(pixels) = render::render_gui_to_rgba(
        &data,
        viewport,
        [2.0 / 255.0, 2.0 / 255.0, 7.0 / 255.0, 1.0],
    ) else {
        eprintln!("no GPU adapter; skipping the bench");
        return;
    };
    let sheet = image::RgbaImage::from_raw(viewport.0, viewport.1, pixels).expect("rgba");
    std::fs::create_dir_all(&dir).expect("capture dir");
    for (id, rect) in cases {
        let (x, y) = (
            rect[0].round().max(0.0) as u32,
            rect[1].round().max(0.0) as u32,
        );
        let (w, h) = (
            rect[2].round().max(1.0) as u32,
            rect[3].round().max(1.0) as u32,
        );
        let w = w.min(viewport.0.saturating_sub(x));
        let h = h.min(viewport.1.saturating_sub(y));
        if w == 0 || h == 0 {
            panic!(
                "case {id} fell outside the {}x{} bench sheet (at {x},{y} sized {}x{}); \
                     raise the viewport",
                viewport.0, viewport.1, rect[2], rect[3]
            );
        }
        let crop = image::imageops::crop_imm(&sheet, x, y, w, h).to_image();
        let path = dir.join(format!("{id}.png"));
        crop.save(&path).expect("save case png");
        eprintln!("wrote {} ({w}x{h})", path.display());
    }
    sheet.save(dir.join("_sheet.png")).expect("save sheet");
}
