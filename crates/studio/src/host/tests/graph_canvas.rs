use std::rc::Rc;

use asterune_engine::shell::{self, ShellProbe};
use serde_json::json;

use super::*;

const W: u32 = 1800;
const H: u32 = 1200;

fn shoot(probe: &mut ShellProbe, dir: &std::path::Path, panel: &str, name: &str) {
    for _ in 0..4 {
        probe.step(2);
        probe.capture();
    }
    probe.capture();
    let Some(rgba) = probe.rgba.take() else {
        return;
    };
    let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
    let picture = match probe.rect(panel) {
        Some(rect) => {
            let [x, y, w, h] = rect.map(|value| value.max(0.0) as u32);
            image::imageops::crop_imm(&sheet, x, y, w.min(W - x), h.min(H - y)).to_image()
        }
        None => sheet,
    };
    picture.save(dir.join(name)).expect("save the capture");
    assert!(probe.logs.is_empty(), "{name} logged: {:?}", probe.logs);
}

fn pull(probe: &mut ShellProbe, prefix: &str, by: (f32, f32)) {
    let Some(grip) = probe
        .elements
        .iter()
        .find(|(name, _)| name.starts_with(prefix))
        .map(|(_, rect)| *rect)
    else {
        return;
    };
    let at = (grip[0] + grip[2] * 0.5, grip[1] + grip[3] * 0.5);
    probe.mouse_down(at, 2);
    probe.mouse_move((at.0 + by.0 * 0.3, at.1 + by.1 * 0.3), 2);
    probe.mouse_move((at.0 + by.0, at.1 + by.1), 4);
    probe.mouse_up(6);
}

fn enlarge(probe: &mut ShellProbe) {
    let window = |probe: &ShellProbe| {
        probe
            .elements
            .iter()
            .find(|(name, _)| name.starts_with("FloatingDock_"))
            .map(|(_, rect)| *rect)
            .expect("the floating window")
    };
    let [left, top, right, bottom] = [100.0, 90.0, 1600.0, 1040.0];
    let at = window(probe);
    pull(probe, "FloatResize_top_", (0.0, top - at[1]));
    let at = window(probe);
    pull(
        probe,
        "FloatResize_bottom_",
        (0.0, bottom - (at[1] + at[3])),
    );
    let at = window(probe);
    pull(probe, "FloatResize_left_", (left - at[0], 0.0));
    let at = window(probe);
    pull(probe, "FloatResize_right_", (right - (at[0] + at[2]), 0.0));
}

fn command(host: &StudioHost, probe: &mut ShellProbe, id: &str, target: serde_json::Value) {
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": id, "target": target }),
    )
    .unwrap_or_else(|error| panic!("{id}: {error:?}"));
    probe.step(10);
}

fn centre(rect: [f32; 4]) -> (f32, f32) {
    (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5)
}

#[test]
#[ignore = "pictures for a person to look at"]
fn graph_canvas_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _process = asterune_engine::GpuLease::acquire();

    let (host, _rig) = super::animgraph::with_rig("graph-canvas-capture");
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (W, H), 120, true).expect("mount Studio");
    probe.step(10);

    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "texgraph.new", "target": "Material" }),
    )
    .expect("a new texture graph");
    probe.step(10);
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "layout.floatPanel", "target": "TextureGraph" }),
    )
    .expect("move the panel");
    probe.step(10);
    enlarge(&mut probe);
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "texgraph.frame" }),
    )
    .expect("frame");
    probe.step(40);
    let panel = "TextureGraphPanel";
    shoot(&mut probe, &dir, panel, "tex-01-rest.png");
    if let Some(card) = probe.rect("Node_1") {
        let zoom = card[2] / 168.0;
        let grip = (card[0] + card[2] * 0.5, card[1] + 8.0);
        probe.mouse_down(grip, 2);
        probe.mouse_up(8);
        probe.mouse_move((grip.0, grip.1 - 60.0), 4);
        shoot(&mut probe, &dir, panel, "tex-02-selected.png");
        let out = (card[0] + card[2], card[1] + 47.0 * zoom);
        probe.mouse_move(out, 6);
        shoot(&mut probe, &dir, panel, "tex-03-hover-port.png");
        probe.mouse_down(out, 2);
        probe.mouse_move((out.0 + 40.0, out.1 + 30.0), 2);
        probe.mouse_move((out.0 + 120.0, out.1 + 90.0), 6);
        shoot(&mut probe, &dir, panel, "tex-04-wiring.png");
        if let Some(target) = probe.rect("Node_3") {
            probe.mouse_move((target[0] + 10.0, target[1] + 50.0 * zoom), 6);
            shoot(&mut probe, &dir, panel, "tex-05-wiring-snap.png");
        }
        probe.key("Escape", false, false, 4);
        probe.mouse_up(6);
        if let Some(output) = probe.rect("Node_3") {
            let wire = (output[0] - 50.0 * zoom, output[1] + 47.0 * zoom);
            probe.mouse_move(wire, 6);
            shoot(&mut probe, &dir, panel, "tex-05b-hover-wire.png");
        }
    }
    if let Some(canvas) = probe.rect("NodeCanvas") {
        let at = centre(canvas);
        probe.scroll_at(at, 3.0, 4);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            sheet.save(dir.join("tex-06a-mid-zoom.png")).expect("save");
        }
        probe.step(20);
        shoot(&mut probe, &dir, panel, "tex-06-zoomed.png");
        probe.scroll_at(at, -6.0, 20);
        shoot(&mut probe, &dir, panel, "tex-07-far.png");
    }

    command(
        &host,
        &mut probe,
        "layout.closePanel",
        json!("TextureGraph"),
    );
    show_panel(&host, &mut probe, "Animation");
    probe.press("Tab_Animation", 20);
    probe.press("AnimationView_graph", 20);
    probe.press("GraphNew_locomotion", 30);
    command(&host, &mut probe, "layout.floatPanel", json!("Animation"));
    enlarge(&mut probe);
    command(&host, &mut probe, "animgraph.frame", json!(null));
    probe.step(40);
    let panel = "GraphCanvas";
    shoot(&mut probe, &dir, panel, "anim-01-rest.png");
    if let Some(card) = probe.rect("GraphState_Move") {
        probe.mouse_down(centre(card), 2);
        probe.mouse_up(8);
        shoot(&mut probe, &dir, panel, "anim-02-selected.png");
        let port = (card[0] + card[2], card[1] + card[3] * 0.5);
        probe.mouse_move(centre(card), 4);
        probe.mouse_move(port, 6);
        shoot(&mut probe, &dir, panel, "anim-03-hover-port.png");
        probe.mouse_down(port, 2);
        probe.mouse_move((port.0 + 140.0, port.1 + 100.0), 6);
        shoot(&mut probe, &dir, panel, "anim-04-wiring.png");
        probe.key("Escape", false, false, 4);
        probe.mouse_up(6);
    }
    probe.press("GraphPreview", 30);
    host.invoke(
        "animgraph.preview",
        &json!({ "action": "set", "name": "Speed", "value": 6.0 }),
    )
    .ok();
    probe.step(40);
    shoot(&mut probe, &dir, panel, "anim-05-preview.png");
    if let Some(canvas) = probe.rect(panel) {
        let at = (canvas[0] + canvas[2] * 0.5, canvas[1] + canvas[3] * 0.5);
        probe.scroll_at(at, 3.0, 4);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            sheet.save(dir.join("anim-06-mid-zoom.png")).expect("save");
        }
        probe.step(40);
        shoot(&mut probe, &dir, panel, "anim-07-zoomed.png");
    }
}

fn graph_view(host: &StudioHost) -> serde_json::Value {
    host.invoke("texgraph.view", &json!({})).expect("view")
}

fn feed(host: &StudioHost, id: u64, input: &str) -> Option<u64> {
    graph_view(host)["nodes"]
        .as_array()?
        .iter()
        .find(|node| node["id"] == id)?["inputs"][input]
        .as_u64()
}

fn add_node(host: &StudioHost, kind: &str, at: [f32; 2]) -> u64 {
    let answer = host
        .invoke(
            "texgraph.edit",
            &json!({ "label": "Add", "edits": [{ "op": "add", "kind": kind, "at": at }] }),
        )
        .expect("add");
    answer["made"][0].as_u64().expect("a new node")
}

fn output_named(host: &StudioHost, name: &str) -> u64 {
    graph_view(host)["nodes"]
        .as_array()
        .and_then(|nodes| nodes.iter().find(|node| node["output"] == name))
        .and_then(|node| node["id"].as_u64())
        .unwrap_or_else(|| panic!("an output named {name}"))
}

#[test]
fn texture_graph_canvas_wires_backward_splices_and_cancels() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, _rig) = super::animgraph::with_rig("graph-canvas-gestures");
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (W, H), 12, false).expect("mount Studio");
    probe.step(10);
    command(&host, &mut probe, "texgraph.new", json!("Material"));
    let blend = add_node(&host, "Blend", [-480.0, 400.0]);
    let levels = add_node(&host, "Levels", [-200.0, 620.0]);
    command(
        &host,
        &mut probe,
        "layout.floatPanel",
        json!("TextureGraph"),
    );
    enlarge(&mut probe);
    command(&host, &mut probe, "texgraph.frame", json!(null));
    probe.step(60);
    let rect = |probe: &ShellProbe, id: u64| probe.rect(&format!("Node_{id}")).expect("a card");
    let noise = rect(&probe, 1);
    let zoom = noise[2] / 168.0;
    let row = |card: [f32; 4], index: f32| card[1] + (47.0 + 22.0 * index) * zoom;
    let noise_out = (noise[0] + noise[2], row(noise, 0.0));

    let card = rect(&probe, blend);
    probe.mouse_down((card[0], row(card, 0.0)), 2);
    probe.mouse_move((card[0] - 30.0, row(card, 0.0) - 40.0), 2);
    probe.mouse_move((noise_out.0 + 8.0, noise_out.1 + 10.0), 4);
    probe.mouse_up(6);
    assert_eq!(
        feed(&host, blend, "background"),
        Some(1),
        "wired backward to the Noise"
    );

    probe.mouse_down(noise_out, 2);
    probe.mouse_move((noise_out.0 + 40.0, noise_out.1 + 30.0), 2);
    let card = rect(&probe, blend);
    probe.mouse_move((card[0], row(card, 1.0)), 4);
    probe.key("Escape", false, false, 2);
    probe.mouse_up(6);
    assert_eq!(
        feed(&host, blend, "foreground"),
        None,
        "Escape took the wire back"
    );

    let ramp = rect(&probe, 2);
    let base = output_named(&host, "BaseColor");
    let target = rect(&probe, base);
    let wire = ((ramp[0] + ramp[2] + target[0]) / 2.0, row(ramp, 0.0));
    let card = rect(&probe, levels);
    let grip = (card[0] + card[2] * 0.5, card[1] + card[3] * 0.5);
    let drop = wire;
    probe.mouse_down(grip, 2);
    probe.mouse_move(((grip.0 + drop.0) / 2.0, (grip.1 + drop.1) / 2.0), 2);
    probe.mouse_move(drop, 6);
    probe.mouse_up(8);
    assert_eq!(
        feed(&host, levels, "input"),
        Some(2),
        "the Ramp feeds the Levels"
    );
    assert_eq!(
        feed(&host, base, "input"),
        Some(levels),
        "the Levels feeds BaseColor"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn free_ground(probe: &ShellProbe, rect: [f32; 4]) -> (f32, f32) {
    let cards: Vec<[f32; 4]> = probe
        .elements
        .iter()
        .filter(|(name, _)| {
            name.starts_with("Node_")
                || name.starts_with("GraphState_")
                || name.starts_with("GraphPill")
        })
        .map(|(_, rect)| *rect)
        .collect();
    let near = |x: f32, y: f32, c: &[f32; 4]| {
        x >= c[0] - 30.0 && x <= c[0] + c[2] + 30.0 && y >= c[1] - 30.0 && y <= c[1] + c[3] + 30.0
    };
    for gy in (60..rect[3] as i32 - 140).step_by(20) {
        for gx in (60..rect[2] as i32 - 140).step_by(20) {
            let (x, y) = (rect[0] + gx as f32, rect[1] + gy as f32);
            if !cards.iter().any(|card| near(x, y, card)) {
                return (x, y);
            }
        }
    }
    panic!("no free ground in {rect:?}")
}

fn pan(probe: &mut ShellProbe, from: (f32, f32), by: (f32, f32)) {
    probe.mouse_down(from, 2);
    probe.mouse_move((from.0 + by.0 * 0.5, from.1 + by.1 * 0.5), 2);
    probe.mouse_move((from.0 + by.0, from.1 + by.1), 4);
    probe.mouse_up(4);
}

fn moved_by(before: [f32; 4], after: [f32; 4]) -> (f32, f32) {
    (after[0] - before[0], after[1] - before[1])
}

#[test]
fn texture_graph_pan_preserves_active_connection() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, _rig) = super::animgraph::with_rig("graph-canvas-pan");
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (W, H), 12, false).expect("mount Studio");
    probe.step(10);
    command(&host, &mut probe, "texgraph.new", json!("Material"));
    let levels = add_node(&host, "Levels", [-200.0, 620.0]);
    command(
        &host,
        &mut probe,
        "layout.floatPanel",
        json!("TextureGraph"),
    );
    enlarge(&mut probe);
    command(&host, &mut probe, "texgraph.frame", json!(null));
    probe.step(60);
    let redraws = probe.counter("Redraw_shell");
    probe.step(30);
    assert_eq!(
        probe.counter("Redraw_shell"),
        redraws,
        "idle, the shell stays drawn"
    );

    let rect = |probe: &ShellProbe, id: u64| probe.rect(&format!("Node_{id}")).expect("a card");
    let before = rect(&probe, 1);
    let ground = free_ground(&probe, probe.rect("NodeCanvas").expect("the canvas"));
    pan(&mut probe, ground, (73.0, 41.0));
    let noise = rect(&probe, 1);
    assert_eq!(
        moved_by(before, noise),
        (73.0, 41.0),
        "the cards follow the pointer exactly"
    );
    assert_eq!(
        probe.counter("Redraw_shell"),
        redraws,
        "a pan redraws only the canvas"
    );

    let zoom = noise[2] / 168.0;
    let row = |card: [f32; 4]| card[1] + 47.0 * zoom;
    let target = rect(&probe, levels);
    probe.mouse_down((noise[0] + noise[2], row(noise)), 2);
    probe.mouse_move((noise[0] + noise[2] + 30.0, row(noise) + 20.0), 2);
    probe.mouse_move((target[0], row(target)), 4);
    probe.mouse_up(6);
    assert_eq!(feed(&host, levels, "input"), Some(1), "wired after the pan");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn scaled_about(card: [f32; 4], at: (f32, f32), ratio: f32) -> [f32; 4] {
    [
        at.0 + (card[0] - at.0) * ratio,
        at.1 + (card[1] - at.1) * ratio,
        card[2] * ratio,
        card[3] * ratio,
    ]
}

fn assert_near(actual: [f32; 4], expected: [f32; 4], what: &str) {
    for (a, e) in actual.iter().zip(expected) {
        assert!(
            (a - e).abs() <= 1.5,
            "{what}: {actual:?}, expected {expected:?}"
        );
    }
}

#[test]
fn texture_graph_zoom_preserves_pointer_anchor_and_connection() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, _rig) = super::animgraph::with_rig("graph-canvas-zoom");
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (W, H), 12, false).expect("mount Studio");
    probe.step(10);
    command(&host, &mut probe, "texgraph.new", json!("Material"));
    let levels = add_node(&host, "Levels", [-200.0, 620.0]);
    command(
        &host,
        &mut probe,
        "layout.floatPanel",
        json!("TextureGraph"),
    );
    enlarge(&mut probe);
    command(&host, &mut probe, "texgraph.frame", json!(null));
    probe.step(60);
    let redraws = probe.counter("Redraw_shell");
    let rect = |probe: &ShellProbe, id: u64| probe.rect(&format!("Node_{id}")).expect("a card");
    let before = rect(&probe, 1);
    let spread = |probe: &ShellProbe| rect(probe, levels)[1] - rect(probe, 1)[1];
    let apart = spread(&probe);
    let at = free_ground(&probe, probe.rect("NodeCanvas").expect("the canvas"));

    probe.scroll_at(at, 3.0, 3);
    let mid = rect(&probe, 1);
    let ratio = spread(&probe) / apart;
    assert!(ratio > 1.05, "the wheel zooms in: {ratio}");
    assert_near(mid, scaled_about(before, at, ratio), "mid-zoom");
    probe.step(60);
    let settled = rect(&probe, 1);
    let eased = spread(&probe) / apart;
    assert!(eased > ratio, "the zoom eases on: {eased}");
    assert_near(settled, scaled_about(before, at, eased), "settled");
    assert_eq!(
        probe.counter("Redraw_shell"),
        redraws,
        "a zoom redraws only the canvas"
    );

    let zoom = settled[2] / 168.0;
    let row = |card: [f32; 4]| card[1] + 47.0 * zoom;
    let target = rect(&probe, levels);
    probe.mouse_down((settled[0] + settled[2], row(settled)), 2);
    probe.mouse_move((settled[0] + settled[2] + 30.0, row(settled) + 20.0), 2);
    probe.mouse_move((target[0], row(target)), 4);
    probe.mouse_up(6);
    assert_eq!(
        feed(&host, levels, "input"),
        Some(1),
        "wired after the zoom"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn animation_graph_pan_preserves_active_drag() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, _rig) = super::animgraph::with_rig("graph-canvas-anim-pan");
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (W, H), 12, false).expect("mount Studio");
    probe.step(10);
    show_panel(&host, &mut probe, "Animation");
    probe.press("Tab_Animation", 20);
    probe.press("AnimationView_graph", 20);
    probe.press("GraphNew_locomotion", 30);
    command(&host, &mut probe, "layout.floatPanel", json!("Animation"));
    enlarge(&mut probe);
    command(&host, &mut probe, "animgraph.frame", json!(null));
    probe.step(60);
    let redraws = probe.counter("Redraw_shell");
    let before = probe.rect("GraphState_Move").expect("the Move state");
    let ground = free_ground(&probe, probe.rect("GraphCanvas").expect("the canvas"));
    pan(&mut probe, ground, (-61.0, 37.0));
    let card = probe.rect("GraphState_Move").expect("the Move state");
    assert_eq!(
        moved_by(before, card),
        (-61.0, 37.0),
        "the states follow the pointer exactly"
    );
    assert_eq!(
        probe.counter("Redraw_shell"),
        redraws,
        "a pan redraws only the canvas"
    );

    let at = |host: &StudioHost| -> Vec<f64> {
        let graph = host.invoke("animgraph.state", &json!({})).expect("state")["graph"].clone();
        let states = graph["layers"][0]["machine"]["states"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let state = states
            .iter()
            .find(|state| state["name"] == "Move")
            .expect("Move");
        state["at"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect()
    };
    let was = at(&host);
    let grip = centre(card);
    probe.mouse_down(grip, 2);
    probe.mouse_move((grip.0 + 50.0, grip.1), 2);
    probe.mouse_move((grip.0 + 100.0, grip.1), 4);
    probe.mouse_up(8);
    let now = at(&host);
    assert!(
        now[0] > was[0] && now[1] == was[1],
        "dragged right: {was:?} to {now:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore = "benchmark"]
fn graph_canvas_performance() {
    use std::time::Instant;
    let _process = asterune_engine::GpuLease::acquire();
    let (host, _rig) = super::animgraph::with_rig("graph-canvas-performance");
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (W, H), 120, true).expect("mount Studio");
    probe.accumulate();
    probe.step(10);
    let report = |label: &str, step: &mut Vec<f64>, draw: &mut Vec<f64>| {
        for (part, samples) in [("step", step), ("draw", draw)] {
            samples.sort_by(f64::total_cmp);
            eprintln!(
                "{label} {part}: p50 {:.2} ms; p95 {:.2} ms; max {:.2} ms",
                samples[samples.len() / 2],
                samples[samples.len() * 95 / 100],
                samples.last().unwrap()
            );
        }
    };
    let measure = |probe: &mut ShellProbe, label: &str, canvas: &str| {
        let rect = probe.rect(canvas).expect(canvas);
        let start = free_ground(probe, rect);
        let (mut step, mut draw) = (Vec::new(), Vec::new());
        probe.mouse_down(start, 1);
        for frame in 0..180 {
            let t = frame as f32 / 30.0;
            let at = (start.0 + t.sin() * 160.0, start.1 + (t * 0.7).sin() * 90.0);
            let begun = Instant::now();
            probe.mouse_move(at, 1);
            step.push(begun.elapsed().as_secs_f64() * 1000.0);
            let begun = Instant::now();
            probe.submit_frame().unwrap();
            draw.push(begun.elapsed().as_secs_f64() * 1000.0);
        }
        probe.mouse_up(4);
        report(&format!("{label} pan"), &mut step, &mut draw);
        let (mut step, mut draw) = (Vec::new(), Vec::new());
        let centre = centre(rect);
        for frame in 0..120 {
            let begun = Instant::now();
            if frame % 20 == 0 {
                probe.scroll_at(centre, if frame % 40 == 0 { 2.0 } else { -2.0 }, 1);
            } else {
                probe.step(1);
            }
            step.push(begun.elapsed().as_secs_f64() * 1000.0);
            let begun = Instant::now();
            probe.submit_frame().unwrap();
            draw.push(begun.elapsed().as_secs_f64() * 1000.0);
        }
        report(&format!("{label} zoom"), &mut step, &mut draw);
        let (mut step, mut draw) = (Vec::new(), Vec::new());
        for _ in 0..60 {
            let begun = Instant::now();
            probe.step(1);
            step.push(begun.elapsed().as_secs_f64() * 1000.0);
            let begun = Instant::now();
            probe.submit_frame().unwrap();
            draw.push(begun.elapsed().as_secs_f64() * 1000.0);
        }
        report(&format!("{label} idle"), &mut step, &mut draw);
    };

    command(&host, &mut probe, "texgraph.new", json!("Material"));
    command(
        &host,
        &mut probe,
        "layout.floatPanel",
        json!("TextureGraph"),
    );
    enlarge(&mut probe);
    command(&host, &mut probe, "texgraph.frame", json!(null));
    probe.step(40);
    measure(&mut probe, "texture graph", "NodeCanvas");

    command(
        &host,
        &mut probe,
        "layout.closePanel",
        json!("TextureGraph"),
    );
    show_panel(&host, &mut probe, "Animation");
    probe.press("Tab_Animation", 20);
    probe.press("AnimationView_graph", 20);
    probe.press("GraphNew_locomotion", 30);
    command(&host, &mut probe, "layout.floatPanel", json!("Animation"));
    enlarge(&mut probe);
    command(&host, &mut probe, "animgraph.frame", json!(null));
    probe.step(40);
    measure(&mut probe, "animation graph", "GraphCanvas");
    assert!(probe.logs.is_empty(), "{:?}", probe.logs);
}
