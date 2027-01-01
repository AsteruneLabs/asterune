use std::time::Instant;

use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;

use super::large_place::{AstraProfile, Report, frame, is_group, ms, opened_project};
use super::*;

fn timed(probe: &mut ShellProbe, run: impl FnOnce(&mut ShellProbe)) -> f64 {
    let start = Instant::now();
    run(probe);
    probe.step(1);
    probe.submit_frame().unwrap();
    ms(start)
}

fn centre(rect: [f32; 4]) -> (f32, f32) {
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

fn heaviest_mesh(host: &StudioHost) -> Option<u64> {
    let project = host.project.borrow();
    let arena = project.document().arena();
    arena
        .iter()
        .filter_map(|node| {
            let geometry = crate::document::geometry::geometry_of(arena, node.id)?;
            Some((geometry.mesh().live_faces().count(), node.id))
        })
        .max()
        .map(|(_, id)| id)
}

fn largest_image(root: &std::path::Path) -> Option<String> {
    fn walk(dir: &std::path::Path, out: &mut Vec<(u64, std::path::PathBuf)>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("png" | "jpg" | "jpeg")
            ) {
                out.push((entry.metadata().map_or(0, |m| m.len()), path));
            }
        }
    }
    let assets = root.join("assets");
    let mut found = Vec::new();
    walk(&assets, &mut found);
    let (_, path) = found.into_iter().max()?;
    let relative = path.strip_prefix(&assets).ok()?;
    Some(format!("asset://{}", relative.to_string_lossy()))
}

#[test]
#[ignore = "manual editor tools benchmark"]
fn tools_bench() {
    let (project, name, opened, scratch) = opened_project();
    let root = project.root().to_path_buf();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    const W: u32 = 1600;
    const H: u32 = 1000;
    let mut probe = shell::probe(&config(), host.clone(), (W, H), 1, true).unwrap();
    for _ in 0..120 {
        frame(&mut probe);
    }
    let mut report = Report::default();
    report.one(&format!("tools open {name}"), opened);
    let mut astra = AstraProfile::new();

    let model = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena
            .iter()
            .filter(|node| is_group(node))
            .max_by_key(|node| arena.descendants(node.id).len())
            .map(|node| node.id)
    };
    if let Some(model) = model {
        for round in ["first", "again"] {
            astra.begin();
            host.invoke("document.select", &json!({ "ids": [model] }))
                .unwrap();
            let start = Instant::now();
            let mut samples = Vec::new();
            let mut measured = false;
            while start.elapsed().as_secs_f64() < 120.0 {
                samples.push(frame(&mut probe));
                let stats = probe.viewport("meshStats", json!({})).ok();
                if stats.is_some_and(|stats| !stats["lod"].is_null()) {
                    measured = true;
                    break;
                }
            }
            report.one(&format!("select model {round} until measured"), ms(start));
            assert!(measured, "the model's levels are measured");
            report.many(&format!("select model {round} frames"), samples);
            astra.end(&format!("select model {round}"));
            host.invoke("document.select", &json!({ "ids": [] }))
                .unwrap();
            for _ in 0..20 {
                frame(&mut probe);
            }
        }
    }

    let run = |_: &mut ShellProbe, id: &str, target: Value| {
        host.mcp_call(
            "commands",
            &json!({ "action": "run", "id": id, "target": target }),
        )
        .expect("run");
    };
    run(&mut probe, "layout.reveal", json!("Image"));
    probe.step(10);
    let drag = |probe: &mut ShellProbe, name: &str, dx: f32, dy: f32| {
        let Some(rect) = probe.rect(name) else {
            return;
        };
        let from = centre(rect);
        probe.hold(name, from, (from.0 + dx, from.1 + dy), 10);
        probe.release(name, 10);
    };
    drag(&mut probe, "ConsoleSplitter", 0.0, -420.0);
    drag(&mut probe, "DockSplitter_under:1", 380.0, 0.0);
    probe.step(10);
    if let Some(mesh) = heaviest_mesh(&host) {
        host.invoke("document.select", &json!({ "ids": [mesh] }))
            .unwrap();
        probe.step(10);
    }
    let image = largest_image(&root).expect("a picture in the project");
    eprintln!("tools image {image}");
    astra.begin();
    let start = Instant::now();
    run(&mut probe, "image.open", json!(image));
    let mut samples = Vec::new();
    while probe.rect("ImagePicture").is_none() && start.elapsed().as_secs_f64() < 60.0 {
        samples.push(frame(&mut probe));
    }
    for _ in 0..10 {
        samples.push(frame(&mut probe));
    }
    report.one("image open until shown", ms(start));
    report.many("image open frames", samples);
    astra.end("image open");

    let canvas = probe.rect("ImageCanvas").expect("the canvas");
    let middle = centre(canvas);

    probe.mouse_move((canvas[0] - 200.0, canvas[1] - 200.0), 4);
    astra.begin();
    let samples: Vec<f64> = (0..120).map(|_| frame(&mut probe)).collect();
    report.many("image idle", samples);
    astra.end("image idle");

    astra.begin();
    let samples: Vec<f64> = (0..120)
        .map(|step| {
            let x = canvas[0] + canvas[2] * (0.2 + 0.6 * step as f32 / 120.0);
            timed(&mut probe, |probe| probe.mouse_move((x, middle.1), 0))
        })
        .collect();
    report.many("image hover", samples);
    astra.end("image hover");

    astra.begin();
    let mut samples = Vec::new();
    probe.mouse_move(middle, 1);
    for notches in [1.0_f32; 12].into_iter().chain([-1.0; 12]) {
        samples.push(timed(&mut probe, |probe| {
            probe.wheel("ImageCanvas", notches, 0);
        }));
        for _ in 0..2 {
            samples.push(frame(&mut probe));
        }
    }
    report.many("image zoom", samples);
    astra.end("image zoom");

    run(&mut probe, "image.zoom", json!(4));
    for _ in 0..10 {
        frame(&mut probe);
    }
    astra.begin();
    probe.mouse_down(middle, 1);
    let samples: Vec<f64> = (0..120)
        .map(|step| {
            let angle = step as f32 * 0.1;
            let at = (
                middle.0 + 120.0 * angle.cos(),
                middle.1 + 80.0 * angle.sin(),
            );
            timed(&mut probe, |probe| probe.mouse_move(at, 0))
        })
        .collect();
    probe.mouse_up(1);
    report.many("image pan", samples);
    astra.end("image pan");
    run(&mut probe, "image.fit", Value::Null);
    for _ in 0..10 {
        frame(&mut probe);
    }

    astra.begin();
    let start = Instant::now();
    assert!(probe.press("Image_Source", 0), "the source button");
    let mut samples = vec![frame(&mut probe)];
    for _ in 0..10 {
        samples.push(frame(&mut probe));
    }
    report.one("chooser open", ms(start));
    report.many("chooser open frames", samples);
    astra.end("chooser open");
    let list = probe.rect("ReferenceList").expect("the chooser's list");
    astra.begin();
    let mut samples = Vec::new();
    for lines in [-3.0_f32; 10].into_iter().chain([3.0; 10]) {
        samples.push(timed(&mut probe, |probe| {
            probe.scroll_at(centre(list), lines, 0)
        }));
        samples.push(frame(&mut probe));
    }
    report.many("chooser scroll", samples);
    astra.end("chooser scroll");
    astra.begin();
    let mut samples = Vec::new();
    let rows = probe.names_with_prefix("Pick_");
    for row in rows.iter().take(24) {
        let Some(rect) = probe.rect(row) else {
            continue;
        };
        let at = centre(rect);
        if at.1 < list[1] || at.1 > list[1] + list[3] {
            continue;
        }
        samples.push(timed(&mut probe, |probe| probe.mouse_move(at, 0)));
        for _ in 0..3 {
            samples.push(frame(&mut probe));
        }
    }
    report.many("chooser hover rows", samples);
    astra.end("chooser hover rows");
    probe.key("Escape", false, false, 10);
    run(&mut probe, "layout.closePanel", json!("Image"));
    probe.step(10);

    astra.begin();
    let start = Instant::now();
    run(&mut probe, "inspector.show", json!(image));
    let samples: Vec<f64> = (0..20).map(|_| frame(&mut probe)).collect();
    report.one("inspect image", ms(start));
    report.many("inspect image frames", samples);
    astra.end("inspect image");

    let viewport = probe.rect("EngineViewport").expect("the viewport");
    for mode in [30, 37, 38, 31, 32, 35, 41, 42, 39, 40, 0] {
        let label = format!("view mode {mode}");
        astra.begin();
        let mut samples = vec![timed(&mut probe, |probe| {
            run(probe, "preferences.renderView", json!(mode))
        })];
        samples.extend((0..20).map(|_| frame(&mut probe)));
        report.many(&label, samples);
        astra.end(&label);
    }

    if let Some(mesh) = heaviest_mesh(&host) {
        let mut samples = Vec::new();
        for count in [1usize, 10, 100, 1000, 10000, 1, 2, 3] {
            let faces: Vec<usize> = (0..count).map(|face| face * 7).collect();
            let start = Instant::now();
            host.invoke(
                "uvs.describe",
                &json!({ "id": mesh, "faces": faces, "texture": 1024 }),
            )
            .unwrap();
            samples.push(ms(start));
        }
        report.many("uv describe per selection", samples);
    }

    astra.begin();
    let start = Instant::now();
    run(&mut probe, "modelling.editMesh", Value::Null);
    let samples: Vec<f64> = (0..30).map(|_| frame(&mut probe)).collect();
    report.one("edit mesh enter", ms(start));
    report.many("edit mesh enter frames", samples);
    astra.end("edit mesh enter");
    astra.begin();
    let middle = centre(viewport);
    let samples: Vec<f64> = (0..90)
        .map(|step| {
            let angle = step as f32 * 0.07;
            let at = (
                middle.0 + viewport[2] * 0.3 * angle.cos(),
                middle.1 + viewport[3] * 0.3 * angle.sin(),
            );
            timed(&mut probe, |probe| probe.mouse_move(at, 0))
        })
        .collect();
    report.many("edit mesh hover", samples);
    astra.end("edit mesh hover");
    probe.key("Escape", false, false, 10);
    probe.key("Tab", false, false, 10);

    let graph = std::fs::read_dir(root.join("assets/TextureGraphs"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|e| e == "texgraph"));
    if let Some(graph) = graph {
        let source = format!(
            "asset://{}",
            graph
                .strip_prefix(root.join("assets"))
                .unwrap()
                .to_string_lossy()
        );
        astra.begin();
        let start = Instant::now();
        run(&mut probe, "texgraph.open", json!(source));
        let mut samples = Vec::new();
        while probe.rect("TexGraphCanvas").is_none() && start.elapsed().as_secs_f64() < 60.0 {
            samples.push(frame(&mut probe));
        }
        samples.extend((0..60).map(|_| frame(&mut probe)));
        report.one("texture graph open", ms(start));
        report.many("texture graph open frames", samples);
        astra.end("texture graph open");
        for inspected in [false, true] {
            if inspected {
                run(
                    &mut probe,
                    "inspector.show",
                    json!(format!("{source}#node=1")),
                );
                for _ in 0..10 {
                    frame(&mut probe);
                }
            }
            let label = if inspected {
                "texture graph drag inspected"
            } else {
                "texture graph drag"
            };
            astra.begin();
            let samples: Vec<f64> = (0..20)
            .map(|step| {
                timed(&mut probe, |_| {
                    host.invoke(
                        "texgraph.edit",
                        &json!({
                            "label": "octaves",
                            "edits": [{ "op": "set", "id": 1, "name": "octaves", "value": 1 + step % 6 }],
                            "coalesce": "bench",
                        }),
                    )
                    .unwrap();
                })
            })
            .collect();
            report.many(label, samples);
            let samples: Vec<f64> = (0..30).map(|_| frame(&mut probe)).collect();
            report.many(&format!("{label} after"), samples);
            astra.end(label);
        }
        if let Some(canvas) = probe.rect("TexGraphCanvas") {
            let middle = centre(canvas);
            astra.begin();
            probe.mouse_move(middle, 1);
            let samples: Vec<f64> = (0..60)
                .map(|step| {
                    timed(&mut probe, |probe| {
                        probe.scroll_at(middle, if step % 30 < 15 { 1.0 } else { -1.0 }, 0)
                    })
                })
                .collect();
            report.many("texture graph zoom", samples);
            astra.end("texture graph pan");
        }
    }

    eprintln!("{}", report.lines.join("\n"));
    drop(probe);
    drop(host);
    let _ = std::fs::remove_dir_all(scratch);
}
