use crate::instance::{ClassId, InstanceComponent};
use crate::project_settings::{
    self as settings, Platform, ResolvedSettings, SCHEMA, SettingsLayers,
};
use crate::reflection::Variant;
use crate::world::model::World;

impl World {
    pub fn project_settings(&self) -> &ResolvedSettings {
        &self.project_settings
    }

    fn settings_platform(&self) -> Platform {
        if self.data_model.context() == crate::datamodel::RuntimeContext::Server {
            Platform::Server
        } else {
            Platform::current()
        }
    }

    pub fn settings_layers(&self) -> &SettingsLayers {
        &self.settings_layers
    }

    pub fn set_settings_layers(&mut self, mut layers: SettingsLayers) {
        layers.user = std::mem::take(&mut self.settings_layers.user);
        self.project_settings = layers.resolve(self.settings_platform());
        self.settings_layers = layers;
        self.publish_project_settings();
        self.apply_project_settings();
        self.add_settings_collision_groups();
    }

    pub(crate) fn take_player_settings(&mut self, store: &serde_json::Value) {
        self.settings_layers.read_client_store(store);
        let resolved = self.settings_layers.resolve(self.settings_platform());
        let mut changed = false;
        for (index, spec) in SCHEMA.iter().enumerate() {
            if spec.user && resolved.value(index) != self.project_settings.value(index) {
                let _ = self.project_settings.set(index, resolved.value(index));
                changed = true;
            }
        }
        if changed {
            self.apply_project_settings();
        }
    }

    pub fn set_project_setting(
        &mut self,
        index: usize,
        value: &Variant,
    ) -> Result<Variant, String> {
        let spec = SCHEMA.get(index).ok_or("no such setting")?;
        if spec.user {
            return Err(format!(
                "{} is the player's own: they change it in the settings menu",
                spec.id
            ));
        }
        if !spec.live {
            return Err(format!(
                "{} is read when the game starts: change it in the project's settings",
                spec.id
            ));
        }
        let value = self.project_settings.set(index, value)?;
        self.publish_project_settings();
        self.apply_project_settings();
        Ok(value)
    }

    fn publish_project_settings(&mut self) {
        let Some(service) = self.data_model.get_service(ClassId::Settings) else {
            return;
        };
        for (index, spec) in SCHEMA.iter().enumerate() {
            if spec.user {
                continue;
            }
            let value = self.project_settings.value(index).clone();
            let name = attribute_name(spec);
            if self.instances().attribute(service, &name) != Some(&value)
                && let Err(error) = self.instances_mut().set_attribute(service, &name, value)
            {
                tracing::warn!(
                    setting = spec.id,
                    ?error,
                    "a setting could not be published"
                );
            }
        }
        self.settings_seen = self.settings_revision();
    }

    fn settings_revision(&self) -> u64 {
        self.data_model
            .get_service(ClassId::Settings)
            .and_then(|service| self.instances().get(service))
            .map_or(0, |node| node.mutation_revision())
    }

    pub fn settle_project_settings(&mut self) {
        let revision = self.settings_revision();
        if revision == self.settings_seen {
            return;
        }
        self.settings_seen = revision;
        let Some(service) = self.data_model.get_service(ClassId::Settings) else {
            return;
        };
        let mut changed = false;
        for (index, spec) in SCHEMA.iter().enumerate() {
            if spec.user {
                continue;
            }
            let Some(value) = self
                .instances()
                .attribute(service, &attribute_name(spec))
                .cloned()
            else {
                continue;
            };
            if self.project_settings.value(index) != &value
                && self.project_settings.set(index, &value).is_ok()
            {
                changed = true;
            }
        }
        if changed {
            self.apply_project_settings();
        }
    }

    fn add_settings_collision_groups(&mut self) {
        if self.networked {
            return;
        }
        self.sync_collision_groups();
        for name in self
            .project_settings
            .get(settings::PHYSICS_COLLISION_GROUPS)
        {
            if let Err(error) = self.collision_groups.create_group(name.clone()) {
                tracing::warn!("Physics.CollisionGroups: {}", error.reason(&name));
            }
        }
        for pair in self.project_settings.get(settings::PHYSICS_APART) {
            let Some((a, b)) = pair.split_once(':').map(|(a, b)| (a.trim(), b.trim())) else {
                tracing::warn!("Physics.Apart: '{pair}' is not a pair `A:B`");
                continue;
            };
            let known = self.collision_groups.has_group(a);
            if let Err(error) = self
                .collision_groups
                .set_collidable(a.into(), b.into(), false)
            {
                let unknown = if known { b } else { a };
                tracing::warn!("Physics.Apart: {}", error.reason(unknown));
            }
        }
        self.sync_collision_groups();
    }

    pub fn apply_project_settings(&mut self) {
        let values = self.project_settings.clone();
        self.gravity = values.get(settings::PHYSICS_GRAVITY);
        self.gravity_direction = values
            .get(settings::PHYSICS_GRAVITY_DIRECTION)
            .try_normalize()
            .unwrap_or(glam::Vec3::NEG_Y);
        let root = self.world_root_id();
        if let Some(InstanceComponent::WorldSettings(record)) = self
            .data_model
            .instances
            .get_mut(root)
            .map(|node| &mut node.component)
        {
            record.gravity = self.gravity;
            record.gravity_direction = self.gravity_direction.to_array();
            record.touches_use_collision_groups =
                values.get(settings::PHYSICS_TOUCHES_USE_COLLISION_GROUPS);
            record.streaming_enabled = values.get(settings::STREAMING_ENABLED);
            record.streaming_min_radius = values.get(settings::STREAMING_MIN_RADIUS);
            record.streaming_target_radius = values
                .get(settings::STREAMING_TARGET_RADIUS)
                .max(record.streaming_min_radius);
            record.global_wind = values.get(settings::PHYSICS_GLOBAL_WIND).to_array();
        }
        if let Some(physics) = self.data_model.get_service(ClassId::Physics)
            && let Some(InstanceComponent::PhysicsSettings(component)) = self
                .data_model
                .instances
                .get_mut(physics)
                .map(|node| &mut node.component)
        {
            component.allow_sleep = values.get(settings::PHYSICS_ALLOW_SLEEP);
            component.water_viscosity = values.get(settings::PHYSICS_WATER_VISCOSITY);
        }
        if let Some(audio) = self.data_model.get_service(ClassId::Audio)
            && let Some(InstanceComponent::Audio(component)) = self
                .data_model
                .instances
                .get_mut(audio)
                .map(|node| &mut node.component)
        {
            component.doppler_scale = values.get(settings::AUDIO_DOPPLER_SCALE);
            component.distance_factor = values.get(settings::AUDIO_DISTANCE_FACTOR);
            component.rolloff_scale = values.get(settings::AUDIO_ROLLOFF_SCALE);
            component.ambient_reverb = crate::enums::enum_item_value(
                "ReverbType",
                &values.get(settings::AUDIO_AMBIENT_REVERB),
            )
            .unwrap_or(0) as u8;
        }
        if let Some(players) = self.data_model.get_service(ClassId::Players)
            && let Some(InstanceComponent::PlayersService(component)) = self
                .data_model
                .instances
                .get_mut(players)
                .map(|node| &mut node.component)
        {
            component.max_players = values.get(settings::PLAYERS_MAX_PLAYERS) as u32;
        }
        if let Some(network) = self.data_model.get_service(ClassId::Network)
            && let Some(InstanceComponent::NetworkSettings(component)) = self
                .data_model
                .instances
                .get_mut(network)
                .map(|node| &mut node.component)
        {
            *component = crate::instance::NetworkSettingsComponent::from_settings(&values);
        }
    }
}

fn attribute_name(spec: &settings::SettingSpec) -> String {
    format!("{}_{}", spec.category, spec.name)
}
