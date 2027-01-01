use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::Instant;

use asterune_game_core::World;
use asterune_game_core::instance::ClassId;
use asterune_game_core::world_api::{
    Object, Renderable, RigidBody, Transform, WorldEdit, WorldRead,
};
use glam::Vec3;

const N: u32 = 300_000;

fn bench(results: &mut BTreeMap<String, f64>, name: &str, n: u32, mut f: impl FnMut(u32)) {
    let mut best = f64::MAX;
    for _ in 0..3 {
        let started = Instant::now();
        for i in 0..n {
            f(i);
        }
        best = best.min(started.elapsed().as_secs_f64());
    }
    let ns = best / f64::from(n) * 1e9;
    println!("{name:<36} {ns:>9.2} ns/op");
    results.insert(name.to_owned(), ns);
}

fn main() {
    let json = std::env::args().skip_while(|arg| arg != "--json").nth(1);
    let mut results = BTreeMap::new();
    let mut world = World::new();
    let root = WorldRead::new(&world).service(ClassId::World).unwrap();
    let part = {
        let mut scene = WorldEdit::new(&mut world);
        let part = scene.spawn(Object::block(), root).unwrap();
        let _ = scene
            .object_mut(part)
            .unwrap()
            .remove_component::<RigidBody>();
        part
    };
    let (a, b) = (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 2.0, 0.0));
    let mut scene = WorldEdit::new(&mut world);
    bench(&mut results, "part.Position get", N, |_| {
        black_box(scene.object(part).unwrap().position());
    });
    bench(&mut results, "part.Transform get", N, |_| {
        black_box(scene.object(part).unwrap().transform());
    });
    bench(&mut results, "part.Transparency get", N, |_| {
        black_box(
            scene
                .object(part)
                .unwrap()
                .renderable()
                .unwrap()
                .transparency,
        );
    });
    bench(&mut results, "part.Position set", N, |i| {
        scene
            .object_mut(part)
            .unwrap()
            .set_position(if i % 2 == 0 { a } else { b })
            .unwrap();
    });
    bench(&mut results, "part.Transform set", N, |i| {
        let at = Transform::from_position(if i % 2 == 0 { a } else { b });
        scene.object_mut(part).unwrap().set_transform(at).unwrap();
    });
    bench(&mut results, "part.Transparency set", N, |i| {
        scene
            .component_mut::<Renderable>(part)
            .unwrap()
            .set_transparency((i % 2) as f32 * 0.5)
            .unwrap();
    });
    scene.world().instances_mut().drain_events();
    if let Some(path) = json {
        std::fs::write(path, serde_json::to_string_pretty(&results).unwrap()).unwrap();
    }
}
