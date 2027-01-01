use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::profiler::sampler;

use super::*;
use crate::library;

pub(super) fn number(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

pub(super) fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

fn synthetic_png(path: &Path, side: u32, seed: u32) {
    let image = image::RgbaImage::from_fn(side, side, |x, y| {
        let v = (x.wrapping_mul(31) ^ y.wrapping_mul(17) ^ seed.wrapping_mul(97)) as u8;
        image::Rgba([v, v.wrapping_add(seed as u8), 255 - v, 255])
    });
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image.save(path).unwrap();
}

fn synthetic_project() -> StudioProject {
    let models = number("LARGE_PLACE_MODELS", 60);
    let parts = number("LARGE_PLACE_PARTS", 400);
    let images = number("LARGE_PLACE_IMAGES", 240);
    let materials = number("LARGE_PLACE_MATERIALS", 64);
    let mut project = scratch_project("large-place");
    let root = project.document().root();
    project
        .document_mut()
        .edit("Populate", |arena| {
            let world_root = arena
                .find_first_child_of_class(root, ClassId::World, false)
                .unwrap();
            for model_index in 0..models {
                let model = arena.allocate(
                    ClassId::Object,
                    format!("Building{model_index}"),
                    InstanceComponent::None,
                );
                arena.set_parent(model, Some(world_root))?;
                let mut holder = model;
                for part_index in 0..parts {
                    if part_index % 100 == 0 {
                        holder = arena.allocate(
                            ClassId::Folder,
                            format!("Floor{}", part_index / 100),
                            InstanceComponent::None,
                        );
                        arena.set_parent(holder, Some(model))?;
                    }
                    let id = arena.allocate(
                        ClassId::Object,
                        format!("Brick{part_index}"),
                        InstanceComponent::None,
                    );
                    let part = asterune_game_core::instance::object::ObjectComponent::block(
                        asterune_game_core::instance::object::Pose::at(glam::Vec3::new(
                            (model_index % 10) as f32 * 60.0 + (part_index % 10) as f32 * 4.5,
                            (part_index / 100) as f32 * 4.0 + 2.0,
                            (model_index / 10) as f32 * 60.0
                                + ((part_index / 10) % 10) as f32 * 4.5,
                        )),
                        glam::Vec3::new(4.0, 1.0, 4.0),
                        [0.37, 0.37, 0.37, 1.0],
                    );
                    arena.get_mut(id).unwrap().component = InstanceComponent::Object(part);
                    arena.note_component_replaced(id);
                    arena.set_parent(id, Some(holder))?;
                }
            }
            Ok(())
        })
        .unwrap();
    let library = library::root(&project);
    for index in 0..images {
        let side = [64, 256, 512, 1024][index % 4];
        synthetic_png(
            &library.join(format!("images/stress/Image{index:04}.png")),
            side,
            index as u32,
        );
    }
    if materials > 0 {
        let maps = asterune_testkit::scratch_path("large-place-maps");
        synthetic_png(&maps.join("color.png"), 512, 7);
        synthetic_png(&maps.join("normal.png"), 512, 9);
        for index in 0..materials {
            library::import_material(
                &library,
                &library::MaterialRequest {
                    name: format!("Material{index:03}"),
                    folder: vec!["materials".into()],
                    base: "Brick".into(),
                    maps: std::collections::BTreeMap::from([
                        (
                            "color".to_owned(),
                            library::prepare_map(&maps.join("color.png")).unwrap(),
                        ),
                        (
                            "normal".to_owned(),
                            library::prepare_map(&maps.join("normal.png")).unwrap(),
                        ),
                    ]),
                    tuning: Default::default(),
                },
                library::Conflict::KeepBoth,
            )
            .unwrap();
        }
        let _ = std::fs::remove_dir_all(&maps);
    }
    project
}

pub(super) fn opened_project() -> (StudioProject, String, f64, PathBuf) {
    match asterune_env::STUDIO_BENCH_PROJECT.string() {
        Some(source) => {
            let source = PathBuf::from(source);
            let copy = asterune_testkit::scratch_path("large-place-copy");
            let _ = std::fs::remove_dir_all(&copy);
            copy_dir(&source, &copy);
            let start = Instant::now();
            let project = StudioProject::open(&copy).unwrap();
            let opened = ms(start);
            let name = source.file_name().unwrap().to_string_lossy().into_owned();
            (project, name, opened, copy)
        }
        None => {
            let mut project = synthetic_project();
            project.save().unwrap();
            let path = project.root().to_path_buf();
            drop(project);
            let start = Instant::now();
            let project = StudioProject::open(&path).unwrap();
            let opened = ms(start);
            (project, "synthetic".into(), opened, path)
        }
    }
}

#[derive(Default)]
pub(super) struct Report {
    pub(super) lines: Vec<String>,
}

impl Report {
    pub(super) fn one(&mut self, name: &str, value: f64) {
        let line = format!("LARGE_PLACE {name} ms={value:.2}");
        eprintln!("{line}");
        self.lines.push(line);
    }

    pub(super) fn many(&mut self, name: &str, mut samples: Vec<f64>) {
        if samples.is_empty() {
            return;
        }
        samples.sort_by(f64::total_cmp);
        let mean = samples.iter().sum::<f64>() / samples.len() as f64;
        let late = samples.iter().filter(|&&ms| ms > 1000.0 / 60.0).count();
        let line = format!(
            "LARGE_PLACE {name} n={} mean={mean:.2} p50={:.2} p95={:.2} p99={:.2} max={:.2} over16.7={late}",
            samples.len(),
            samples[samples.len() / 2],
            samples[(samples.len() * 95 / 100).min(samples.len() - 1)],
            samples[(samples.len() * 99 / 100).min(samples.len() - 1)],
            samples.last().unwrap()
        );
        eprintln!("{line}");
        self.lines.push(line);
    }
}

pub(super) fn frame(probe: &mut ShellProbe) -> f64 {
    let start = Instant::now();
    probe.step(1);
    probe.submit_frame().unwrap();
    ms(start)
}

fn action(probe: &mut ShellProbe, run: impl FnOnce(&mut ShellProbe)) -> f64 {
    let start = Instant::now();
    run(probe);
    probe.submit_frame().unwrap();
    probe.step(1);
    probe.submit_frame().unwrap();
    ms(start)
}

pub(super) struct AstraProfile {
    on: bool,
    layout: asterune_game_core::gui::GuiLayoutStats,
    layout_nanos: u64,
    functions: HashMap<u32, sampler::FunctionEntry>,
    nodes: HashMap<u32, (u32, u32)>,
}

impl AstraProfile {
    pub(super) fn new() -> Self {
        let on = std::env::var_os("LARGE_PLACE_ASTRA").is_some();
        if on {
            asterune_game_core::profiler::control::apply(asterune_game_core::profiler::Settings {
                streaming: true,
                astra: true,
                scopes: false,
                interval_us: 100,
            });
        }
        Self {
            on,
            layout: Default::default(),
            layout_nanos: 0,
            functions: HashMap::new(),
            nodes: HashMap::new(),
        }
    }

    pub(super) fn begin(&mut self) {
        self.layout = asterune_game_core::gui::GuiLayoutStats::peek();
        self.layout_nanos = asterune_game_core::gui::layout_nanos();
        if self.on {
            self.learn();
            let _ = sampler::take_frame();
        }
    }

    fn learn(&mut self) {
        let dictionary = sampler::take_dictionary();
        for function in dictionary.functions {
            self.functions.insert(function.id, function);
        }
        for [id, parent, function] in dictionary.nodes {
            self.nodes.insert(id, (parent, function));
        }
    }

    pub(super) fn end(&mut self, label: &str) {
        let layout = asterune_game_core::gui::GuiLayoutStats::peek().since(self.layout);
        eprintln!(
            "LARGE_PLACE layout {label} requests={} passes={} rects={} ms={:.1}",
            layout.requests,
            layout.passes,
            layout.rects,
            (asterune_game_core::gui::layout_nanos() - self.layout_nanos) as f64 / 1e6
        );
        if !self.on {
            return;
        }
        let samples = sampler::take_frame();
        self.learn();
        let mut own: HashMap<u32, u64> = HashMap::new();
        let mut within: HashMap<u32, u64> = HashMap::new();
        let mut total = 0u64;
        for (node, time, _) in &samples.nodes {
            total += time;
            let Some(&(_, function)) = self.nodes.get(node) else {
                continue;
            };
            *own.entry(function).or_default() += time;
            let mut seen = Vec::new();
            let mut cursor = *node;
            while let Some(&(parent, function)) = self.nodes.get(&cursor) {
                if !seen.contains(&function) {
                    seen.push(function);
                    *within.entry(function).or_default() += time;
                }
                cursor = parent;
            }
        }
        let name = |id: &u32| {
            self.functions.get(id).map_or_else(
                || format!("#{id}"),
                |entry| {
                    let source = entry.source.rsplit(['/', '.']).next().unwrap_or("");
                    format!("{}@{}:{}", entry.name, source, entry.line)
                },
            )
        };
        eprintln!("ASTRA {label} total={:.2} ms", total as f64 / 1e6);
        let mut by_own: Vec<_> = own.iter().collect();
        by_own.sort_by(|a, b| b.1.cmp(a.1));
        for (function, time) in by_own.iter().take(
            std::env::var("LARGE_PLACE_ASTRA_ROWS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(18),
        ) {
            eprintln!("  self {:>8.2} ms {}", **time as f64 / 1e6, name(function));
        }
        let mut by_within: Vec<_> = within.iter().collect();
        by_within.sort_by(|a, b| b.1.cmp(a.1));
        let internal = |id: &u32| {
            self.functions.get(id).is_some_and(|entry| {
                [
                    "Reconciler",
                    "Hooks",
                    "Element",
                    "Root",
                    "Scope",
                    "Astrux",
                    "Symbols",
                    "Component",
                    "Host",
                ]
                .iter()
                .any(|file| entry.source.ends_with(file))
                    || entry.source.is_empty()
            })
        };
        for (function, time) in by_within
            .iter()
            .filter(|(function, _)| !internal(function))
            .take(
                std::env::var("LARGE_PLACE_ASTRA_ROWS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(45),
            )
        {
            eprintln!("  incl {:>8.2} ms {}", **time as f64 / 1e6, name(function));
        }
        if let Ok(focus) = std::env::var("LARGE_PLACE_ASTRA_FOCUS") {
            let mut below: HashMap<String, u64> = HashMap::new();
            for (node, time, _) in &samples.nodes {
                let mut path = Vec::new();
                let mut cursor = *node;
                while let Some(&(parent, function)) = self.nodes.get(&cursor) {
                    path.push(function);
                    cursor = parent;
                }
                let Some(at) = path.iter().position(|function| name(function) == focus) else {
                    continue;
                };
                let callee = path[..at]
                    .iter()
                    .rev()
                    .find(|function| !internal(function))
                    .map_or_else(|| "(Astrux and itself)".to_owned(), name);
                *below.entry(callee).or_default() += time;
            }
            let mut below: Vec<_> = below.into_iter().collect();
            below.sort_by_key(|entry| std::cmp::Reverse(entry.1));
            eprintln!("ASTRA focus {focus}");
            for (callee, time) in below.iter().take(30) {
                eprintln!("  under {:>8.2} ms {callee}", *time as f64 / 1e6);
            }
        }
    }
}

fn biggest_branch(host: &StudioHost, probe: &mut ShellProbe, report: &mut Report) -> Vec<u64> {
    let mut opened = Vec::new();
    let mut parent = None;
    for depth in 0..6 {
        let nodes = children(host, parent);
        let Some(node) = (if parent.is_none() {
            nodes.iter().find(|row| row["class"] == "World")
        } else {
            nodes
                .iter()
                .min_by_key(|row| std::cmp::Reverse(row["children"].as_u64().unwrap_or(0)))
        }) else {
            break;
        };
        if node["children"].as_u64().unwrap_or(0) == 0 {
            break;
        }
        let id = node["id"].as_u64().unwrap();
        if !probe.holds(&format!("Twisty_{id}")) {
            break;
        }
        let elapsed = action(probe, |probe| {
            assert!(probe.press(&format!("Twisty_{id}"), 1));
        });
        report.one(
            &format!(
                "explorer.expand depth={depth} children={}",
                node["children"]
            ),
            elapsed,
        );
        opened.push(id);
        parent = Some(id);
    }
    opened
}

fn expand_all_in(host: &StudioHost, probe: &mut ShellProbe, parent: u64, report: &mut Report) {
    let rows = children(host, Some(parent));
    let mut samples = Vec::new();
    for row in rows
        .iter()
        .filter(|row| row["children"].as_u64().unwrap_or(0) > 0)
        .take(40)
    {
        let id = row["id"].as_u64().unwrap();
        let name = format!("Twisty_{id}");
        if !probe.holds(&name) {
            continue;
        }
        samples.push(action(probe, |probe| {
            probe.press(&name, 1);
        }));
    }
    report.many("explorer.expand_sibling", samples);
}

pub(super) fn is_group(node: &asterune_game_core::instance::InstanceNode) -> bool {
    matches!(&node.component, InstanceComponent::Object(object) if object.geometry.is_none())
}

fn parts_in(host: &StudioHost) -> Vec<u64> {
    host.project
        .borrow()
        .document()
        .arena()
        .iter()
        .filter(|node| matches!(&node.component, InstanceComponent::Object(object) if object.geometry.is_some()))
        .map(|node| node.id)
        .collect()
}

#[test]
#[ignore = "manual large-place benchmark"]
fn large_place_bench() {
    let mut report = Report::default();
    let (project, name, opened, scratch) = opened_project();
    eprintln!(
        "LARGE_PLACE place={name} instances={}",
        project.document().arena().len()
    );
    report.one("open.project", opened);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let start = Instant::now();
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 1, true).unwrap();
    report.one("mount.first_frame", ms(start));
    assert!(probe.rgba.is_some(), "the benchmark needs a GPU");
    let start = Instant::now();
    for _ in 0..60 {
        probe.step(1);
        probe.submit_frame().unwrap();
    }
    report.one("mount.60_frames", ms(start));
    let mut astra = AstraProfile::new();

    let idle: Vec<f64> = (0..60).map(|_| frame(&mut probe)).collect();
    report.many("idle", idle);
    for _ in 0..180 {
        frame(&mut probe);
    }
    let idle: Vec<f64> = (0..120).map(|_| frame(&mut probe)).collect();
    report.many("idle.default_view", idle);
    {
        let (low, high) = {
            let project = host.project.borrow();
            let mut low = glam::Vec3::splat(f32::MAX);
            let mut high = glam::Vec3::splat(f32::MIN);
            let arena = project.document().arena();
            for (id, _) in arena.world_objects() {
                if let Some(pose) = arena.world_pose(id) {
                    low = low.min(pose.position);
                    high = high.max(pose.position);
                }
            }
            (low, high)
        };
        if low.x <= high.x {
            let centre = (low + high) / 2.0;
            let reach = (high - low).length().max(20.0);
            let eye = centre + glam::Vec3::new(0.35, 0.45, 0.5).normalize() * reach * 0.9;
            probe
                .viewport(
                    "lookAt",
                    json!({ "eye": eye.to_array(), "focus": centre.to_array(), "now": true }),
                )
                .unwrap();
            for _ in 0..30 {
                frame(&mut probe);
            }
            astra.begin();
            let idle: Vec<f64> = (0..60).map(|_| frame(&mut probe)).collect();
            report.many("idle.whole_scene_in_view", idle);
            astra.end("idle.whole_scene_in_view");
        }
    }

    astra.begin();
    let opened = biggest_branch(&host, &mut probe, &mut report);
    astra.end("explorer.expand");
    if let Some(&model) = opened.get(1) {
        astra.begin();
        expand_all_in(&host, &mut probe, model, &mut report);
        astra.end("explorer.expand_sibling");
    }
    let rows = probe
        .elements
        .iter()
        .filter(|(name, _)| name.starts_with("Row_"))
        .count();
    eprintln!("LARGE_PLACE explorer mounted rows={rows}");

    astra.begin();
    let idle: Vec<f64> = (0..60).map(|_| frame(&mut probe)).collect();
    report.many("idle.expanded", idle);
    astra.end("idle.expanded");

    astra.begin();
    let at = centre(&probe, "TreeView");
    let mut scroll = Vec::new();
    for index in 0..60 {
        let start = Instant::now();
        probe.scroll_at(at, if index < 30 { -3.0 } else { 3.0 }, 1);
        probe.submit_frame().unwrap();
        scroll.push(ms(start));
    }
    report.many("explorer.scroll", scroll);
    astra.end("explorer.scroll");

    let visible: Vec<String> = probe
        .elements
        .iter()
        .filter(|(name, rect)| {
            name.starts_with("Row_") && rect[1] > at.1 - 200.0 && rect[1] < at.1 + 200.0
        })
        .map(|(name, _)| name.clone())
        .take(20)
        .collect();
    astra.begin();
    let mut clicks = Vec::new();
    for row in &visible {
        clicks.push(action(&mut probe, |probe| {
            probe.press(row, 1);
        }));
    }
    report.many("select.explorer_click", clicks);
    astra.end("select.explorer_click");

    let parts = parts_in(&host);
    astra.begin();
    let mut picks = Vec::new();
    for id in parts.iter().step_by((parts.len() / 20).max(1)).take(20) {
        picks.push(action(&mut probe, |probe| {
            host.invoke("document.select", &json!({ "ids": [id] }))
                .unwrap();
            probe.step(1);
        }));
    }
    report.many("select.viewport_pick", picks);
    astra.end("select.viewport_pick");

    let selected: Vec<f64> = (0..30).map(|_| frame(&mut probe)).collect();
    report.many("idle.one_selected", selected);

    for count in [100usize, 1000, 5000] {
        let ids: Vec<u64> = parts.iter().copied().take(count).collect();
        if ids.len() < count {
            continue;
        }
        astra.begin();
        let elapsed = action(&mut probe, |probe| {
            host.invoke("document.select", &json!({ "ids": ids }))
                .unwrap();
            probe.step(1);
        });
        report.one(&format!("select.many n={count}"), elapsed);
        astra.end(&format!("select.many n={count}"));
        let held: Vec<f64> = (0..20).map(|_| frame(&mut probe)).collect();
        report.many(&format!("idle.selected n={count}"), held);
    }
    let elapsed = action(&mut probe, |probe| {
        host.invoke("document.select", &json!({ "ids": [] }))
            .unwrap();
        probe.step(1);
    });
    report.one("select.clear", elapsed);

    let target = parts[parts.len() / 2];
    host.invoke("document.select", &json!({ "ids": [target] }))
        .unwrap();
    for _ in 0..4 {
        frame(&mut probe);
    }
    astra.begin();
    let mut edits = Vec::new();
    for index in 0..10 {
        edits.push(action(&mut probe, |probe| {
            host.invoke(
                "document.command",
                &json!({ "command": { "command": "setProperty", "id": target, "name": "Renderable.Transparency", "value": (index % 2) as f64 * 0.5 } }),
            )
            .unwrap();
            probe.step(1);
        }));
    }
    report.many("edit.property", edits);
    astra.end("edit.property");
    astra.begin();
    let mut inserts = Vec::new();
    let mut undos = Vec::new();
    for _ in 0..5 {
        inserts.push(action(&mut probe, |probe| {
            host.invoke(
                "document.command",
                &json!({ "command": { "command": "insert", "class": "Object" } }),
            )
            .unwrap();
            probe.step(1);
        }));
        undos.push(action(&mut probe, |probe| {
            host.invoke(
                "document.command",
                &json!({ "command": { "command": "undo" } }),
            )
            .unwrap();
            probe.step(1);
        }));
    }
    report.many("edit.insert", inserts);
    report.many("edit.undo", undos);
    astra.end("edit.insert_undo");

    let mut drags = Vec::new();
    astra.begin();
    for index in 0..30 {
        drags.push(action(&mut probe, |probe| {
            host.invoke(
                "document.command",
                &json!({ "command": { "command": "setProperty", "id": target, "name": "Position", "value": [index as f64 * 0.1, 10.0, 0.0] } }),
            )
            .unwrap();
            probe.step(1);
        }));
    }
    report.many("edit.move", drags);
    astra.end("edit.move");

    astra.begin();
    let start = Instant::now();
    assert!(probe.submit("SearchField", "Brick1", 1));
    probe.submit_frame().unwrap();
    report.one("search.submit", ms(start));
    let mut typing = Vec::new();
    for text in ["B", "Br", "Bri", "Bric", "Brick", "Brick2"] {
        typing.push(action(&mut probe, |probe| {
            probe.set_text("SearchField", text, 1);
        }));
        for _ in 0..6 {
            frame(&mut probe);
        }
    }
    report.many("search.type", typing);
    let start = Instant::now();
    assert!(probe.submit("SearchField", "", 1));
    probe.submit_frame().unwrap();
    report.one("search.clear", ms(start));
    astra.end("search");

    astra.begin();
    let start = Instant::now();
    assert!(probe.press("Tab_Assets", 1));
    probe.submit_frame().unwrap();
    report.one("assets.open", ms(start));
    let mut settle = Vec::new();
    for _ in 0..40 {
        settle.push(frame(&mut probe));
    }
    report.many("assets.after_open", settle);
    astra.end("assets.open");
    for folder in [
        "AssetFolder_images",
        "AssetFolder_images/stress",
        "AssetFolder_images/zombies",
        "AssetFolder_images/nacht",
        "AssetFolder_images/nacht/pbr",
        "AssetFolder_materials",
    ] {
        if !probe.holds(folder) {
            continue;
        }
        astra.begin();
        let elapsed = action(&mut probe, |probe| {
            probe.press(folder, 1);
        });
        report.one(&format!("assets.folder {folder}"), elapsed);
        let mut settle = Vec::new();
        for _ in 0..60 {
            settle.push(frame(&mut probe));
        }
        report.many(&format!("assets.folder_frames {folder}"), settle);
        astra.end(&format!("assets.folder {folder}"));
        if let Some(grid) = probe.rect("LibraryGrid") {
            astra.begin();
            let at = (grid[0] + grid[2] / 2.0, grid[1] + grid[3] / 2.0);
            let mut scroll = Vec::new();
            for index in 0..40 {
                let start = Instant::now();
                probe.scroll_at(at, if index < 20 { -3.0 } else { 3.0 }, 1);
                probe.submit_frame().unwrap();
                scroll.push(ms(start));
            }
            report.many(&format!("assets.scroll {folder}"), scroll);
            astra.end(&format!("assets.scroll {folder}"));
        }
    }
    let idle: Vec<f64> = (0..60).map(|_| frame(&mut probe)).collect();
    report.many("idle.assets", idle);

    if let Some(path) = asterune_env::STUDIO_BENCH_CAPTURE.string() {
        probe.capture();
        image::save_buffer(
            path,
            probe.rgba.as_ref().unwrap(),
            1600,
            900,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    for log in &probe.logs {
        eprintln!("LARGE_PLACE log {log}");
    }
    drop(probe);
    drop(host);
    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
#[ignore = "manual: what a project's parts are made of"]
fn large_place_composition() {
    let (project, name, _, scratch) = opened_project();
    let arena = project.document().arena();
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for node in arena.iter() {
        if let InstanceComponent::Object(object) = &node.component {
            *counts.entry("objects".into()).or_default() += 1;
            if let Some(look) = &object.renderable {
                if look.material == asterune_game_core::enums::MATERIAL_GLOW {
                    *counts.entry("neon".into()).or_default() += 1;
                }
                if look.transparency > 0.0 && look.transparency < 0.999 {
                    *counts.entry("transparent".into()).or_default() += 1;
                }
                if look.transparency >= 0.999 {
                    *counts.entry("invisible".into()).or_default() += 1;
                }
            }
            if object
                .geometry
                .as_ref()
                .is_some_and(|geometry| geometry.source.mesh().is_some())
            {
                *counts.entry("mesh".into()).or_default() += 1;
            }
            if object.body.is_some() {
                *counts.entry("bodies".into()).or_default() += 1;
            }
        }
        *counts
            .entry(format!("class {}", node.class.name()))
            .or_default() += 1;
    }
    let mut rows: Vec<_> = counts.into_iter().collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.1));
    eprintln!("{name}: {rows:?}");
    drop(project);
    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
#[ignore = "manual large-place benchmark"]
fn large_place_idle() {
    let (project, _, _, scratch) = opened_project();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 1, true).unwrap();
    for _ in 0..240 {
        probe.step(1);
        probe.submit_frame().unwrap();
    }
    let seconds = number("LARGE_PLACE_IDLE_SECS", 3) as f64;
    let mut report = Report::default();
    let (mut steps, mut submits) = (Vec::new(), Vec::new());
    let start = Instant::now();
    while start.elapsed().as_secs_f64() < seconds {
        let at = Instant::now();
        probe.step(1);
        steps.push(ms(at));
        let at = Instant::now();
        probe.submit_frame().unwrap();
        submits.push(ms(at));
    }
    report.many("idle.step", steps);
    report.many("idle.submit", submits);
    drop(probe);
    drop(host);
    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
#[ignore = "manual large-place benchmark"]
fn large_place_loop() {
    let what = std::env::var("LARGE_PLACE_LOOP").unwrap_or_else(|_| "move".into());
    if std::env::var_os("HEAVY_SPAWN_HELPER").is_some()
        && let Some(exe) = asterune_env::PLAY_EXE.os()
    {
        asterune_spawn::start_with(std::path::Path::new(&exe));
    }
    let (project, _, _, scratch) = opened_project();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 1, true).unwrap();
    for _ in 0..240 {
        frame(&mut probe);
    }
    let parts = parts_in(&host);
    let target = parts[parts.len() / 2];
    let model = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena
            .iter()
            .filter(|node| is_group(node))
            .max_by_key(|node| arena.descendants(node.id).len())
            .map_or(target, |node| node.id)
    };
    host.invoke("document.select", &json!({ "ids": [target] }))
        .unwrap();
    let opened = if what == "expand" {
        biggest_branch(&host, &mut probe, &mut Report::default())
    } else {
        Vec::new()
    };
    for _ in 0..30 {
        frame(&mut probe);
    }
    let seconds = number("LARGE_PLACE_IDLE_SECS", 5) as f64;
    let mut astra = AstraProfile::new();
    astra.begin();
    let mut samples = Vec::new();
    let mut split: (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) = Default::default();
    let start = Instant::now();
    let mut index = 0usize;
    let every = std::env::var("LARGE_PLACE_EVERY")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(1)
        .max(1);
    let mut frame_index = 0usize;
    while start.elapsed().as_secs_f64() < seconds {
        frame_index += 1;
        let acting = frame_index.is_multiple_of(every);
        if acting {
            index += 1;
        }
        let at = Instant::now();
        if acting {
            match what.as_str() {
                "move" => {
                    if index == 1 {
                        host.invoke("document.beginTransform", &json!({ "label": "Move" }))
                            .unwrap();
                    }
                    host.invoke(
                    "document.command",
                    &json!({ "command": { "command": "transform", "name": "Position", "edits": [{ "id": target, "value": [(index % 50) as f64 * 0.1, 10.0, 0.0] }] } }),
                )
                .unwrap();
                }
                "position" => {
                    host.invoke(
                    "document.command",
                    &json!({ "command": { "command": "setProperty", "id": target, "name": "Position", "value": [(index % 50) as f64 * 0.1, 10.0, 0.0] } }),
                )
                .unwrap();
                }
                "property" => {
                    host.invoke(
                    "document.command",
                    &json!({ "command": { "command": "setProperty", "id": target, "name": "Renderable.Transparency", "value": 0.01 + (index % 90) as f64 * 0.01 } }),
                )
                .unwrap();
                }
                "pick" => {
                    let id = parts[(index * 7919) % parts.len()];
                    host.invoke("document.select", &json!({ "ids": [id] }))
                        .unwrap();
                }
                "click" => {
                    if index.is_multiple_of(10) {
                        let id = parts[(index * 7919) % parts.len()];
                        host.invoke("document.select", &json!({ "ids": [id] }))
                            .unwrap();
                    }
                }
                "insert" => {
                    let payload = if index % 2 == 1 {
                        json!({ "command": { "command": "insert", "class": "Object" } })
                    } else {
                        json!({ "command": { "command": "undo" } })
                    };
                    host.invoke("document.command", &payload).unwrap();
                }
                "orbit" => {
                    probe
                        .viewport("orbit", json!({ "x": 4.0, "y": 0.0 }))
                        .unwrap();
                }
                "expand" => {
                    if let Some(id) = opened.last() {
                        probe.press(&format!("Twisty_{id}"), 0);
                    }
                }
                "duplicate" => {
                    if index % 2 == 1 {
                        host.invoke("document.select", &json!({ "ids": [model] }))
                            .unwrap();
                        host.invoke(
                            "document.command",
                            &json!({ "command": { "command": "duplicate" } }),
                        )
                        .unwrap();
                    } else {
                        host.invoke(
                            "document.command",
                            &json!({ "command": { "command": "undo" } }),
                        )
                        .unwrap();
                    }
                }
                "delete" => match index % 20 {
                    1 => {
                        host.invoke("document.select", &json!({ "ids": [model] }))
                            .unwrap();
                        host.invoke(
                            "document.command",
                            &json!({ "command": { "command": "delete" } }),
                        )
                        .unwrap();
                    }
                    11 => {
                        host.invoke(
                            "document.command",
                            &json!({ "command": { "command": "undo" } }),
                        )
                        .unwrap();
                    }
                    _ => {}
                },
                "problems" => {
                    host.invoke(
                    "document.command",
                    &json!({ "command": { "command": "rename", "id": target, "name": format!("Renamed{index}") } }),
                )
                .unwrap();
                    let start = Instant::now();
                    host.invoke("lang.problems", &json!({})).unwrap();
                    if index.is_multiple_of(20) {
                        eprintln!("PROBLEMS {:.2} ms", ms(start));
                    }
                }
                "save" => {
                    if index % 20 == 1 {
                        host.invoke(
                        "document.command",
                        &json!({ "command": { "command": "rename", "id": target, "name": format!("Saved{index}") } }),
                    )
                    .unwrap();
                        host.invoke("project.saveInBackground", &Value::Null)
                            .unwrap();
                    }
                }
                "resize" => {
                    let step = (index % 40) as u32;
                    let width = if step < 20 {
                        1500 + step * 5
                    } else {
                        1600 - (step - 20) * 5
                    };
                    probe.resize(width, 900, 0);
                }
                "play" => match index % 60 {
                    1 => {
                        host.invoke("process.playtest", &json!({ "action": "start" }))
                            .unwrap();
                    }
                    31 => {
                        host.invoke("process.playtest", &json!({ "action": "stop" }))
                            .unwrap();
                    }
                    _ => {}
                },
                "output" => {
                    for line in 0..100 {
                        host.push(json!({
                        "kind": "output",
                        "text": format!("tick {index} line {line}: a message from a busy script"),
                        "severity": "info",
                    }));
                    }
                }
                "bgspawn" => {
                    if index.is_multiple_of(30) {
                        std::thread::spawn(|| {
                            let start = Instant::now();
                            let _ = asterune_spawn::output(&mut std::process::Command::new(
                                "/bin/true",
                            ));
                            eprintln!("BGSPAWN ran in {:.1} ms", ms(start));
                        });
                    }
                }
                "held1000" => {
                    if index == 1 {
                        let ids: Vec<u64> = parts.iter().copied().take(1000).collect();
                        host.invoke("document.select", &json!({ "ids": ids }))
                            .unwrap();
                    }
                }
                "copy" => {
                    host.invoke("document.select", &json!({ "ids": [model] }))
                        .unwrap();
                    host.invoke(
                        "document.command",
                        &json!({ "command": { "command": "copy" } }),
                    )
                    .unwrap();
                }
                "selectall" => {
                    let ids: &[u64] = if index % 2 == 1 { &parts } else { &[] };
                    host.invoke("document.select", &json!({ "ids": ids }))
                        .unwrap();
                }
                other => panic!("unknown LARGE_PLACE_LOOP {other}"),
            }
        }
        let invoked = Instant::now();
        probe.step(1);
        let stepped = Instant::now();
        let cpu_before = thread_cpu_ms();
        probe.submit_frame().unwrap();
        split.3.push(thread_cpu_ms() - cpu_before);
        if index % 40 == 20 && std::env::var_os("LARGE_PLACE_GPU").is_some() {
            let passes = probe.gpu_passes();
            let total: f32 = passes.iter().map(|(_, ms)| ms).sum();
            let top: Vec<String> = passes
                .iter()
                .take(8)
                .map(|(name, ms)| format!("{name}={ms:.2}"))
                .collect();
            eprintln!("GPU total={total:.2} {}", top.join(" "));
        }
        split.0.push((invoked - at).as_secs_f64() * 1000.0);
        split.1.push((stepped - invoked).as_secs_f64() * 1000.0);
        split.2.push(stepped.elapsed().as_secs_f64() * 1000.0);
        if std::env::var_os("LARGE_PLACE_TRACE").is_some() && ms(at) > 8.0 {
            eprintln!(
                "LARGE_PLACE frame {frame_index} ({}): {:.1} ms",
                frame_index % every.max(10),
                ms(at)
            );
        }
        if ms(at) > 40.0 {
            eprintln!(
                "LARGE_PLACE slow iteration {index}: {:.1} ms (action {:.1}, step {:.1}, submit cpu {:.1})",
                ms(at),
                split.0.last().copied().unwrap_or_default(),
                split.1.last().copied().unwrap_or_default(),
                split.3.last().copied().unwrap_or_default()
            );
        }
        samples.push(ms(at));
    }
    astra.end(&format!("loop.{what}"));
    let mut report = Report::default();
    report.many(&format!("loop.{what}"), samples);
    report.many(&format!("loop.{what}.action"), split.0);
    report.many(&format!("loop.{what}.step"), split.1);
    report.many(&format!("loop.{what}.submit"), split.2);
    report.many(&format!("loop.{what}.submit_cpu"), split.3);
    drop(probe);
    drop(host);
    let _ = std::fs::remove_dir_all(&scratch);
}

#[cfg(unix)]
fn thread_cpu_ms() -> f64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid out pointer for the calling thread's clock.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    time.tv_sec as f64 * 1000.0 + time.tv_nsec as f64 / 1e6
}

#[cfg(windows)]
fn thread_cpu_ms() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let zero = || FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero(), zero(), zero(), zero());
    // SAFETY: the calling thread's pseudo-handle and four valid out pointers.
    unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    let ticks = |time: FILETIME| ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64;
    (ticks(kernel) + ticks(user)) as f64 / 10_000.0
}

#[test]
#[ignore = "manual large-place benchmark"]
fn large_place_heavy() {
    if std::env::var_os("HEAVY_SPAWN_HELPER").is_some()
        && let Some(exe) = asterune_env::PLAY_EXE.os()
    {
        asterune_spawn::start_with(std::path::Path::new(&exe));
    }
    let (project, name, _, scratch) = opened_project();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 1, true).unwrap();
    for _ in 0..240 {
        frame(&mut probe);
    }
    eprintln!("HEAVY place={name}");
    let model = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena
            .iter()
            .filter(|node| is_group(node))
            .max_by_key(|node| arena.descendants(node.id).len())
            .map(|node| node.id)
            .expect("a model")
    };
    let size = host
        .project
        .borrow()
        .document()
        .arena()
        .descendants(model)
        .len();
    eprintln!("HEAVY model={model} descendants={size}");
    let run = |label: &str, probe: &mut ShellProbe, act: &mut dyn FnMut(&mut ShellProbe)| {
        let start = Instant::now();
        act(probe);
        let acted = ms(start);
        probe.step(1);
        probe.submit_frame().unwrap();
        let landed = ms(start);
        let mut split = Vec::new();
        let frames: Vec<f64> = (0..30)
            .map(|index| {
                if index >= 30 {
                    return frame(probe);
                }
                let start = Instant::now();
                let cpu = thread_cpu_ms();
                probe.step(1);
                let stepped = ms(start);
                probe.submit_frame().unwrap();
                let total = ms(start);
                split.push(format!(
                    "{stepped:.1}+{:.1}(cpu {:.1})",
                    total - stepped,
                    thread_cpu_ms() - cpu
                ));
                total
            })
            .collect();
        if std::env::var_os("HEAVY_FRAMES").is_some() {
            eprintln!("HEAVY   step+submit {}", split.join(" "));
        }
        let after = frames.iter().copied().fold(0.0f64, f64::max);
        eprintln!("HEAVY {label} action={acted:.2} ms={landed:.2} after={after:.2}");
        if std::env::var_os("HEAVY_FRAMES").is_some() {
            let list: Vec<String> = frames.iter().map(|ms| format!("{ms:.1}")).collect();
            eprintln!("HEAVY   frames {}", list.join(" "));
        }
    };
    let select = |ids: &[u64]| {
        host.invoke("document.select", &json!({ "ids": ids }))
            .unwrap();
    };
    let command = |name: &str, payload: Value| {
        let mut command = payload;
        command["command"] = json!(name);
        host.invoke("document.command", &json!({ "command": command }))
            .unwrap()
    };
    run("select.model", &mut probe, &mut |_| select(&[model]));
    run("duplicate", &mut probe, &mut |_| {
        command("duplicate", json!({}));
    });
    run("undo.duplicate", &mut probe, &mut |_| {
        command("undo", json!({}));
    });
    select(&[model]);
    run("copy", &mut probe, &mut |_| {
        command("copy", json!({}));
    });
    run("paste", &mut probe, &mut |_| {
        command("paste", json!({}));
    });
    run("undo.paste", &mut probe, &mut |_| {
        command("undo", json!({}));
    });
    select(&[model]);
    run("rename", &mut probe, &mut |_| {
        command("rename", json!({ "id": model, "name": "Renamed" }));
    });
    run("delete", &mut probe, &mut |_| {
        select(&[model]);
        command("delete", json!({}));
    });
    run("undo.delete", &mut probe, &mut |_| {
        command("undo", json!({}));
    });
    let parts = parts_in(&host);
    run("select.all_parts", &mut probe, &mut |_| select(&parts));
    run("select.none", &mut probe, &mut |_| select(&[]));
    if asterune_env::PLAY_EXE.os().is_some() {
        run("play.start", &mut probe, &mut |_| {
            host.invoke("process.playtest", &json!({ "action": "start" }))
                .unwrap();
        });
        for _ in 0..180 {
            frame(&mut probe);
        }
        run("play.stop", &mut probe, &mut |_| {
            host.invoke("process.playtest", &json!({ "action": "stop" }))
                .unwrap();
        });
    }
    run("save.background", &mut probe, &mut |_| {
        host.invoke("project.saveInBackground", &Value::Null)
            .unwrap();
    });
    run("save.foreground", &mut probe, &mut |_| {
        host.invoke("project.save", &Value::Null).unwrap();
    });
    drop(probe);
    drop(host);
    let _ = std::fs::remove_dir_all(&scratch);
}
