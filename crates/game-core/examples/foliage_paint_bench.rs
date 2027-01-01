use std::time::Instant;

use asterune_game_core::World;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::foliage_brush::{
    ArenaGround, FoliageBrush, FoliageBrushOp, stamp,
};
use asterune_game_core::instance::{ClassId, InstanceComponent};
use asterune_game_core::system_phase::SystemPhase;
use glam::Vec3;

fn percentile(samples: &mut [f64], p: f64) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[((samples.len() - 1) as f64 * p).round() as usize]
}

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "engine/dev/places/foliage/forest.astx".to_owned());
    let bytes = std::fs::read(&path)?;
    let mut document =
        asterune_game_core::serialize::load_astx(&bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
    let foliage = document
        .iter()
        .find(|node| node.class == ClassId::Foliage)
        .map(|node| node.id)
        .ok_or_else(|| anyhow::anyhow!("no Foliage in {path}"))?;

    let started = Instant::now();
    let mut view = World::from_instance_arena(RuntimeContext::Studio, document.share())?;
    view.run_entity_phase(SystemPhase::BeforeSimulation, 0.0);
    let first_load_ms = started.elapsed().as_secs_f64() * 1000.0;
    let entities = view.entities().len();

    let started = Instant::now();
    let mut ground = ArenaGround::new(&document);
    let ground_ms = started.elapsed().as_secs_f64() * 1000.0;

    let mut report = serde_json::Map::new();
    let brushes = [
        ("erase", FoliageBrushOp::Erase { kind: None }, 30.0),
        ("paint", FoliageBrushOp::Paint { kind: 1 }, 30.0),
        ("thin", FoliageBrushOp::Thin { kind: None }, -90.0),
        (
            "replace",
            FoliageBrushOp::Replace {
                from: Some(1),
                to: 2,
            },
            150.0,
        ),
    ];
    for (name, op, line) in brushes {
        let mut changed = 0usize;
        let (mut stamp_ms, mut view_ms, mut total_ms) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..60 {
            let centre = Vec3::new(-180.0 + i as f32 * 6.0, 40.0, line);
            let brush = FoliageBrush {
                centre,
                radius: 12.0,
                strength: 1.0,
                seed: i,
            };
            ground.centre_y = centre.y;
            ground.reach = brush.radius * 2.0 + 64.0;
            let started = Instant::now();
            if let Some(InstanceComponent::Foliage(f)) =
                document.get_mut(foliage).map(|n| &mut n.component)
            {
                let r = stamp(f, op, &brush, &mut ground);
                changed += r.added + r.removed + r.changed;
            }
            let stamped = started.elapsed().as_secs_f64() * 1000.0;
            let reload = Instant::now();
            let mut next = World::from_instance_arena(RuntimeContext::Studio, document.share())?;
            std::mem::swap(next.entities_mut(), view.entities_mut());
            next.entities_mut().adopt_tree();
            next.run_entity_phase(SystemPhase::BeforeSimulation, 0.0);
            view = next;
            let viewed = reload.elapsed().as_secs_f64() * 1000.0;
            stamp_ms.push(stamped);
            view_ms.push(viewed);
            total_ms.push(stamped + viewed);
        }
        let summary = |mut s: Vec<f64>| {
            serde_json::json!({
                "p50": percentile(&mut s, 0.5),
                "p99": percentile(&mut s, 0.99),
                "max": percentile(&mut s, 1.0),
            })
        };
        report.insert(
            name.to_owned(),
            serde_json::json!({
                "stamp_ms": summary(stamp_ms),
                "view_ms": summary(view_ms),
                "total_ms": summary(total_ms),
                "placements_changed": changed,
            }),
        );
    }
    let out = serde_json::json!({
        "place": path,
        "entities": entities,
        "first_load_ms": first_load_ms,
        "ground_probe_ms": ground_ms,
        "after": view.entities().len(),
        "brushes": report,
    });
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
