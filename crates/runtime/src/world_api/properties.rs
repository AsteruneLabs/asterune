use super::{Class, Handle, WorldEdit, WorldError, WorldRead};
use crate::reflection::{PropertyError, Variant};

fn refused(name: &str, error: PropertyError) -> WorldError {
    WorldError::Refused {
        operation: "set a property",
        reason: format!("{name}: {error}"),
    }
}

impl WorldRead<'_> {
    pub fn property<T: Class>(
        &self,
        instance: Handle<T>,
        name: &str,
    ) -> Result<Variant, WorldError> {
        let id = super::handle::resolve(self.world, instance)?;
        crate::reflection::slots(self.world.instances(), id)
            .into_iter()
            .find(|slot| slot.name == name || slot.label == name)
            .map(|slot| slot.value)
            .ok_or_else(|| refused(name, PropertyError::Unknown(name.to_owned())))
    }
}

impl WorldEdit<'_> {
    pub fn property<T: Class>(
        &self,
        instance: Handle<T>,
        name: &str,
    ) -> Result<Variant, WorldError> {
        self.read().property(instance, name)
    }

    pub fn set_property<T: Class>(
        &mut self,
        instance: Handle<T>,
        name: &str,
        value: Variant,
    ) -> Result<(), WorldError> {
        let id = super::handle::resolve(self.world, instance)?;
        crate::reflection::write(self.world.instances_mut(), id, name, value)
            .map_err(|error| refused(name, error))?;
        self.world
            .instances_mut()
            .notify_changed(id, name.to_owned());
        Ok(())
    }
}

impl WorldRead<'_> {
    pub fn setting(&self, id: &str) -> Result<Variant, crate::settings::SettingError> {
        self.world.setting(id)
    }
}

impl WorldEdit<'_> {
    pub fn setting(&self, id: &str) -> Result<Variant, crate::settings::SettingError> {
        self.world.setting(id)
    }

    pub fn set_setting(
        &mut self,
        id: &str,
        value: Variant,
    ) -> Result<Variant, crate::settings::SettingError> {
        self.world.set_setting(id, value)
    }
}
