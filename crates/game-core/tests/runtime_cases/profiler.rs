use std::time::Instant;

use crate::ScriptHost;
use crate::WorldRef;
use crate::profiler::control::{self, Settings};
use crate::profiler::sampler;
use crate::profiler::stream::{CounterSpec, FrameRecord, Header, ProfileStream, TrackSpec};
use crate::world::World;

static SERIAL: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

fn profiling(astra: bool) -> parking_lot::MutexGuard<'static, ()> {
    let guard = SERIAL.lock();
    control::apply(Settings {
        streaming: true,
        astra,
        scopes: true,
        interval_us: 50,
    });
    sampler::reset();
    guard
}

fn stop() {
    control::apply(Settings::default());
    sampler::reset();
}

fn host() -> ScriptHost {
    ScriptHost::new(WorldRef::new(World::new()), "Test").unwrap()
}

fn path(dictionary: &sampler::Dictionary, node: u32) -> Vec<String> {
    let mut names = Vec::new();
    let mut at = node;
    while at != 0 {
        let [_, parent, function] = dictionary.nodes[at as usize - 1];
        let entry = &dictionary.functions[function as usize - 1];
        names.push(if entry.name.is_empty() {
            format!("<{}>", entry.kind)
        } else {
            entry.name.clone()
        });
        at = parent;
    }
    names.reverse();
    names
}

#[test]
fn profiler_attributes_busy_astra_stack() {
    let _serial = profiling(true);
    let host = host();
    let started = Instant::now();
    host.run(
        r#"
        local function inner(n)
            local total = 0
            for i = 1, n do
                total += math.sqrt(i)
            end
            return total
        end
        local function outer()
            local sum = 0
            for _ = 1, 40 do
                sum += inner(20000)
            end
            return sum
        end
        outer()
        "#,
        "Script.Busy",
    )
    .unwrap();
    let ran = started.elapsed().as_nanos() as u64;
    let frame = sampler::take_frame();
    let dictionary = sampler::take_dictionary();
    stop();

    let ours = |node: u32| {
        let mut at = node;
        let mut root = node;
        while at != 0 {
            root = at;
            at = dictionary.nodes[at as usize - 1][1];
        }
        let function = dictionary.nodes[root as usize - 1][2];
        dictionary.functions[function as usize - 1]
            .source
            .contains("Busy")
    };
    let total: u64 = frame
        .nodes
        .iter()
        .filter(|(node, _, _)| ours(*node))
        .map(|(_, nanos, _)| nanos)
        .sum();
    assert!(total > 0, "nothing was charged: {frame:?}");
    assert!(
        total <= ran + 1_000_000,
        "charged {total} ns for {ran} ns of running"
    );
    let samples: u32 = frame
        .nodes
        .iter()
        .filter(|(node, _, _)| ours(*node))
        .map(|(_, _, count)| count)
        .sum();
    assert!(samples >= 10, "only {samples} samples");

    let mut inner = 0u64;
    for (node, nanos, _) in &frame.nodes {
        let names = path(&dictionary, *node);
        if names.iter().any(|name| name == "inner") {
            assert!(
                names.iter().position(|name| name == "outer")
                    < names.iter().position(|name| name == "inner"),
                "inner sits under outer: {names:?}"
            );
            inner += nanos;
        }
    }
    assert!(
        inner * 2 > total,
        "inner did most of the work but got {inner} of {total} ns"
    );
    let busy = dictionary
        .functions
        .iter()
        .find(|entry| entry.name == "inner")
        .expect("inner was seen");
    assert!(busy.source.contains("Busy"), "{busy:?}");
    assert_eq!(busy.kind, "lua");
    assert!(
        frame
            .lines
            .iter()
            .any(|(function, line, _)| *function == busy.id && (4..=6).contains(line)),
        "the loop's lines are hot: {:?}",
        frame.lines
    );
}

#[test]
fn disabled_profiler_skips_sampling() {
    let _serial = SERIAL.lock();
    stop();
    let host = host();
    host.run(
        "local t = 0 for i = 1, 200000 do t += i end",
        "Script.Quiet",
    )
    .unwrap();
    assert!(sampler::take_frame().is_empty());
    assert!(sampler::take_dictionary().functions.is_empty());
}

#[test]
fn scopes_are_timed_and_nest() {
    let _serial = profiling(false);
    sampler::begin_frame(Instant::now());
    let host = host();
    host.run(
        r#"
        debug.profilebegin("outer work")
        for _ = 1, 3 do
            debug.profilebegin("inner work")
            local t = 0
            for i = 1, 20000 do t += i end
            debug.profileend()
        end
        debug.profileend()
        debug.profileend() -- one too many is ignored
        "#,
        "Script.Scoped",
    )
    .unwrap();
    let frame = sampler::take_frame();
    let dictionary = sampler::take_dictionary();
    stop();
    let label = |name: &str| {
        dictionary
            .labels
            .iter()
            .find(|(_, label)| label == name)
            .map(|(id, _)| *id)
            .unwrap_or_else(|| panic!("{name} was labelled: {:?}", dictionary.labels))
    };
    let (outer, inner) = (label("outer work"), label("inner work"));
    let scope = |id: u32| {
        frame
            .scopes
            .iter()
            .find(|(label, _, _)| *label == id)
            .copied()
            .unwrap()
    };
    assert_eq!(scope(inner).2, 3);
    assert_eq!(scope(outer).2, 1);
    assert!(scope(outer).1 >= scope(inner).1, "{frame:?}");
    assert_eq!(frame.spans.len(), 4);
    assert!(
        frame
            .spans
            .iter()
            .filter(|span| span.0 == inner)
            .all(|span| span.3 == 1),
        "inner scopes sit one deep: {:?}",
        frame.spans
    );
}

#[test]
fn overflowing_scopes_preserve_parent_stack() {
    let _serial = profiling(false);
    sampler::begin_frame(Instant::now());
    for _ in 0..128 {
        sampler::scope_begin("kept");
    }
    sampler::scope_begin("overflow");
    sampler::scope_begin("overflow");
    sampler::scope_end();
    sampler::scope_end();
    assert!(sampler::take_frame().scopes.is_empty());
    for _ in 0..128 {
        sampler::scope_end();
    }
    let frame = sampler::take_frame();
    let dictionary = sampler::take_dictionary();
    stop();
    assert_eq!(dictionary.labels.len(), 1);
    assert_eq!(frame.scopes.len(), 1);
    assert_eq!(frame.scopes[0].2, 128);
    assert_eq!(frame.spans.first().unwrap().3, 127);
    assert_eq!(frame.spans.last().unwrap().3, 0);
    assert!(sampler::take_frame().is_empty());
}

#[test]
fn cross_frame_scope_span_starts_at_frame_boundary() {
    let _serial = profiling(false);
    sampler::begin_frame(Instant::now());
    sampler::scope_begin("across frames");
    let next_frame = Instant::now();
    sampler::begin_frame(next_frame);
    sampler::scope_end();
    let frame = sampler::take_frame();
    stop();
    assert_eq!(frame.scopes.len(), 1);
    assert_eq!(frame.spans.len(), 1);
    assert_eq!(frame.spans[0].1, 0);
    assert!(frame.spans[0].2 < frame.scopes[0].1);
}

#[test]
fn settings_patch_targets_named_fields() {
    let _serial = SERIAL.lock();
    stop();
    assert!(control::apply_json(
        r#"{"profiler":{"streaming":true,"intervalUs":1000}}"#
    ));
    let settings = control::settings();
    assert!(settings.streaming);
    assert!(!settings.astra);
    assert_eq!(settings.interval_us, 1000);
    let before = control::generation();
    assert!(control::apply_json(r#"{"astra":true,"intervalUs":1}"#));
    assert!(control::generation() > before);
    assert_eq!(
        control::settings().interval_us,
        control::INTERVAL_RANGE.0,
        "clamped"
    );
    assert!(sampler::sampling());
    assert!(!control::apply_json("not a setting"));
    stop();
    assert!(!sampler::sampling());
}

#[test]
fn stream_sends_header_once_per_epoch() {
    let _serial = profiling(false);
    let header = Header {
        role: "Solo".into(),
        tracks: vec![
            TrackSpec::new("update", "Update", "engine"),
            TrackSpec::new("physics", "Physics", "physics").under("update"),
        ],
        gpu: vec!["opaque".into()],
        counters: vec![CounterSpec::new("objects", "Objects", "count", "Scene")],
        tick_hz: None,
    };
    let mut stream = ProfileStream::new(header);
    let mut lines = Vec::new();
    let frame = |index: u64| FrameRecord {
        index,
        interval_ms: 16.667,
        cpu_ms: 4.25,
        tracks: vec![3.0, 1.5],
        gpu: Some(vec![2.0]),
        counters: vec![1200.0],
    };
    for index in 0..3 {
        stream.record_to(frame(index), |line| lines.push(line.to_owned()));
    }
    std::thread::sleep(std::time::Duration::from_millis(110));
    stream.record_to(frame(3), |line| lines.push(line.to_owned()));
    assert_eq!(lines.len(), 1, "{lines:?}");
    let record: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    let profile = &record["profile"];
    assert_eq!(profile["header"]["role"], "Solo");
    assert_eq!(profile["header"]["tracks"][1]["parent"], "update");
    assert_eq!(profile["header"]["counters"][0]["unit"], "count");
    assert!(
        profile["header"].get("tickHz").is_none(),
        "a client has no tick rate"
    );
    let frames = profile["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0]["i"], 1);
    assert_eq!(frames[0]["dt"], 16.667);
    assert_eq!(frames[0]["k"], serde_json::json!([3, 1.5]));
    assert_eq!(frames[0]["g"], serde_json::json!([2]));

    std::thread::sleep(std::time::Duration::from_millis(110));
    stream.record_to(frame(4), |line| lines.push(line.to_owned()));
    let record: serde_json::Value = serde_json::from_str(&lines[1]).unwrap();
    assert!(
        record["profile"].get("header").is_none(),
        "header sent once"
    );
    assert_eq!(record["profile"]["epoch"], profile["epoch"]);

    control::apply(Settings {
        streaming: true,
        astra: false,
        scopes: false,
        interval_us: 500,
    });
    stream.record_to(frame(5), |line| lines.push(line.to_owned()));
    std::thread::sleep(std::time::Duration::from_millis(110));
    stream.record_to(frame(6), |line| lines.push(line.to_owned()));
    let record: serde_json::Value = serde_json::from_str(lines.last().unwrap()).unwrap();
    assert_ne!(record["profile"]["epoch"], profile["epoch"]);
    assert_eq!(record["profile"]["header"]["scopes"], false);
    stop();
    stream.record_to(frame(7), |line| lines.push(line.to_owned()));
    assert_eq!(lines.len(), 3, "nothing goes out once streaming stops");
}

#[cfg(feature = "physics")]
#[test]
fn frame_table_becomes_nested_tracks() {
    use crate::schedule::{EngineSystem, HostSystem, Role, SystemTimings, WorldSystem};
    let tracks = crate::profiler::schedule::tracks(Role::Client);
    assert_eq!(tracks[0].id, "update");
    let physics = tracks
        .iter()
        .find(|track| track.label == "physics")
        .expect("the physics system");
    assert_eq!(physics.parent.as_deref(), Some("stage.Simulation"));
    assert_eq!(physics.category, "physics");
    assert!(
        tracks.iter().all(|track| track.label != "broadcast"),
        "a client does not broadcast"
    );
    let mut timings = SystemTimings::default();
    timings.set(EngineSystem::World(WorldSystem::Physics), 2.0);
    timings.set(EngineSystem::Host(HostSystem::NetworkPoll), 0.5);
    let mut values = Vec::new();
    crate::profiler::schedule::values(Role::Client, &timings, &mut values);
    assert_eq!(values.len(), tracks.len());
    assert_eq!(values[0], 2.5);
    let at = |id: &str| values[tracks.iter().position(|track| track.id == id).unwrap()];
    assert_eq!(at("stage.Simulation"), 2.0);
    assert_eq!(at("sys.physics"), 2.0);
    assert_eq!(at("sys.network_poll"), 0.5);
    let server = crate::profiler::schedule::tracks(Role::Server);
    assert!(server.iter().any(|track| track.label == "broadcast"));
}

#[test]
fn native_systems_and_profile_scopes_are_timed() {
    use crate::native::{App, ProfileScope, Role, Stage, WorldEdit};
    fn install(app: &mut App) -> crate::native::Result {
        fn work(_: WorldEdit) -> crate::native::Result {
            let _scope = ProfileScope::new("test.inner");
            Ok(())
        }
        app.add_system("test.work", Stage::BeforeSimulation, work)?;
        Ok(())
    }
    let _serial = profiling(false);
    let mut world = World::new();
    world.install_game(Role::Solo, &[], install).unwrap();
    sampler::begin_frame(Instant::now());
    let host = ScriptHost::new(WorldRef::new(world), "Profile").unwrap();
    host.step(1.0 / 60.0);
    let frame = sampler::take_frame();
    let dictionary = sampler::take_dictionary();
    stop();
    let labels: Vec<&str> = dictionary
        .labels
        .iter()
        .map(|(_, label)| label.as_str())
        .collect();
    assert!(labels.contains(&"test.work"), "{labels:?}");
    assert!(labels.contains(&"test.inner"), "{labels:?}");
    assert_eq!(frame.scopes.len(), 2);
}
