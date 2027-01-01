use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;
use asterune_game_core::instance::object::{ObjectComponent, Pose};
use asterune_game_core::instance::{
    ClassId, InstanceArena, InstanceComponent, InstanceId, LightComponent, ScriptComponent,
};

use super::large_place::{AstraProfile, Report, frame, ms, number};
use super::*;
use crate::library;

const VERSION: u32 = 1;

fn scale() -> f64 {
    std::env::var("HUGE_SCALE")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1.0)
}

fn scaled(count: usize) -> usize {
    ((count as f64 * scale()).round() as usize).max(1)
}

fn bench_root() -> PathBuf {
    std::env::var_os("HUGE_PROJECT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| asterune_platform::fs::temp_dir().join("asterune-bench-huge"))
}

fn rss_mb() -> f64 {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|statm| statm.split_whitespace().nth(1)?.parse::<f64>().ok())
        .map_or(0.0, |pages| pages * 4096.0 / (1024.0 * 1024.0))
}

fn block(position: glam::Vec3, size: glam::Vec3, color: [f32; 4]) -> InstanceComponent {
    InstanceComponent::Object(ObjectComponent::block(Pose::at(position), size, color))
}

fn add(
    arena: &mut InstanceArena,
    parent: InstanceId,
    class: ClassId,
    name: String,
    component: InstanceComponent,
) -> anyhow::Result<InstanceId> {
    let id = arena.allocate(class, name, component);
    arena.note_component_replaced(id);
    arena.set_parent(id, Some(parent))?;
    Ok(id)
}

fn script(source: String) -> InstanceComponent {
    InstanceComponent::Script(ScriptComponent {
        source,
        disabled: false,
        ..Default::default()
    })
}

fn color(seed: usize) -> [f32; 4] {
    let hue = (seed * 37 % 360) as f32 / 360.0;
    [
        0.3 + 0.6 * (hue * std::f32::consts::TAU).sin().abs(),
        0.3 + 0.6 * (hue * std::f32::consts::PI + 1.0).sin().abs(),
        0.3 + 0.6 * (hue * 9.42 + 2.0).sin().abs(),
        1.0,
    ]
}

fn module_source(group: usize, index: usize) -> String {
    let mut source = String::from("--!strict\nlocal Util = require(game.Shared.Util)\n");
    if index > 0 {
        source.push_str(&format!(
            "local Previous = require(script.Parent.Module{})\n",
            index - 1
        ));
    }
    source.push_str(&format!(
        "\nexport type Item{index} = {{ id: number, name: string, weight: number, tags: {{ string }} }}\n\nlocal Module{index} = {{}}\n\n"
    ));
    for function in 0..12 {
        source.push_str(&format!(
            "--- Makes the {function}th kind of item for group {group}.\nfunction Module{index}.make{function}(id: number, name: string): Item{index}\n\tlocal weight = Util.clamp(id * {function}.5, 0, 100)\n\tlocal tags: {{ string }} = {{}}\n\tfor step = 1, {function} + 2 do\n\t\ttable.insert(tags, name .. tostring(step))\n\tend\n\treturn {{ id = id, name = name, weight = weight, tags = tags }}\nend\n\n"
        ));
    }
    if index > 0 {
        source.push_str(&format!(
            "function Module{index}.chain(id: number): number\n\treturn Previous.make0(id, \"chain\").weight + Util.clamp(id, 1, 9)\nend\n\n"
        ));
    }
    source.push_str(&format!("return Module{index}\n"));
    source
}

fn script_source(kind: &str, index: usize, groups: usize, modules: usize) -> String {
    let group = index % groups;
    let module = (index * 7) % modules;
    let mut source = format!(
        "local Util = require(game.Shared.Util)\nlocal Module = require(game.Shared.Modules.Group{group}.Module{module})\n\n-- The {kind} side of feature {index}.\nlocal state = {{ count = 0, total = 0 }}\n\n"
    );
    for function in 0..8 {
        source.push_str(&format!(
            "local function step{function}(delta: number)\n\tlocal item = Module.make{}(state.count, \"{kind}{index}\")\n\tstate.count += 1\n\tstate.total = Util.clamp(state.total + item.weight * delta, 0, 1e6)\n\treturn state.total\nend\n\n",
            function % 12
        ));
    }
    source.push_str(
        "for tick = 1, 3 do\n\tstep0(tick)\n\tstep7(tick)\nend\nprint(\"ready\", state.total)\n",
    );
    source
}

fn giant_source(lines: usize) -> String {
    let mut source =
        String::from("--!strict\nlocal Util = require(game.Shared.Util)\nlocal Giant = {}\n\n");
    let mut index = 0;
    while source.lines().count() < lines {
        source.push_str(&format!(
            "function Giant.f{index}(a: number, b: number): number\n\tlocal sum = Util.clamp(a + b * {index}, 0, 1e9)\n\tif sum > {index} then\n\t\treturn sum - {index}\n\tend\n\treturn sum\nend\n\n"
        ));
        index += 1;
    }
    source.push_str("return Giant\n");
    source
}

const UTIL: &str = "--!strict\nlocal Util = {}\n\n--- Keeps `value` between `low` and `high`.\nfunction Util.clamp(value: number, low: number, high: number): number\n\tif value < low then\n\t\treturn low\n\tend\n\tif value > high then\n\t\treturn high\n\tend\n\treturn value\nend\n\nreturn Util\n";

fn populate(
    arena: &mut InstanceArena,
    root: InstanceId,
    buildings: usize,
    parts_per_building: usize,
    props: usize,
    scripts: bool,
) -> anyhow::Result<()> {
    let world = arena
        .find_first_child_of_class(root, ClassId::World, false)
        .expect("a World");
    let city = add(
        arena,
        world,
        ClassId::Folder,
        "City".into(),
        InstanceComponent::None,
    )?;
    let side = (buildings as f64).sqrt().ceil() as usize;
    for building in 0..buildings {
        let origin = glam::Vec3::new(
            (building % side) as f32 * 60.0,
            0.0,
            (building / side) as f32 * 60.0,
        );
        let model = add(
            arena,
            city,
            ClassId::Object,
            format!("Building{building}"),
            InstanceComponent::Object(ObjectComponent::default()),
        )?;
        let mut floor = model;
        for part in 0..parts_per_building {
            if part % 100 == 0 {
                floor = add(
                    arena,
                    model,
                    ClassId::Object,
                    format!("Floor{}", part / 100),
                    InstanceComponent::Object(ObjectComponent::default()),
                )?;
            }
            let id = add(
                arena,
                floor,
                ClassId::Object,
                format!("Brick{part}"),
                block(
                    origin
                        + glam::Vec3::new(
                            (part % 10) as f32 * 4.5,
                            (part / 100) as f32 * 4.0 + 2.0,
                            ((part / 10) % 10) as f32 * 4.5,
                        ),
                    glam::Vec3::new(4.0, 1.0, 4.0),
                    color(building * 13 + part / 100),
                ),
            )?;
            if part % 100 == 55 {
                add(
                    arena,
                    id,
                    ClassId::PointLight,
                    "Lamp".into(),
                    InstanceComponent::Light(LightComponent {
                        shadows: false,
                        ..Default::default()
                    }),
                )?;
            }
        }
    }
    let loose = add(
        arena,
        world,
        ClassId::Folder,
        "Props".into(),
        InstanceComponent::None,
    )?;
    let offset = side as f32 * 60.0 + 40.0;
    for prop in 0..props {
        add(
            arena,
            loose,
            ClassId::Object,
            format!("Prop{prop}"),
            block(
                glam::Vec3::new(
                    offset + (prop % 150) as f32 * 3.0,
                    1.0 + (prop % 7) as f32 * 0.5,
                    (prop / 150) as f32 * 3.0,
                ),
                glam::Vec3::new(1.0 + (prop % 3) as f32, 1.0, 1.0 + (prop % 5) as f32 * 0.5),
                color(prop),
            ),
        )?;
    }
    let mut deep = world;
    for level in 0..60 {
        deep = add(
            arena,
            deep,
            ClassId::Folder,
            format!("Level{level}"),
            InstanceComponent::None,
        )?;
    }
    for leaf in 0..10 {
        add(
            arena,
            deep,
            ClassId::Object,
            format!("Leaf{leaf}"),
            block(
                glam::Vec3::new(-40.0 - leaf as f32 * 3.0, 1.0, -40.0),
                glam::Vec3::splat(2.0),
                color(leaf),
            ),
        )?;
    }
    if !scripts {
        return Ok(());
    }
    let shared = arena
        .find_first_child_of_class(root, ClassId::Shared, false)
        .expect("Shared");
    let server = arena
        .find_first_child_of_class(root, ClassId::Server, false)
        .expect("Server");
    let client = arena
        .find_first_child_of_class(root, ClassId::Client, false)
        .expect("Client");
    add(
        arena,
        shared,
        ClassId::ModuleScript,
        "Util".into(),
        script(UTIL.into()),
    )?;
    add(
        arena,
        shared,
        ClassId::ModuleScript,
        "Giant".into(),
        script(giant_source(number("HUGE_GIANT_LINES", 20_000))),
    )?;
    let groups = scaled(20);
    let per_group = 60;
    let modules = add(
        arena,
        shared,
        ClassId::Folder,
        "Modules".into(),
        InstanceComponent::None,
    )?;
    for group in 0..groups {
        let folder = add(
            arena,
            modules,
            ClassId::Folder,
            format!("Group{group}"),
            InstanceComponent::None,
        )?;
        for index in 0..per_group {
            add(
                arena,
                folder,
                ClassId::ModuleScript,
                format!("Module{index}"),
                script(module_source(group, index)),
            )?;
        }
    }
    for (service, kind, count) in [
        (server, "server", scaled(500)),
        (client, "client", scaled(300)),
    ] {
        let mut folder = service;
        for index in 0..count {
            if index % 50 == 0 {
                folder = add(
                    arena,
                    service,
                    ClassId::Folder,
                    format!("Features{}", index / 50),
                    InstanceComponent::None,
                )?;
            }
            add(
                arena,
                folder,
                ClassId::Script,
                format!("Feature{index}"),
                script(script_source(kind, index, groups, per_group)),
            )?;
        }
    }
    Ok(())
}

fn synthetic_png(path: &Path, side: u32, seed: u32) {
    let image = image::RgbaImage::from_fn(side, side, |x, y| {
        let v = (x.wrapping_mul(31) ^ y.wrapping_mul(17) ^ seed.wrapping_mul(97)) as u8;
        image::Rgba([v, v.wrapping_add(seed as u8), 255 - v, 255])
    });
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image.save(path).unwrap();
}

fn copy_mesh_model(root: &Path) -> bool {
    let Some(source) = std::env::var_os("HUGE_MESH_PROJECT") else {
        return false;
    };
    let source = Path::new(&source);
    let model = source.join("scenes/main/Full_set_mia.json");
    if !model.exists() || number("HUGE_MESH_COPIES", 6) == 0 {
        return false;
    }
    std::fs::copy(&model, root.join("scenes/main/Full_set_mia.json")).unwrap();
    copy_tree(&source.join("blobs"), &root.join("blobs"));
    true
}

fn copy_tree(from: &Path, to: &Path) {
    let mut files = Vec::new();
    collect(from, to, &mut files);
    parallel(files.len(), |index| {
        let (from, to) = &files[index];
        std::fs::copy(from, to).unwrap();
    });
}

fn parallel(count: usize, work: impl Fn(usize) + Sync) {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if index >= count {
                        break;
                    }
                    work(index);
                }
            });
        }
    });
}

fn collect(from: &Path, to: &Path, files: &mut Vec<(PathBuf, PathBuf)>) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let path = entry.path();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            collect(&path, &target, files);
        } else {
            files.push((path, target));
        }
    }
}

fn generate(root: &Path) {
    let started = Instant::now();
    let _ = std::fs::remove_dir_all(root);
    let mut project = StudioProject::create(root, "Huge").unwrap();
    let document_root = project.document().root();
    project
        .document_mut()
        .edit("Populate", |arena| {
            populate(arena, document_root, scaled(250), 400, scaled(20_000), true)
        })
        .unwrap();
    project.save().unwrap();
    eprintln!(
        "HUGE generated the start place: {} instances in {:.1} s",
        project.document().arena().len(),
        started.elapsed().as_secs_f64()
    );
    drop(project);

    if copy_mesh_model(root) {
        let mut project = StudioProject::open(root).unwrap();
        let model = {
            let arena = project.document().arena();
            arena
                .iter()
                .find(|node| node.name == "Full_set_mia")
                .map(|node| node.id)
        };
        if let Some(model) = model {
            for copy in 1..number("HUGE_MESH_COPIES", 6) {
                let id = project.document_mut().duplicate(model).unwrap();
                let at = project
                    .document()
                    .arena()
                    .world_pose(id)
                    .map_or(glam::Vec3::ZERO, |pose| pose.position);
                project
                    .document_mut()
                    .transform(
                        crate::document::TransformProperty::Position,
                        &[(id, [at.x + copy as f32 * 12.0, at.y, at.z])],
                    )
                    .unwrap();
            }
        }
        project.save().unwrap();
    }

    let library = library::root_of(root);
    let images = scaled(4000);
    parallel(images, |index| {
        let folder = if index % 2 == 0 {
            "everything".to_owned()
        } else {
            format!("set{:02}", index % 40)
        };
        let side = if index % 500 == 7 {
            2048
        } else {
            [32, 64, 128, 256][index % 4]
        };
        synthetic_png(
            &library.join(format!("images/{folder}/Image{index:05}.png")),
            side,
            index as u32,
        );
    });
    let maps = root.join(".maps");
    synthetic_png(&maps.join("color.png"), 256, 7);
    synthetic_png(&maps.join("normal.png"), 256, 9);
    let color = library::prepare_map(&maps.join("color.png")).unwrap();
    let normal = library::prepare_map(&maps.join("normal.png")).unwrap();
    for index in 0..60 {
        library::import_material(
            &library,
            &library::MaterialRequest {
                name: format!("Material{index:03}"),
                folder: vec!["materials".into(), format!("family{}", index % 10)],
                base: "Brick".into(),
                maps: std::collections::BTreeMap::from([
                    ("color".to_owned(), color.clone()),
                    ("normal".to_owned(), normal.clone()),
                ]),
                tuning: Default::default(),
            },
            library::Conflict::KeepBoth,
        )
        .unwrap();
    }
    let _ = std::fs::remove_dir_all(&maps);

    for place in 0..scaled(10) {
        let key = format!("zone-{place}");
        crate::create_game_scene(
            root,
            &crate::SceneSpec {
                key: key.clone(),
                name: format!("Zone {place}"),
                summary: String::new(),
                tags: vec!["zone".into()],
            },
        )
        .unwrap();
        let mut project = StudioProject::open_scene(root, &key).unwrap();
        let document_root = project.document().root();
        project
            .document_mut()
            .edit("Populate", |arena| {
                populate(arena, document_root, 10, 300, 1000, false)
            })
            .unwrap();
        project.save().unwrap();
    }
    std::fs::write(root.join(".complete"), format!("{VERSION}")).unwrap();
    eprintln!(
        "HUGE generated {} in {:.1} s",
        root.display(),
        started.elapsed().as_secs_f64()
    );
}

fn huge_copy() -> (PathBuf, PathBuf) {
    let root = bench_root();
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join(format!(
        "huge-v{VERSION}-s{}-m{}",
        scale(),
        number("HUGE_MESH_COPIES", 6)
    ));
    if !source.join(".complete").exists() {
        generate(&source);
    }
    let copy = root.join(format!("run-{}", asterune_platform::process_id()));
    let _ = std::fs::remove_dir_all(&copy);
    let started = Instant::now();
    copy_tree(&source, &copy);
    eprintln!("HUGE copied in {:.1} s", started.elapsed().as_secs_f64());
    (source, copy)
}

#[test]
#[ignore = "manual: makes the huge project"]
fn huge_generate() {
    let (_, copy) = huge_copy();
    let _ = std::fs::remove_dir_all(copy);
}

struct Bench {
    report: Report,
    astra: AstraProfile,
    only: Option<Vec<String>>,
    out: Option<PathBuf>,
}

impl Bench {
    fn wants(&self, section: &str) -> bool {
        self.only
            .as_ref()
            .is_none_or(|only| only.iter().any(|name| name == section))
    }

    fn one(&mut self, name: &str, value: f64) {
        self.report.one(name, value);
    }

    fn many(&mut self, name: &str, samples: Vec<f64>) {
        self.report.many(name, samples);
    }

    fn memory(&mut self, at: &str) {
        let line = format!("LARGE_PLACE memory.{at} mb={:.0}", rss_mb());
        eprintln!("{line}");
        self.report.lines.push(line);
    }

    fn write(&self) {
        if let Some(out) = &self.out {
            std::fs::write(out, self.report.lines.join("\n") + "\n").unwrap();
        }
    }
}

fn act(probe: &mut ShellProbe, run: impl FnOnce(&mut ShellProbe)) -> f64 {
    let start = Instant::now();
    run(probe);
    probe.step(1);
    probe.submit_frame().unwrap();
    probe.step(1);
    probe.submit_frame().unwrap();
    ms(start)
}

fn after(probe: &mut ShellProbe, frames: usize) -> f64 {
    (0..frames).map(|_| frame(probe)).fold(0.0, f64::max)
}

fn frames(probe: &mut ShellProbe, count: usize) -> Vec<f64> {
    (0..count).map(|_| frame(probe)).collect()
}

fn command(host: &StudioHost, name: &str, mut payload: Value) -> Value {
    payload["command"] = json!(name);
    host.invoke("document.command", &json!({ "command": payload }))
        .unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn select(host: &StudioHost, ids: &[u64]) {
    host.invoke("document.select", &json!({ "ids": ids }))
        .unwrap();
}

fn named(host: &StudioHost, name: &str) -> Option<u64> {
    let project = host.project.borrow();
    project
        .document()
        .arena()
        .iter()
        .find(|node| node.name == name)
        .map(|node| node.id)
}

fn parts(host: &StudioHost) -> Vec<u64> {
    host.project
        .borrow()
        .document()
        .arena()
        .iter()
        .filter(|node| matches!(&node.component, InstanceComponent::Object(object) if object.geometry.is_some()))
        .map(|node| node.id)
        .collect()
}

fn wait_loaded(host: &StudioHost, probe: &mut ShellProbe) {
    let started = Instant::now();
    while host.loading.borrow().is_some() {
        assert!(
            started.elapsed() < Duration::from_secs(300),
            "the place loads"
        );
        host.pump_load();
        probe.step(1);
        probe.submit_frame().unwrap();
    }
}

#[test]
#[ignore = "manual huge-project benchmark"]
fn huge_bench() {
    let mut bench = Bench {
        report: Report::default(),
        astra: AstraProfile::new(),
        only: std::env::var("HUGE_ONLY")
            .ok()
            .map(|only| only.split(',').map(str::to_owned).collect()),
        out: std::env::var_os("HUGE_OUT").map(PathBuf::from),
    };
    let (_, root) = huge_copy();
    bench.memory("start");

    let start = Instant::now();
    let project = StudioProject::open(&root).unwrap();
    bench.one("open.project", ms(start));
    let instances = project.document().arena().len();
    eprintln!("LARGE_PLACE instances={instances}");
    bench.memory("opened");
    let _process = asterune_engine::GpuLease::acquire();
    let start = Instant::now();
    let host = StudioHost::new(project);
    bench.one("open.host", ms(start));
    let start = Instant::now();
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 1, true).unwrap();
    bench.one("mount.first_frame", ms(start));
    let mount = frames(&mut probe, 60);
    bench.many("mount.next_60", mount);
    let settle = frames(&mut probe, 240);
    bench.many("mount.settle_240", settle);
    bench.memory("mounted");

    if bench.wants("idle") {
        bench.astra.begin();
        let idle = frames(&mut probe, 120);
        bench.many("idle.default_view", idle);
        bench.astra.end("idle.default_view");
    }

    let all_parts = parts(&host);
    eprintln!("LARGE_PLACE parts={}", all_parts.len());

    if bench.wants("explorer") {
        let world = children(&host, None)
            .into_iter()
            .find(|row| row["class"] == "World")
            .and_then(|row| row["id"].as_u64())
            .unwrap();
        let expand = |probe: &mut ShellProbe, bench: &mut Bench, label: &str, id: u64| {
            let name = format!("Twisty_{id}");
            if !probe.holds(&name) {
                eprintln!("LARGE_PLACE {label}: no twisty for {id}");
                return false;
            }
            bench.astra.begin();
            let elapsed = act(probe, |probe| {
                probe.press(&name, 0);
            });
            bench.one(label, elapsed);
            let settle = after(probe, 20);
            bench.one(&format!("{label}.after"), settle);
            bench.astra.end(label);
            true
        };
        expand(&mut probe, &mut bench, "explorer.expand_world", world);
        if let Some(scene) = children(&host, Some(world))
            .into_iter()
            .max_by_key(|row| row["children"].as_u64().unwrap_or(0))
            .and_then(|row| row["id"].as_u64())
        {
            expand(&mut probe, &mut bench, "explorer.expand_scene", scene);
        }
        if let Some(props) = named(&host, "Props") {
            expand(&mut probe, &mut bench, "explorer.expand_props_20k", props);
            let at = centre(&probe, "TreeView");
            bench.astra.begin();
            let scroll: Vec<f64> = (0..90)
                .map(|index| {
                    let start = Instant::now();
                    probe.scroll_at(at, if index < 60 { -10.0 } else { 10.0 }, 1);
                    probe.submit_frame().unwrap();
                    ms(start)
                })
                .collect();
            bench.many("explorer.scroll_props", scroll);
            bench.astra.end("explorer.scroll_props");
            let idle = frames(&mut probe, 60);
            bench.many("explorer.idle_props_open", idle);
            let rows = probe.names_with_prefix("Row_").len();
            eprintln!("LARGE_PLACE explorer mounted rows={rows}");
            if let Some(far) = named(&host, &format!("Prop{}", scaled(20_000) * 9 / 10)) {
                bench.astra.begin();
                let elapsed = act(&mut probe, |_| select(&host, &[far]));
                bench.one("explorer.reveal_far_prop", elapsed);
                bench.astra.end("explorer.reveal_far_prop");
            }
            expand(&mut probe, &mut bench, "explorer.collapse_props_20k", props);
        }
        if let Some(city) = named(&host, "City") {
            if !probe.holds(&format!("Twisty_{city}")) {
                let at = centre(&probe, "TreeView");
                for _ in 0..40 {
                    probe.scroll_at(at, 50.0, 0);
                }
                frames(&mut probe, 4);
            }
            expand(&mut probe, &mut bench, "explorer.expand_city", city);
        }
        if let Some(leaf) = named(&host, "Leaf3") {
            bench.astra.begin();
            let elapsed = act(&mut probe, |_| select(&host, &[leaf]));
            bench.one("explorer.reveal_deep_leaf", elapsed);
            let settle = after(&mut probe, 20);
            bench.one("explorer.reveal_deep_leaf.after", settle);
            bench.astra.end("explorer.reveal_deep_leaf");
        }
        let idle = frames(&mut probe, 60);
        bench.many("explorer.idle_expanded", idle);
        let visible: Vec<String> = probe
            .names_with_prefix("Row_")
            .into_iter()
            .take(20)
            .collect();
        bench.astra.begin();
        let clicks: Vec<f64> = visible
            .iter()
            .map(|row| {
                act(&mut probe, |probe| {
                    probe.press(row, 0);
                })
            })
            .collect();
        bench.many("explorer.row_click", clicks);
        bench.astra.end("explorer.row_click");
        select(&host, &[]);
        frames(&mut probe, 10);
    }

    if bench.wants("viewport") {
        let (low, high) = {
            let project = host.project.borrow();
            let arena = project.document().arena();
            let mut low = glam::Vec3::splat(f32::MAX);
            let mut high = glam::Vec3::splat(f32::MIN);
            for (id, _) in arena.world_objects() {
                if let Some(pose) = arena.world_pose(id) {
                    low = low.min(pose.position);
                    high = high.max(pose.position);
                }
            }
            (low, high)
        };
        let centre = (low + high) / 2.0;
        let reach = (high - low).length().max(20.0);
        let eye = centre + glam::Vec3::new(0.35, 0.45, 0.5).normalize() * reach * 0.7;
        let elapsed = act(&mut probe, |probe| {
            probe
                .viewport(
                    "lookAt",
                    json!({ "eye": eye.to_array(), "focus": centre.to_array(), "now": true }),
                )
                .unwrap();
        });
        bench.one("viewport.look_at_all", elapsed);
        let settle = after(&mut probe, 60);
        bench.one("viewport.look_at_all.after", settle);
        bench.astra.begin();
        let idle = frames(&mut probe, 120);
        bench.many("viewport.idle_all_in_view", idle);
        bench.astra.end("viewport.idle_all_in_view");
        bench.astra.begin();
        let orbit: Vec<f64> = (0..120)
            .map(|_| {
                let start = Instant::now();
                probe
                    .viewport("orbit", json!({ "x": 4.0, "y": 0.0 }))
                    .unwrap();
                probe.step(1);
                probe.submit_frame().unwrap();
                ms(start)
            })
            .collect();
        bench.many("viewport.orbit", orbit);
        bench.astra.end("viewport.orbit");
        if let Some(hole) = probe.rect("EngineViewport") {
            bench.astra.begin();
            let clicks: Vec<f64> = (0..20)
                .map(|index| {
                    let x = hole[0] + hole[2] * (0.2 + 0.6 * ((index * 7) % 20) as f32 / 20.0);
                    let y = hole[1] + hole[3] * (0.3 + 0.4 * ((index * 3) % 20) as f32 / 20.0);
                    act(&mut probe, |probe| probe.click_scene(x, y, 0))
                })
                .collect();
            bench.many("viewport.click_pick", clicks);
            bench.astra.end("viewport.click_pick");
        }
        select(&host, &[]);
        frames(&mut probe, 10);
    }

    if bench.wants("selection") {
        bench.astra.begin();
        let picks: Vec<f64> = (0..20)
            .map(|index| {
                let id = all_parts[(index * 7919) % all_parts.len()];
                act(&mut probe, |_| select(&host, &[id]))
            })
            .collect();
        bench.many("select.one", picks);
        bench.astra.end("select.one");
        let held = frames(&mut probe, 30);
        bench.many("select.idle_one", held);
        for count in [1000usize, 10_000, all_parts.len()] {
            let ids: Vec<u64> = all_parts.iter().copied().take(count).collect();
            let label = if count == all_parts.len() {
                "all".to_owned()
            } else {
                count.to_string()
            };
            bench.astra.begin();
            let elapsed = act(&mut probe, |_| select(&host, &ids));
            bench.one(&format!("select.many n={label}"), elapsed);
            bench.astra.end(&format!("select.many n={label}"));
            let held = frames(&mut probe, 20);
            bench.many(&format!("select.idle n={label}"), held);
        }
        bench.astra.begin();
        let elapsed = act(&mut probe, |_| select(&host, &[]));
        bench.one("select.clear_all", elapsed);
        bench.astra.end("select.clear_all");
        select(&host, &[]);
        frames(&mut probe, 10);
    }

    if bench.wants("edits") {
        let target = all_parts[all_parts.len() / 2];
        select(&host, &[target]);
        frames(&mut probe, 4);
        bench.astra.begin();
        let edits: Vec<f64> = (0..20)
            .map(|index| {
                act(&mut probe, |_| {
                    command(
                        &host,
                        "setProperty",
                        json!({ "id": target, "name": "Renderable.Transparency", "value": 0.01 + index as f64 * 0.01 }),
                    );
                })
            })
            .collect();
        bench.many("edit.property", edits);
        bench.astra.end("edit.property");
        host.invoke("document.beginTransform", &json!({ "label": "Move" }))
            .unwrap();
        bench.astra.begin();
        let drags: Vec<f64> = (0..60)
            .map(|index| {
                act(&mut probe, |_| {
                    command(
                        &host,
                        "transform",
                        json!({ "name": "Position", "edits": [{ "id": target, "value": [index as f64 * 0.1, 10.0, 0.0] }] }),
                    );
                })
            })
            .collect();
        bench.many("edit.gizmo_drag", drags);
        bench.astra.end("edit.gizmo_drag");
        let _ = host.invoke("document.endTransform", &json!({}));
        bench.astra.begin();
        let mut inserts = Vec::new();
        let mut undos = Vec::new();
        for _ in 0..8 {
            inserts.push(act(&mut probe, |_| {
                command(&host, "insert", json!({ "class": "Object" }));
            }));
            undos.push(act(&mut probe, |_| {
                command(&host, "undo", json!({}));
            }));
        }
        bench.many("edit.insert", inserts);
        bench.many("edit.insert_undo", undos);
        bench.astra.end("edit.insert");
        let building = named(&host, "Building7").unwrap();
        let heavy =
            |bench: &mut Bench, probe: &mut ShellProbe, label: &str, run: &mut dyn FnMut()| {
                bench.astra.begin();
                let elapsed = act(probe, |_| run());
                bench.one(label, elapsed);
                let settle = after(probe, 30);
                bench.one(&format!("{label}.after"), settle);
                bench.astra.end(label);
            };
        select(&host, &[building]);
        frames(&mut probe, 4);
        heavy(
            &mut bench,
            &mut probe,
            "edit.duplicate_building",
            &mut || {
                command(&host, "duplicate", json!({}));
            },
        );
        heavy(&mut bench, &mut probe, "edit.duplicate_undo", &mut || {
            command(&host, "undo", json!({}));
        });
        select(&host, &[building]);
        heavy(&mut bench, &mut probe, "edit.copy_building", &mut || {
            command(&host, "copy", json!({}));
        });
        heavy(&mut bench, &mut probe, "edit.paste_building", &mut || {
            command(&host, "paste", json!({}));
        });
        heavy(&mut bench, &mut probe, "edit.paste_undo", &mut || {
            command(&host, "undo", json!({}));
        });
        heavy(&mut bench, &mut probe, "edit.rename_building", &mut || {
            command(
                &host,
                "rename",
                json!({ "id": building, "name": "Renamed" }),
            );
        });
        heavy(&mut bench, &mut probe, "edit.delete_building", &mut || {
            select(&host, &[building]);
            command(&host, "delete", json!({}));
        });
        heavy(&mut bench, &mut probe, "edit.delete_undo", &mut || {
            command(&host, "undo", json!({}));
        });
        if let Some(city) = named(&host, "City") {
            heavy(&mut bench, &mut probe, "edit.delete_city", &mut || {
                select(&host, &[city]);
                command(&host, "delete", json!({}));
            });
            heavy(&mut bench, &mut probe, "edit.delete_city_undo", &mut || {
                command(&host, "undo", json!({}));
            });
        }
        let thousand: Vec<u64> = all_parts.iter().copied().step_by(7).take(1000).collect();
        select(&host, &thousand);
        frames(&mut probe, 6);
        heavy(&mut bench, &mut probe, "edit.property_on_1000", &mut || {
            command(
                &host,
                "setSelectionProperty",
                json!({ "name": "Renderable.Transparency", "value": 0.25 }),
            );
        });
        heavy(
            &mut bench,
            &mut probe,
            "edit.property_on_1000_undo",
            &mut || {
                command(&host, "undo", json!({}));
            },
        );
        select(&host, &[]);
        frames(&mut probe, 10);
    }

    if bench.wants("search") && probe.holds("SearchField") {
        bench.astra.begin();
        let typing: Vec<f64> = ["P", "Pr", "Pro", "Prop", "Prop1", "Prop12"]
            .iter()
            .map(|text| {
                let elapsed = act(&mut probe, |probe| {
                    probe.set_text("SearchField", text, 0);
                });
                frames(&mut probe, 6);
                elapsed
            })
            .collect();
        bench.many("search.type", typing);
        bench.astra.end("search.type");
        let start = Instant::now();
        probe.submit("SearchField", "", 1);
        probe.submit_frame().unwrap();
        bench.one("search.clear", ms(start));
        let started = Instant::now();
        host.invoke("document.search", &json!({ "query": "Brick5" }))
            .unwrap();
        bench.one("search.host_query", ms(started));
    }

    if bench.wants("scripts") {
        let giant = named(&host, "Giant").unwrap();
        let util = named(&host, "Util").unwrap();
        let start = Instant::now();
        host.invoke(
            "document.findInScripts",
            &json!({ "query": "clamp", "limit": 500 }),
        )
        .unwrap();
        bench.one("scripts.find_in_scripts", ms(start));
        let start = Instant::now();
        let problems = host.invoke("lang.problems", &json!({})).unwrap();
        bench.one("scripts.problems_all", ms(start));
        eprintln!(
            "LARGE_PLACE problems pending={}",
            problems.get("pending").cloned().unwrap_or_default()
        );
        let start = Instant::now();
        host.invoke("lang.problems", &json!({})).unwrap();
        bench.one("scripts.problems_again", ms(start));
        let start = Instant::now();
        let found = host
            .invoke(
                "lang.references",
                &json!({ "id": util, "line": 5, "column": 15 }),
            )
            .unwrap();
        bench.one("scripts.references_util_clamp", ms(start));
        eprintln!(
            "LARGE_PLACE references found={}",
            found.to_string().matches("\"line\"").count()
        );
        let start = Instant::now();
        host.invoke("lang.diagnostics", &json!({ "id": giant }))
            .unwrap();
        bench.one("scripts.diagnostics_giant", ms(start));

        select(&host, &[giant]);
        frames(&mut probe, 4);
        bench.astra.begin();
        let start = Instant::now();
        probe.key("Enter", false, false, 0);
        probe.step(1);
        probe.submit_frame().unwrap();
        bench.one("scripts.open_giant", ms(start));
        let settle = after(&mut probe, 60);
        bench.one("scripts.open_giant.after", settle);
        bench.astra.end("scripts.open_giant");
        if probe.holds("EditorLines") {
            let lines = probe.rect("EditorLines").unwrap();
            probe.mouse_down((lines[0] + 200.0, lines[1] + 60.0), 1);
            probe.mouse_up(2);
            std::thread::sleep(Duration::from_millis(450));
            bench.astra.begin();
            let mut keys = Vec::new();
            let mut between = Vec::new();
            for character in "local typed = Giant.f12(1, 2) + Util.clamp(3, 0, 9)\n".chars() {
                let start = Instant::now();
                probe.type_text(&character.to_string(), 0);
                probe.step(1);
                probe.submit_frame().unwrap();
                keys.push(ms(start));
                between.extend(frames(&mut probe, 2));
            }
            bench.many("scripts.keystroke_giant", keys);
            bench.many("scripts.between_keys_giant", between);
            bench.astra.end("scripts.keystroke_giant");
            let start = Instant::now();
            host.invoke(
                "lang.complete",
                &json!({ "id": giant, "line": 8, "column": 20 }),
            )
            .unwrap();
            bench.one("scripts.complete_giant", ms(start));
            let wheel: Vec<f64> = (0..60)
                .map(|index| {
                    let start = Instant::now();
                    probe.scroll_at(
                        (lines[0] + 300.0, lines[1] + 200.0),
                        if index < 40 { -15.0 } else { 15.0 },
                        1,
                    );
                    probe.submit_frame().unwrap();
                    ms(start)
                })
                .collect();
            bench.many("scripts.scroll_giant", wheel);
        } else {
            eprintln!("LARGE_PLACE the editor did not open");
        }
        let idle = frames(&mut probe, 60);
        bench.many("scripts.idle_editor_open", idle);
        let elapsed = act(&mut probe, |probe| {
            probe.key("Escape", false, false, 0);
        });
        bench.one("scripts.escape", elapsed);
        select(&host, &[]);
        frames(&mut probe, 10);
    }

    if bench.wants("assets") {
        let start = Instant::now();
        host.invoke("assets.list", &Value::Null).unwrap();
        bench.one("assets.list_host", ms(start));
        bench.astra.begin();
        let start = Instant::now();
        let opened = probe.press("Tab_Assets", 0);
        probe.step(1);
        probe.submit_frame().unwrap();
        bench.one("assets.open_tab", ms(start));
        let settle = frames(&mut probe, 60);
        bench.many("assets.after_open", settle);
        bench.astra.end("assets.open_tab");
        if opened {
            for folder in [
                "AssetFolder_images",
                "AssetFolder_images/everything",
                "AssetFolder_images/set07",
                "AssetFolder_materials",
                "AssetFolder_materials/family3",
            ] {
                if !probe.holds(folder) {
                    eprintln!("LARGE_PLACE no {folder}");
                    continue;
                }
                bench.astra.begin();
                let elapsed = act(&mut probe, |probe| {
                    probe.press(folder, 0);
                });
                bench.one(&format!("assets.folder {folder}"), elapsed);
                let settle = frames(&mut probe, 60);
                bench.many(&format!("assets.folder_frames {folder}"), settle);
                bench.astra.end(&format!("assets.folder {folder}"));
                if let Some(grid) = probe.rect("LibraryGrid") {
                    bench.astra.begin();
                    let at = (grid[0] + grid[2] / 2.0, grid[1] + grid[3] / 2.0);
                    let scroll: Vec<f64> = (0..60)
                        .map(|index| {
                            let start = Instant::now();
                            probe.scroll_at(at, if index < 40 { -6.0 } else { 6.0 }, 1);
                            probe.submit_frame().unwrap();
                            ms(start)
                        })
                        .collect();
                    bench.many(&format!("assets.scroll {folder}"), scroll);
                    bench.astra.end(&format!("assets.scroll {folder}"));
                }
            }
            let idle = frames(&mut probe, 60);
            bench.many("assets.idle", idle);
        }
    }

    if bench.wants("places") {
        let start = Instant::now();
        host.invoke("project.scenes", &Value::Null).unwrap();
        bench.one("scenes.list", ms(start));
        bench.astra.begin();
        let start = Instant::now();
        host.invoke("project.openScene", &json!({ "key": "zone-3" }))
            .unwrap();
        probe.step(1);
        probe.submit_frame().unwrap();
        bench.one("places.switch_away.frame", ms(start));
        let mut worst = 0.0f64;
        let started = Instant::now();
        while host.loading.borrow().is_some() {
            assert!(
                started.elapsed() < Duration::from_secs(300),
                "the place loads"
            );
            let at = Instant::now();
            host.pump_load();
            frame(&mut probe);
            worst = worst.max(ms(at));
        }
        worst = worst.max(after(&mut probe, 10));
        bench.one("places.switch_away.loaded", ms(start));
        bench.one("places.switch_away.worst_frame", worst);
        bench.astra.end("places.switch_away");
        let start = Instant::now();
        host.invoke("project.openScene", &json!({ "key": "main" }))
            .unwrap();
        let mut worst = 0.0f64;
        wait_loaded(&host, &mut probe);
        bench.one("places.switch_back.loaded", ms(start));
        worst = worst.max(after(&mut probe, 30));
        bench.one("places.switch_back.after", worst);
        bench.memory("switched_back");
    }

    if bench.wants("save") {
        let parts = parts(&host);
        let target = parts[parts.len() / 3];
        let elapsed = {
            command(&host, "rename", json!({ "id": target, "name": "Saved1" }));
            frames(&mut probe, 2);
            act(&mut probe, |_| {
                host.invoke("project.save", &Value::Null).unwrap();
            })
        };
        bench.one("save.one_rename", elapsed);
        let elapsed = act(&mut probe, |_| {
            host.invoke("project.save", &Value::Null).unwrap();
        });
        bench.one("save.unchanged", elapsed);
        command(&host, "rename", json!({ "id": target, "name": "Saved2" }));
        frames(&mut probe, 2);
        let elapsed = act(&mut probe, |_| {
            host.invoke("project.saveInBackground", &Value::Null)
                .unwrap();
        });
        bench.one("save.background", elapsed);
        let settle = after(&mut probe, 60);
        bench.one("save.background.after", settle);
        let many: Vec<u64> = parts.iter().copied().step_by(3).take(10_000).collect();
        select(&host, &many);
        command(
            &host,
            "setSelectionProperty",
            json!({ "name": "Renderable.Transparency", "value": 0.5 }),
        );
        select(&host, &[]);
        frames(&mut probe, 4);
        let elapsed = act(&mut probe, |_| {
            host.invoke("project.save", &Value::Null).unwrap();
        });
        bench.one("save.10k_changed", elapsed);
    }

    bench.memory("end");
    for log in probe.logs.iter().take(20) {
        eprintln!("LARGE_PLACE log {log}");
    }
    bench.write();
    drop(probe);
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "manual huge-project benchmark"]
fn huge_loop() {
    let what = std::env::var("HUGE_LOOP").unwrap_or_else(|_| "idle".into());
    let (_, root) = huge_copy();
    let project = StudioProject::open(&root).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 1, true).unwrap();
    frames(&mut probe, 120);
    let all_parts = parts(&host);
    let target = all_parts[all_parts.len() / 2];
    let building = named(&host, "Building7").unwrap();
    match what.as_str() {
        "drag" | "property" => select(&host, &[target]),
        "duplicate" | "copy" | "delete" => select(&host, &[building]),
        "selected" => select(&host, &all_parts),
        "multiprop" => {
            let thousand: Vec<u64> = all_parts.iter().copied().step_by(7).take(1000).collect();
            select(&host, &thousand);
        }
        "expand" => {
            let world = children(&host, None)
                .into_iter()
                .find(|row| row["class"] == "World")
                .and_then(|row| row["id"].as_u64())
                .unwrap();
            probe.press(&format!("Twisty_{world}"), 0);
            frames(&mut probe, 4);
            let scene = children(&host, Some(world))
                .into_iter()
                .max_by_key(|row| row["children"].as_u64().unwrap_or(0))
                .and_then(|row| row["id"].as_u64())
                .unwrap();
            probe.press(&format!("Twisty_{scene}"), 0);
            frames(&mut probe, 4);
        }
        "typing" => {
            select(&host, &[named(&host, "Giant").unwrap()]);
            frames(&mut probe, 4);
            probe.key("Enter", false, false, 30);
            let lines = probe.rect("EditorLines").expect("the editor opened");
            probe.mouse_down((lines[0] + 200.0, lines[1] + 60.0), 1);
            probe.mouse_up(2);
            std::thread::sleep(Duration::from_millis(450));
        }
        "folder" | "foldercold" => {
            probe.press("Tab_Assets", 30);
        }
        _ => {}
    }
    if what == "drag" {
        host.invoke("document.beginTransform", &json!({ "label": "Move" }))
            .unwrap();
    }
    frames(&mut probe, 30);
    eprintln!("HUGE_LOOP ready {what}");
    let mut astra = AstraProfile::new();
    astra.begin();
    let seconds = number("HUGE_LOOP_SECS", 10) as f64;
    let mut samples = Vec::new();
    let start = Instant::now();
    let mut index = 0usize;
    let text: Vec<char> = "local typed = Giant.f12(1, 2) + Util.clamp(3, 0, 9)\n"
        .chars()
        .collect();
    while start.elapsed().as_secs_f64() < seconds {
        index += 1;
        if what == "foldercold" {
            std::thread::sleep(Duration::from_millis(1100));
        }
        for _ in 0..number("HUGE_LOOP_GAP", 0) {
            frame(&mut probe);
        }
        let at = Instant::now();
        match what.as_str() {
            "idle" => {}
            "expand" => {
                let props = named(&host, "Props").unwrap();
                probe.press(&format!("Twisty_{props}"), 0);
            }
            "switch" => {
                let key = if index % 2 == 1 { "zone-3" } else { "main" };
                host.invoke("project.openScene", &json!({ "key": key }))
                    .unwrap();
                wait_loaded(&host, &mut probe);
            }
            "orbit" => {
                probe
                    .viewport("orbit", json!({ "x": 4.0, "y": 0.0 }))
                    .unwrap();
            }
            "drag" => {
                command(
                    &host,
                    "transform",
                    json!({ "name": "Position", "edits": [{ "id": target, "value": [(index % 50) as f64 * 0.1, 10.0, 0.0] }] }),
                );
            }
            "property" => {
                command(
                    &host,
                    "setProperty",
                    json!({ "id": target, "name": "Renderable.Transparency", "value": 0.01 + (index % 90) as f64 * 0.01 }),
                );
            }
            "pick" => select(&host, &[all_parts[(index * 7919) % all_parts.len()]]),
            "insert" => {
                if index % 2 == 1 {
                    command(&host, "insert", json!({ "class": "Object" }));
                } else {
                    command(&host, "undo", json!({}));
                }
            }
            "duplicate" => {
                if index % 2 == 1 {
                    select(&host, &[building]);
                    command(&host, "duplicate", json!({}));
                } else {
                    command(&host, "undo", json!({}));
                }
            }
            "copy" => {
                command(&host, "copy", json!({}));
            }
            "deletecity" => {
                if index % 2 == 1 {
                    select(&host, &[named(&host, "City").expect("the city")]);
                    command(&host, "delete", json!({}));
                } else {
                    command(&host, "undo", json!({}));
                }
            }
            "selected" => {}
            "selectall" => {
                if index % 2 == 1 {
                    select(&host, &all_parts);
                } else {
                    select(&host, &[]);
                }
            }
            "delete" => {
                if index % 2 == 1 {
                    select(&host, &[building]);
                    command(&host, "delete", json!({}));
                } else {
                    command(&host, "undo", json!({}));
                }
            }
            "multiprop" => {
                command(
                    &host,
                    "setSelectionProperty",
                    json!({ "name": "Renderable.Transparency", "value": 0.01 + (index % 90) as f64 * 0.01 }),
                );
            }
            "save" => {
                command(
                    &host,
                    "rename",
                    json!({ "id": target, "name": format!("Saved{index}") }),
                );
                host.invoke("project.save", &Value::Null).unwrap();
            }
            "folder" | "foldercold" => {
                let folder = if index % 2 == 1 {
                    "AssetFolder_images/set07"
                } else {
                    "AssetFolder_images"
                };
                probe.press(folder, 0);
            }
            "typing" => {
                probe.type_text(&text[index % text.len()].to_string(), 0);
            }
            other => panic!("unknown HUGE_LOOP {other}"),
        }
        timed_frame(&mut probe);
        samples.push(ms(at));
    }
    astra.end(&format!("loop.{what}"));
    let mut report = Report::default();
    report.many(&format!("loop.{what}"), samples);
    drop(probe);
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

#[inline(never)]
fn timed_frame(probe: &mut ShellProbe) {
    probe.step(1);
    probe.submit_frame().unwrap();
}
