use asterune_game_protocol::SkySnapshot;

use crate::instance::{
    EnvironmentComponents, InstanceComponent, InstanceId, LightingRecord, PostEffectComponent,
    WorldRecord,
};
use crate::world::model::World;

impl World {
    pub fn environment_id(&self) -> Option<InstanceId> {
        let ids = self
            .instances()
            .component_ids(crate::instance::ComponentClass::Environment);
        let root = self.world_root_id();
        let main = self
            .main_scene()
            .and_then(|scene| Some((scene.handle, scene.root?)));
        let mut first = None;
        for &id in ids.iter() {
            if let Some((handle, main)) = main
                && self.instances().is_descendant_of(id, main)
                && (main != root || self.scene_of(id) == Some(handle))
            {
                return Some(id);
            }
            if first.is_none() && self.instances().is_descendant_of(id, root) {
                first = Some(id);
            }
        }
        first
    }

    pub fn environment_or_new(&mut self) -> InstanceId {
        if let Some(id) = self.environment_id() {
            return id;
        }
        let root = self.world_root_id();
        let id = self.instances_mut().allocate(
            crate::instance::ClassId::Environment,
            "Environment",
            InstanceComponent::Environment(Default::default()),
        );
        let _ = self.instances_mut().set_parent(id, Some(root));
        id
    }

    pub fn environment_components(&self) -> Option<&EnvironmentComponents> {
        self.instances()
            .environment_components(self.environment_id()?)
    }

    pub fn environment_source(
        &self,
        kind: crate::instance::object::ComponentKind,
    ) -> Option<InstanceId> {
        let root = self.world_root_id();
        let mut best: Option<(f32, InstanceId)> = None;
        for &id in self.instances().builtin_ids(kind).iter() {
            let Some(InstanceComponent::LightingScenario(scenario)) =
                self.node(id).map(|node| &node.component)
            else {
                continue;
            };
            let weight = scenario.target_weight();
            if weight > 0.0
                && best.is_none_or(|(held, _)| weight > held)
                && self.instances().is_descendant_of(id, root)
            {
                best = Some((weight, id));
            }
        }
        best.map(|(_, id)| id).or_else(|| self.environment_id())
    }

    pub fn sky(&self) -> Option<&crate::instance::SkyComponent> {
        use crate::instance::object::ComponentKind;
        self.instances()
            .environment_components(self.environment_source(ComponentKind::Sky)?)?
            .sky()
    }

    pub fn atmosphere(&self) -> Option<crate::instance::AtmosphereComponent> {
        self.environment_blend().atmosphere
    }

    pub fn clouds(&self) -> Option<&crate::instance::CloudsComponent> {
        use crate::instance::object::ComponentKind;
        self.instances()
            .environment_components(self.environment_source(ComponentKind::Clouds)?)?
            .clouds()
    }

    pub fn post_effects(&self) -> Vec<PostEffectComponent> {
        self.environment_blend().post_effects.clone()
    }

    pub fn sky_snapshot(&self) -> Option<SkySnapshot> {
        use crate::instance::object::ComponentKind;
        let high_image = self
            .clouds()
            .filter(|clouds| clouds.enabled)
            .map(|clouds| clouds.high_image.clone())
            .unwrap_or_default();
        let (id, sky) = match self.environment_source(ComponentKind::Sky).zip(self.sky()) {
            Some((id, sky)) => (id, sky.clone()),
            None if high_image.is_empty() => return None,
            None => (
                self.environment_source(ComponentKind::Clouds)?,
                crate::instance::SkyComponent::default(),
            ),
        };
        Some(SkySnapshot {
            id,
            name: "Sky".to_owned(),
            skybox_bk: sky.skybox_bk.clone(),
            skybox_dn: sky.skybox_dn.clone(),
            skybox_ft: sky.skybox_ft.clone(),
            skybox_lf: sky.skybox_lf.clone(),
            skybox_rt: sky.skybox_rt.clone(),
            skybox_up: sky.skybox_up.clone(),
            star_count: sky.star_count,
            celestial_bodies_shown: sky.celestial_bodies_shown,
            sun_angular_size: sky.sun_angular_size,
            moon_angular_size: sky.moon_angular_size,
            moon_phase: sky.moon_phase,
            sky_brightness: sky.sky_brightness,
            twilight_glow: sky.twilight_glow,
            skybox_hdr: sky.skybox_hdr.clone(),
            skybox_brightness: sky.skybox_brightness,
            skybox_rotation: sky.skybox_rotation,
            high_clouds: high_image,
        })
    }

    pub fn apply_environment_records(&mut self) {
        if let Some(record) = self.lighting_record() {
            record.apply_to(&mut self.lighting);
            self.lighting_synced = Some(record);
        }
        if let Some(node) = self.node(self.world_root_id)
            && let InstanceComponent::WorldSettings(record) = &node.component
        {
            let record = *record;
            self.gravity = record.gravity;
            self.gravity_direction = glam::Vec3::from_array(record.gravity_direction)
                .try_normalize()
                .unwrap_or(glam::Vec3::NEG_Y);
        }
    }

    pub fn sync_environment_records(&mut self) {
        self.settle_lighting_record();
        if let Some(node) = self.data_model.instances.get_mut(self.world_root_id) {
            let mut record = match &node.component {
                InstanceComponent::WorldSettings(record) => *record,
                _ => WorldRecord::default(),
            };
            record.gravity = self.gravity;
            record.gravity_direction = self.gravity_direction.to_array();
            node.component = InstanceComponent::WorldSettings(record);
        }
    }

    fn lighting_record(&self) -> Option<LightingRecord> {
        let id = self.environment_id()?;
        match &self.node(id)?.component {
            InstanceComponent::Environment(service) => Some(service.record),
            _ => None,
        }
    }

    pub fn settle_lighting_record(&mut self) {
        let Some(record) = self.lighting_record() else {
            if self.lighting_synced.take().is_some() {
                LightingRecord::default().apply_to(&mut self.lighting);
            }
            return;
        };
        if self.lighting_synced != Some(record) {
            record.apply_to(&mut self.lighting);
            self.lighting_synced = Some(record);
        }
        let running = LightingRecord::of(&self.lighting);
        if running == record {
            return;
        }
        let Some(id) = self.environment_id() else {
            return;
        };
        if let Some(node) = self.node_mut(id)
            && let InstanceComponent::Environment(service) = &mut node.component
        {
            service.record = running;
        }
        self.lighting_synced = Some(running);
        for property in running.changed_properties(&record) {
            self.instances_mut().notify_changed(id, property);
        }
    }
}
