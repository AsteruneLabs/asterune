use asterune_game_core::WorldRef;
use asterune_game_core::input::{InputEvent, KEYBOARD};
use asterune_game_core::native::App;
use asterune_game_core::schedule::{Frame, FrameHost, HostSystem, Role, run_frame};
use asterune_game_core::world::SimulationAuthority;
use asterune_game_core::world_api::Vec3;

pub(crate) const W: u32 = 119;
pub(crate) const D: u32 = 100;
pub(crate) const SPACE: u32 = 32;

pub(crate) fn no_game(_: &mut App) -> asterune_game_core::native::Result {
    Ok(())
}

pub(crate) fn key(key_code: u32, down: bool) -> InputEvent {
    InputEvent {
        input_type: KEYBOARD,
        state: if down { 0 } else { 2 },
        key_code,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    }
}

#[cfg(feature = "astra")]
pub(crate) fn no_errors(host: &asterune_game_core::scripting::ScriptHost) {
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

pub(crate) struct Bare(pub WorldRef, pub Role);

impl FrameHost for Bare {
    fn scripts(&self) -> Option<&dyn asterune_game_core::schedule::ScriptRuntime> {
        None
    }

    fn world(&self) -> &WorldRef {
        &self.0
    }

    fn run(&mut self, _: HostSystem, _: &mut Frame) {}
}

impl Bare {
    pub(crate) fn frame(&mut self) {
        let mut frame = Frame::new(1.0 / 60.0, self.1)
            .with_world_step(1.0 / 60.0, SimulationAuthority::Standalone);
        run_frame(self, &mut frame);
    }

    pub(crate) fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame();
        }
    }

    pub(crate) fn key(&self, key_code: u32, down: bool) {
        self.0
            .borrow_mut()
            .dispatch_input(key(key_code, down), false);
    }
}

#[cfg(feature = "astra")]
pub(crate) fn keep_copy(world: &mut asterune_game_core::World, package: &str, path: &str) {
    use asterune_game_core::instance::{ClassId, InstanceComponent};
    let name = asterune_game_core::packages::PackageName::parse(package).unwrap();
    let source = asterune_game_core::layout::read_package_world(
        &asterune_game_core::packages::store::bundled_dir(&name),
        package,
    )
    .unwrap();
    let parts: Vec<&str> = path.split('/').collect();
    let class = ClassId::from_name(parts[0]).unwrap();
    let arena = source.instances();
    let mut piece = source.data_model.get_service(class).unwrap();
    for part in &parts[1..] {
        piece = arena
            .find_first_child(piece, part, false)
            .unwrap_or_else(|| panic!("{package} has no {path}"));
    }
    let (scope, short) = package.split_once('/').unwrap();
    let mut into = world.data_model.get_service(class).unwrap();
    let folders = [asterune_game_core::game::PACKAGES_FOLDER, scope, short];
    for folder in folders
        .into_iter()
        .chain(parts[1..parts.len() - 1].iter().copied())
    {
        into = match world.instances().find_first_child(into, folder, false) {
            Some(found) => found,
            None => {
                let id = world.instances_mut().allocate(
                    ClassId::Folder,
                    folder,
                    InstanceComponent::None,
                );
                world.instances_mut().set_parent(id, Some(into)).unwrap();
                id
            }
        };
    }
    world
        .instances_mut()
        .graft_subtree(arena, piece, into)
        .unwrap();
}
