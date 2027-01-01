use super::*;
use crate::instance::InstanceArena;

pub const NEW_PLACE_BRIGHTNESS: f32 = 1.66;

pub fn new_place_lighting(record: &mut crate::instance::LightingRecord) {
    record.style = crate::enums::LIGHTING_STYLE_REALISTIC;
    record.brightness = NEW_PLACE_BRIGHTNESS;
    record.outdoor_ambient = [0.0; 3];
    record.ambient = [0.1, 0.1, 0.11];
    record.global_shadows = true;
    record.tonemapper = crate::enums::TONEMAPPER_ACES;
    record.outlines = false;
    record.exposure_mode = crate::enums::EXPOSURE_MODE_AUTOMATIC;
}

pub fn new_place_arena(context: RuntimeContext) -> InstanceArena {
    let mut data_model = crate::datamodel::DataModel::new(context);
    let Some(world) = data_model.get_service(ClassId::World) else {
        return data_model.instances;
    };
    let environment = data_model.instances.allocate(
        ClassId::Environment,
        "Environment",
        InstanceComponent::Environment(new_place_environment()),
    );
    let _ = data_model.instances.set_parent(environment, Some(world));
    data_model.instances
}

pub fn new_place_environment() -> crate::instance::SceneEnvironment {
    let mut environment = crate::instance::SceneEnvironment::default();
    new_place_lighting(&mut environment.record);
    let atmosphere = crate::instance::AtmosphereComponent {
        density: 0.04,
        haze: 0.3,
        color: [0.84, 0.863, 0.894],
        decay: [0.431, 0.478, 0.549],
        ..Default::default()
    };
    let clouds = crate::instance::CloudsComponent {
        cover: 0.4,
        density: 0.6,
        ..Default::default()
    };
    use crate::instance::{Environment, EnvironmentComponent};
    environment
        .components
        .insert(EnvironmentComponent::new(Environment::Atmosphere(
            atmosphere,
        )));
    environment
        .components
        .insert(EnvironmentComponent::new(Environment::Clouds(clouds)));
    environment
}

pub(crate) fn tree_world_for(context: RuntimeContext) -> World {
    World::new_with_context(context)
}
