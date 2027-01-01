use asterune_game_core::WorldRef;
use asterune_game_core::instance::ClassId;
use asterune_game_core::reflection::{Variant, number_ranges, write};
use asterune_game_core::scripting::ScriptHost;
use asterune_game_core::{World, reflection};

const CLASSES: &[&str] = &[
    "PointLight",
    "SpotLight",
    "SurfaceLight",
    "AreaLight",
    "ParticleEmitter",
    "Beam",
    "Trail",
    "MaterialVariant",
    "Terrain",
    "Object",
];

fn both_ways(
    world: &WorldRef,
    host: &ScriptHost,
    probe: usize,
    class: &str,
    property: &str,
    value: f64,
) -> (f64, f64) {
    let home = match class {
        "MaterialVariant" => "game:GetService('Materials')",
        "PointLight" | "SpotLight" | "SurfaceLight" | "AreaLight" | "ParticleEmitter" | "Beam"
        | "Trail" => "Object.block({ Parent = world })",
        _ => "world",
    };
    let make = match class {
        "Terrain" => "world.Terrain".to_owned(),
        "Object" => format!("Object.block({{ Parent = {home} }})"),
        _ => format!("Instance.new('{class}', {home})"),
    };
    let (target, field) = match property.split_once('.') {
        Some((kind, field)) => (
            format!("subject:GetComponent({kind}) or subject:AddComponent({kind})"),
            field,
        ),
        None => ("subject".to_owned(), property),
    };
    host.run(
        &format!(
            "local subject = {make}
             subject.Name = 'Subject{probe}'
             local target = {target}
             target.{field} = {value}
             world:SetAttribute('scripted{probe}', target.{field})"
        ),
        "ranges",
    )
    .unwrap();
    let logs: Vec<_> = host
        .drain_logs()
        .into_iter()
        .map(|log| log.message)
        .collect();
    let mut world = world.borrow_mut();
    let scripted = world
        .instances()
        .iter()
        .find_map(|node| node.attributes.get(&format!("scripted{probe}")).cloned())
        .unwrap_or_else(|| panic!("{class}.{property} = {value} from a script failed: {logs:?}"));
    let scripted: f64 = format!("{scripted:?}")
        .trim_start_matches(|c: char| !c.is_ascii_digit() && c != '-')
        .trim_end_matches(')')
        .parse()
        .unwrap_or_else(|_| panic!("{class}.{property} read back {scripted:?}"));

    let id = world
        .instances()
        .iter()
        .find(|node| {
            node.name == format!("Subject{probe}")
                || (class == "Terrain" && node.class == ClassId::Terrain)
        })
        .map(|node| node.id)
        .unwrap();
    let slot = |world: &World| {
        reflection::slots(world.instances(), id)
            .into_iter()
            .find(|slot| slot.name == property)
            .unwrap_or_else(|| panic!("{class} has no {property} slot"))
            .value
    };
    let wrote = match slot(&world) {
        Variant::Int(_) => Variant::Int(value as i64),
        _ => Variant::Float(value),
    };
    write(world.instances_mut(), id, property, wrote)
        .unwrap_or_else(|error| panic!("Studio could not write {class}.{property}: {error}"));
    let studio = match slot(&world) {
        Variant::Float(value) => value,
        Variant::Int(value) => value as f64,
        other => panic!("{class}.{property} is {other:?}"),
    };
    (scripted, studio)
}

#[test]
fn property_ranges_match_script_setters() {
    let disagreements: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = CLASSES
            .iter()
            .map(|class| {
                scope.spawn(move || {
                    let world = WorldRef::new(World::new());
                    let host = ScriptHost::new(world.clone(), "Ranges").unwrap();
                    let id = ClassId::from_name(class).unwrap();
                    let mut disagreements = Vec::new();
                    let mut probe = 0;
                    for (property, min, max) in number_ranges(id) {
                        for (value, expected) in [(-1.0e6, min), (1.0e6, max.min(1.0e6))] {
                            probe += 1;
                            let (scripted, studio) =
                                both_ways(&world, &host, probe, class, property, value);
                            let expected = f64::from(expected);
                            if (scripted - expected).abs() > 1e-3
                                || (studio - expected).abs() > 1e-3
                            {
                                disagreements.push(format!(
                                    "{class}.{property} = {value}: table {expected}, script {scripted}, Studio {studio}"
                                ));
                            }
                        }
                    }
                    disagreements
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a class's check panicked"))
            .collect()
    });
    assert!(disagreements.is_empty(), "{}", disagreements.join("\n"));
}
