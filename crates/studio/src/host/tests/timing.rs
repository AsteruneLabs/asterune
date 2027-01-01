use std::time::Instant;

use asterune_engine::shell;

use super::large_place::AstraProfile;
use super::*;

fn slowest_frame(probe: &mut ShellProbe, frames: usize) -> (f64, f64) {
    let mut worst = 0.0f64;
    let started = Instant::now();
    for _ in 0..frames {
        let frame = Instant::now();
        probe.step(1);
        let stepped = frame.elapsed().as_secs_f64() * 1000.0;
        probe.submit_frame().unwrap();
        let took = frame.elapsed().as_secs_f64() * 1000.0;
        if took > 30.0 {
            eprintln!(
                "  slow frame: step {stepped:.1} ms, submit {:.1} ms",
                took - stepped
            );
        }
        worst = worst.max(took);
    }
    (worst, started.elapsed().as_secs_f64() * 1000.0)
}

#[test]
#[ignore]
fn interaction_timings_on_real_project() {
    let Some(path) = asterune_env::TIMING_PROJECT.os() else {
        eprintln!("set ASTERUNE_TIMING_PROJECT=<project dir> (a copy: the probe may write it)");
        return;
    };
    let opened = Instant::now();
    let project = StudioProject::open(std::path::Path::new(&path)).expect("open the project");
    eprintln!("open: {:.0} ms", opened.elapsed().as_secs_f64() * 1000.0);
    let (object, others) = {
        let document = project.document();
        let mut shaped = document
            .arena()
            .iter()
            .filter(|node| node.class == asterune_game_core::instance::ClassId::Object)
            .filter(|node| {
                document.has_named_component(node.id, "Geometry")
                    && document.has_named_component(node.id, "Collider")
            })
            .map(|node| node.id);
        let object = shaped.next().expect("an Object with Geometry and Collider");
        (object, shaped.take(4).collect::<Vec<_>>())
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true).expect("mount");
    let (_, settle) = slowest_frame(&mut probe, 60);
    eprintln!("first 60 frames: {settle:.0} ms");
    let (worst, _) = slowest_frame(&mut probe, 30);
    eprintln!("idle worst frame: {worst:.1} ms");

    let mut astra = AstraProfile::new();
    astra.begin();
    let selected = Instant::now();
    host.invoke("document.select", &json!({ "ids": [object] }))
        .unwrap();
    let (worst, total) = slowest_frame(&mut probe, 10);
    astra.end("select object");
    eprintln!(
        "select object: invoke {:.1} ms, worst frame {worst:.1} ms, 10 frames {total:.0} ms",
        selected.elapsed().as_secs_f64() * 1000.0 - total
    );
    for other in &others {
        astra.begin();
        let selected = Instant::now();
        host.invoke("document.select", &json!({ "ids": [other] }))
            .unwrap();
        let invoke = selected.elapsed().as_secs_f64() * 1000.0;
        let (worst, total) = slowest_frame(&mut probe, 10);
        astra.end("select another object");
        eprintln!(
            "select another object: invoke {invoke:.1} ms, worst frame {worst:.1} ms, 10 frames {total:.0} ms"
        );
    }
    host.invoke("document.select", &json!({ "ids": [object] }))
        .unwrap();
    slowest_frame(&mut probe, 10);
    if !probe.holds(&format!("Component_{object}_Geometry")) {
        probe.press(&format!("Twisty_{object}"), 10);
    }
    for name in ["Geometry", "Renderable", "Collider", "Geometry", "Collider"] {
        let row = format!("Component_{object}_{name}");
        if !probe.holds(&row) {
            eprintln!("no row {row}");
            continue;
        }
        astra.begin();
        let pressed = Instant::now();
        probe.press(&row, 0);
        let press = pressed.elapsed().as_secs_f64() * 1000.0;
        let (worst, total) = slowest_frame(&mut probe, 10);
        astra.end(&format!("select {name} row"));
        eprintln!(
            "select {name} row: press {press:.1} ms, worst frame {worst:.1} ms, 10 frames {total:.0} ms"
        );
    }
    astra.begin();
    let back = Instant::now();
    probe.press(&format!("Row_{object}"), 0);
    let press = back.elapsed().as_secs_f64() * 1000.0;
    let (worst, total) = slowest_frame(&mut probe, 10);
    astra.end("select object row");
    eprintln!(
        "select object row: press {press:.1} ms, worst frame {worst:.1} ms, 10 frames {total:.0} ms"
    );

    let edits: usize = std::env::var("TIMING_EDITS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(3);
    for (index, value) in [0.5, 0.0, 0.25].into_iter().cycle().take(edits).enumerate() {
        astra.begin();
        let edited = Instant::now();
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "setProperty", "id": object, "name": "Renderable.Transparency", "value": value } }),
        )
        .unwrap();
        let invoke = edited.elapsed().as_secs_f64() * 1000.0;
        let (worst, total) = slowest_frame(&mut probe, 6);
        astra.end(&format!("edit property {index}"));
        eprintln!(
            "edit property: invoke {invoke:.1} ms, worst frame {worst:.1} ms, 6 frames {total:.0} ms"
        );
    }

    let closing = Instant::now();
    probe.request_close(0);
    probe.step(4);
    if probe.holds("SessionDiscard") {
        probe.press("SessionDiscard", 0);
    }
    let closed = probe.step_until(60.0, |probe| probe.window_closed());
    eprintln!(
        "close: closed={closed} after {:.0} ms",
        closing.elapsed().as_secs_f64() * 1000.0
    );
    let dropping = Instant::now();
    drop(probe);
    drop(host);
    eprintln!("drop: {:.0} ms", dropping.elapsed().as_secs_f64() * 1000.0);
}
