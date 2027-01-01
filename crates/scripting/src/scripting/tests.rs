mod animation_graphs;
mod animation_mixer;
mod api_surface;
mod audio;
mod behaviour;
mod cameras;
mod components;
mod composition;
mod constructor;
mod control;
mod controllers;
mod entities;
mod executor;
mod fixed_tick;
mod general;
mod gravity;
mod gui_services;
mod images;
mod modelling;
#[cfg(feature = "navigation")]
mod navigation;
mod networking;
mod parallel;
mod physics_api;
mod runtime_showcases;
mod scenes;
mod services;
mod signals;
mod studio_services;
mod system_apis;
mod systems;
#[cfg(feature = "terrain")]
mod terrain;
mod touch;
mod trust;
mod typed_remotes;
mod video;
mod vr;

#[cfg(feature = "dev-tools")]
mod dev_tools;

use crate::WorldRef;
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::world::World;

fn host() -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Test").unwrap();
    (world, host)
}

fn floored_host() -> (WorldRef, ScriptHost) {
    let (world, host) = host();
    world.borrow_mut().add_floor();
    (world, host)
}

#[track_caller]
fn world_attribute(world: &crate::world::World, name: &str) -> Option<crate::reflection::Variant> {
    world
        .instances()
        .attribute(world.world_root_id(), name)
        .cloned()
}

pub(super) fn run_checked(host: &ScriptHost, source: &str, chunk: &str) {
    host.run(source, chunk).unwrap();
    assert_no_script_errors(host, chunk);
}

fn run_internal_checked(host: &ScriptHost, source: &str, chunk: &str) {
    host.run_internal(source, chunk).unwrap();
    assert_no_script_errors(host, chunk);
}

fn assert_no_script_errors(host: &ScriptHost, chunk: &str) {
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors.is_empty(),
        "{chunk} logged script errors:\n{}",
        errors.join("\n")
    );
}

pub(crate) fn define_shared_component(world: &WorldRef, name: &str, source: &str) {
    use crate::instance::{ClassId, InstanceComponent, ScriptComponent};
    let mut world = world.borrow_mut();
    let shared = world.data_model.get_service(ClassId::Shared).unwrap();
    let id = world.instances_mut().allocate(
        ClassId::ComponentDefinition,
        name,
        InstanceComponent::Script(ScriptComponent {
            source: source.to_owned(),
            ..Default::default()
        }),
    );
    world.instances_mut().set_parent(id, Some(shared)).unwrap();
}

pub(crate) fn client_script(world: &WorldRef, source: &str) {
    use crate::instance::{ClassId, InstanceComponent, ScriptComponent};
    let mut world = world.borrow_mut();
    let client = world.data_model.get_service(ClassId::Client).unwrap();
    let id = world.instances_mut().allocate(
        ClassId::Script,
        "Script",
        InstanceComponent::Script(ScriptComponent {
            source: source.to_owned(),
            runs_on: crate::side::RUNS_ON_CLIENT,
            ..Default::default()
        }),
    );
    world.instances_mut().set_parent(id, Some(client)).unwrap();
}

#[derive(Clone, Debug)]
pub(crate) struct Seen {
    pub id: crate::instance::InstanceId,
    pub name: String,
    pub position: glam::Vec3,
    pub rotation: glam::Quat,
    pub size: glam::Vec3,
    pub shape: crate::instance::object::Shape,
    pub material: u8,
    pub linear_velocity: glam::Vec3,
    pub angular_velocity: glam::Vec3,
    pub can_collide: bool,
    pub geometry: Option<crate::instance::GeometryComponent>,
    pub object: crate::instance::object::ObjectComponent,
}

pub(crate) trait SeenObjects {
    fn seen(&self) -> std::vec::IntoIter<Seen>;
    fn seen_id(&self, id: crate::instance::InstanceId) -> Option<Seen>;
}

impl SeenObjects for World {
    fn seen(&self) -> std::vec::IntoIter<Seen> {
        self.objects()
            .filter_map(|(id, _)| self.seen_id(id))
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn seen_id(&self, id: crate::instance::InstanceId) -> Option<Seen> {
        let arena = self.instances();
        let object = arena.object(id)?;
        Some({
            {
                let pose = arena.world_pose(id).unwrap_or_default();
                let body = object.body.as_deref();
                Seen {
                    id,
                    name: arena
                        .get(id)
                        .map(|node| node.name.clone())
                        .unwrap_or_default(),
                    position: pose.position,
                    rotation: pose.rotation,
                    size: object.size(),
                    shape: object
                        .geometry
                        .as_ref()
                        .and_then(|geometry| geometry.shape())
                        .unwrap_or(crate::instance::object::Shape::Block),
                    material: object
                        .renderable
                        .as_ref()
                        .map_or(0, |renderable| renderable.material),
                    linear_velocity: body.map_or(glam::Vec3::ZERO, |body| body.linear_velocity),
                    angular_velocity: body.map_or(glam::Vec3::ZERO, |body| body.angular_velocity),
                    can_collide: object
                        .collider
                        .as_ref()
                        .is_some_and(|collider| collider.enabled && !collider.sensor),
                    geometry: object
                        .geometry
                        .as_ref()
                        .and_then(|geometry| geometry.source.mesh())
                        .cloned(),
                    object: object.clone(),
                }
            }
        })
    }
}

pub(crate) fn drain_http_requests(
    world: &mut crate::World,
) -> Vec<crate::session::HttpRequestMessage> {
    use crate::session::HttpOp;
    world
        .drain_http_ops()
        .into_iter()
        .filter_map(|op| match op {
            HttpOp::Request(request) => Some(request),
            _ => None,
        })
        .collect()
}
