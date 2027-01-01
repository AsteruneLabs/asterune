use asterune::prelude::*;

#[derive(Default)]
struct Made(Option<Handle<Object>>);

fn install(app: &mut App) -> Result {
    app.insert_resource(Made::default());
    app.add_system("test.make", Stage::Events, make)?;
    app.add_system("test.turn", Stage::BeforeSimulation, turn)?;
    Ok(())
}

fn make(mut made: ResMut<Made>, mut scene: WorldEdit) -> Result {
    if made.0.is_none() {
        let world = scene.read().service(Service::World).ok_or("no World")?;
        let block = scene.spawn(Object::block().named("Turner").anchored(), world)?;
        made.0 = Some(block);
    }
    Ok(())
}

fn turn(time: Res<Time>, made: Res<Made>, mut scene: WorldEdit) -> Result {
    if let Some(block) = made.0 {
        let mut block = scene.object_mut(block)?;
        let turned = block.transform() * Transform::rotation_y(time.dt());
        block.set_transform(turned)?;
    }
    Ok(())
}

#[test]
fn game_runs_with_no_window_gpu_or_vm() {
    let world = asterune::run_headless(install, Role::Solo, 60, 1.0 / 60.0).unwrap();
    let block = world
        .instances()
        .iter()
        .find(|node| node.name == "Turner")
        .map(|node| node.id)
        .expect("the game made its block");
    assert!(world.object(block).unwrap().body.is_none(), "anchored");
    let (_, angle) = world.world_pose(block).unwrap().rotation.to_axis_angle();
    assert!((angle - 1.0).abs() < 0.02, "{angle}");
}

#[test]
fn game_reports_declared_components() {
    use asterune::world_api::{ComponentDef, FieldDef};
    fn declares(app: &mut App) -> Result {
        app.define_component(
            ComponentDef::new("Vitality")
                .field(FieldDef::number("Current", 100.0).min(0.0))
                .on(["Object"]),
        );
        Ok(())
    }
    let path = std::env::temp_dir().join(format!(
        "asterune-describe-test-{}.json",
        std::process::id()
    ));
    asterune::describe(declares, Role::Solo, &path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let described = asterune::read_description(&text).unwrap();
    let mut app = App::new(Role::Solo);
    declares(&mut app).unwrap();
    assert_eq!(described, app.components());
}
