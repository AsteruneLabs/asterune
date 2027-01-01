use std::sync::RwLock;

use crate::gui;
use crate::instance::{ClassId, DEFAULT_VIEWPORT, InstanceComponent};
use crate::world::model::World;

pub(crate) fn read<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn write<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl World {
    pub fn warm_parallel_caches(&self) {
        self.instances().warm_component_index();
        let _ = self.primitive_colliders();
        drop(self.query_index());
        self.refresh_water_ids();
        let (viewport, inset) = self.gui_viewport();
        gui::warm_gui_layouts(self.instances(), viewport, inset);
    }

    pub fn set_gui_viewport(&mut self, viewport: (u32, u32)) {
        let world = self;
        let Some(id) = world.data_model.get_service(ClassId::UI) else {
            return;
        };
        let Some(InstanceComponent::UI(gui)) = world.node_mut(id).map(|node| &mut node.component)
        else {
            return;
        };
        let resolution = [viewport.0 as f32, viewport.1 as f32];
        if gui.screen_resolution != resolution {
            gui.screen_resolution = resolution;
            world.instances_mut().notify_changed(id, "ScreenResolution");
            let cameras: Vec<_> = world
                .instances()
                .iter()
                .filter(|node| node.class == ClassId::Camera)
                .map(|node| node.id)
                .collect();
            for camera in cameras {
                world.instances_mut().notify_changed(camera, "ViewportSize");
            }
        }
    }

    pub fn gui_viewport(&self) -> ((u32, u32), (f32, f32, f32, f32)) {
        self.data_model
            .get_service(ClassId::UI)
            .and_then(|service| self.node(service))
            .and_then(|node| match &node.component {
                InstanceComponent::UI(gui) => Some((
                    (
                        gui.screen_resolution[0].max(0.0) as u32,
                        gui.screen_resolution[1].max(0.0) as u32,
                    ),
                    (
                        gui.gui_inset[0],
                        gui.gui_inset[1],
                        gui.gui_inset[2],
                        gui.gui_inset[3],
                    ),
                )),
                _ => None,
            })
            .unwrap_or_else(|| {
                let [width, height] = DEFAULT_VIEWPORT;
                ((width as u32, height as u32), (0.0, 0.0, 0.0, 0.0))
            })
    }
}

pub struct ParallelWorld<'a> {
    world: &'a World,
}

impl<'a> ParallelWorld<'a> {
    pub fn open(world: &'a World) -> Self {
        world.warm_parallel_caches();
        Self { world }
    }
}

impl std::ops::Deref for ParallelWorld<'_> {
    type Target = World;

    fn deref(&self) -> &World {
        self.world
    }
}

const _: () = {
    const fn assert_sync<T: Sync>() {}
    const fn assert_send<T: Send>() {}
    let _ = assert_sync::<World>;
    let _ = assert_send::<ParallelWorld<'static>>;
    let _ = assert_sync::<ParallelWorld<'static>>;
};

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    fn place() -> World {
        let mut world = World::new();
        for i in 0..64 {
            let _id = world.spawn(
                crate::world_api::Object::block()
                    .anchored()
                    .size(Vec3::splat(4.0))
                    .at(Vec3::new((i % 8) as f32 * 8.0, 0.0, (i / 8) as f32 * 8.0)),
            );
        }
        let _pond = world.spawn(
            crate::world_api::Object::block()
                .anchored()
                .size(Vec3::new(16.0, 2.0, 16.0))
                .material(crate::world_api::Material::from_index(
                    crate::enums::MATERIAL_WATER,
                ))
                .at(Vec3::new(200.0, 0.0, 0.0)),
        );
        world.add_player_standing(1, "alice", Vec3::new(0.0, 10.0, 0.0));
        world
    }

    #[test]
    fn concurrent_world_reads() {
        let world = place();
        let expected: Vec<Option<u64>> = (0..16)
            .map(|lane| {
                world
                    .raycast(
                        Vec3::new(lane as f32 * 4.0, 40.0, 0.0),
                        Vec3::new(0.0, -80.0, 0.0),
                        &crate::world::WorldQueryFilter::default(),
                    )
                    .map(|hit| hit.instance)
            })
            .collect();

        let view = ParallelWorld::open(&world);
        let view = &view;
        asterune_platform::thread::scope(|scope| {
            let mut handles = Vec::new();
            for lane in 0..16u32 {
                handles.push(scope.spawn(move || {
                    let mut seen = Vec::new();
                    for _ in 0..200 {
                        seen.clear();
                        for probe in 0..16 {
                            seen.push(
                                view.raycast(
                                    Vec3::new(probe as f32 * 4.0, 40.0, 0.0),
                                    Vec3::new(0.0, -80.0, 0.0),
                                    &crate::world::WorldQueryFilter::default(),
                                )
                                .map(|hit| hit.instance),
                            );
                        }
                        let _ = view.primitive_colliders();
                        let _ = view.player_body(1);
                        let _ = view.water_surface_at(Vec3::new(0.0, 0.0, 0.0));
                        let _ = view
                            .instances()
                            .component_ids(crate::instance::ComponentClass::Object);
                    }
                    (lane, seen)
                }));
            }
            for handle in handles {
                let (lane, seen) = handle.join().expect("a reader thread panicked");
                assert_eq!(seen, expected, "thread {lane} saw a different world");
            }
        });
    }

    #[test]
    fn parallel_view_open_warms_caches() {
        let world = place();
        let _ = crate::phase::drain_cache_rebuilds();
        let view = ParallelWorld::open(&world);
        let _ = crate::phase::drain_cache_rebuilds();

        let _phase = crate::phase::PhaseGuard::parallel();
        let _ = view.raycast(
            Vec3::new(0.0, 40.0, 0.0),
            Vec3::new(0.0, -80.0, 0.0),
            &crate::world::WorldQueryFilter::default(),
        );
        let _ = view.primitive_colliders();
        let _ = view.player_body(1);
        let _ = view.water_surface_at(Vec3::ZERO);
        drop(_phase);

        let (rebuilds, _) = crate::phase::drain_cache_rebuilds();
        assert!(rebuilds.is_empty(), "the view opened cold: {rebuilds:?}");
    }
}
