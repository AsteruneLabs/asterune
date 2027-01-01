use super::WorldError;
use crate::reflection::Variant;
use crate::settings::SettingError;
use crate::world::World;

#[derive(Clone, Copy)]
pub struct SettingsRef<'w> {
    world: &'w World,
}

pub struct SettingsMut<'w> {
    world: &'w mut World,
}

impl<'w> SettingsRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World) -> Self {
        Self { world }
    }
}

#[asterune_macros::api(class = "Settings", family = "settings.queries", read = SettingsRef)]
impl SettingsRef<'_> {
    /// The live setting `id`'s value (`"Physics.Gravity"`…).
    #[api(
        method = "Get", args = "id", returns = "any", parallel = "ReadParallel",
        reflect = method("Get")
    )]
    pub fn get(&self, id: String) -> Result<Variant, WorldError> {
        self.world.setting(&id).map_err(refused)
    }
}

impl<'w> SettingsMut<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w mut World) -> Self {
        Self { world }
    }
}

fn refused(error: SettingError) -> WorldError {
    match error {
        SettingError::Unknown(id) => WorldError::Invalid {
            property: "Settings",
            reason: format!("no setting is named {id}"),
        },
        SettingError::Refused(reason) => WorldError::Refused {
            operation: "set a setting",
            reason,
        },
    }
}

#[asterune_macros::api(class = "Settings", family = "settings.registry", read = SettingsRef)]
impl SettingsMut<'_> {
    /// Sets the live setting `id` through the operation that owns it: the
    /// same rules (a clamp, a type) as setting the member itself.
    #[api(
        method = "Set", args = "id, value", arg_types = "string, any", returns = "",
        parallel = "SerialOnly", reflect = method("Set")
    )]
    pub fn set(&mut self, id: String, value: Variant) -> Result<(), WorldError> {
        self.world
            .set_setting(&id, value)
            .map(|_| ())
            .map_err(refused)
    }
}

impl super::WorldRead<'_> {
    pub fn uses_package(&self, name: &str) -> bool {
        self.world.uses_package(name)
    }
}

impl super::WorldEdit<'_> {
    pub fn uses_package(&self, name: &str) -> bool {
        self.world.uses_package(name)
    }
}
