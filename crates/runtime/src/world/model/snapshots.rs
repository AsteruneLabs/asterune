use std::collections::HashSet;

use crate::instance::object::Pose;
use crate::instance::{
    ClassId, ComponentClass, FaceAppearanceComponent, InstanceComponent, InstanceId,
    LightComponent, MaterialVariantComponent,
};
use crate::world::NetworkOwner;
use crate::world::model::World;

impl World {
    pub fn interpolate(&mut self, dt: f32) {
        self.interpolate_remote(dt, None);
    }

    pub fn interpolate_remote(&mut self, dt: f32, local_owner: Option<i64>) {
        let now = self.remote_timeline.advance(dt);
        let mut tracks = std::mem::take(&mut self.remote_motion);
        tracks.retain(|id, track| {
            let Some(body) = self.object(*id).and_then(|object| object.body.as_deref()) else {
                return false;
            };
            if local_owner.is_some_and(|owner| body.network_owner == NetworkOwner::Player(owner)) {
                return false;
            }
            if self.is_predicted_part(*id) {
                return false;
            }
            let (position, rotation, velocity, rot_velocity) = track.evaluate(now);
            self.instances_mut().set_body_motion(
                *id,
                Pose::new(position, rotation),
                velocity,
                rot_velocity,
            );
            true
        });
        self.remote_motion = tracks;
    }
}

impl World {
    pub fn face_appearances(
        &self,
    ) -> impl Iterator<Item = (InstanceId, InstanceId, &FaceAppearanceComponent)> {
        let ids = self
            .instances()
            .component_ids(ComponentClass::FaceAppearance);
        (0..ids.len()).filter_map(move |index| {
            let node = self.node(ids[index])?;
            let parent = node.parent?;
            let InstanceComponent::FaceAppearance(value) = &node.component else {
                return None;
            };
            self.object(parent).map(|_| (node.id, parent, value))
        })
    }
}

impl World {
    pub fn has_replication_audiences(&self) -> bool {
        !self.replication_rules.audiences.is_empty()
    }

    pub fn scene_snapshot_for(
        &self,
        snapshot: &asterune_game_protocol::SceneSnapshot,
        player: i64,
    ) -> asterune_game_protocol::SceneSnapshot {
        let mut out = snapshot.clone();
        if !self.has_replication_audiences() {
            return out;
        }
        let admits = |id: u64| self.audience_admits(id, player);
        out.lights.retain(|item| admits(item.id));
        out.material_variants.retain(|item| admits(item.id));
        out
    }

    pub fn scene_snapshot(&self) -> asterune_game_protocol::SceneSnapshot {
        let lights = self
            .instances()
            .iter()
            .filter_map(|node| {
                let InstanceComponent::Light(light) = &node.component else {
                    return None;
                };
                let parent = node.parent?;
                self.world_object(parent)?;
                let kind = match node.class {
                    ClassId::PointLight => 0,
                    ClassId::SpotLight => 1,
                    ClassId::SurfaceLight => 2,
                    ClassId::AreaLight => 3,
                    _ => return None,
                };
                Some(asterune_game_protocol::LightSnapshot {
                    id: node.id,
                    parent,
                    name: node.name.clone(),
                    kind,
                    enabled: light.enabled,
                    shadows: light.shadows,
                    color: light.color,
                    brightness: light.brightness,
                    range: light.range,
                    angle: light.angle,
                    face: light.face,
                    temperature: light.temperature,
                    source_radius: light.source_radius,
                    render_layer: light.render_layer,
                    width: light.width,
                    height: light.height,
                    two_sided: light.two_sided,
                    volumetric: light.volumetric,
                    volumetric_intensity: light.volumetric_intensity,
                    contact_shadows: light.contact_shadows,
                    texture: light.texture.clone(),
                    ies_profile: light.ies_profile.clone(),
                })
            })
            .collect();
        let material_service = self.data_model.get_service(ClassId::Materials);
        let material_variants = self
            .instances()
            .iter()
            .filter_map(|node| {
                let InstanceComponent::MaterialVariant(variant) = &node.component else {
                    return None;
                };
                let service = material_service?;
                if !self.instances().is_descendant_of(node.id, service) {
                    return None;
                }
                Some(asterune_game_protocol::MaterialVariantSnapshot {
                    id: node.id,
                    parent: 0,
                    name: node.name.clone(),
                    base_material: variant.base_material,
                    material_asset: variant.material_asset.clone(),
                    metres_per_tile: variant.metres_per_tile,
                    roughness: variant.roughness,
                    metalness: variant.metalness,
                    channels: variant.channels,
                    shader: variant.shader,
                    surface_shader: variant.effective_shader(self.instances()).to_owned(),
                    shader_params: variant.shader_params.clone(),
                })
            })
            .collect();
        asterune_game_protocol::SceneSnapshot {
            current: self.places().current_key().to_owned(),
            lights,
            material_variants,
        }
    }

    pub fn apply_scene_snapshot(
        &mut self,
        scene: &asterune_game_protocol::SceneSnapshot,
        previous: &[u64],
    ) {
        if !scene.current.is_empty() {
            self.places_mut().set_current(&scene.current);
        }
        let last = self.last_scene.replace(scene.clone());
        let arena = self.instances();
        let unchanged = |id: u64, same: bool| same && arena.get(id).is_some();
        let keep: HashSet<u64> = last.map_or_else(HashSet::new, |last| {
            fn kept<T: PartialEq>(
                now: &[T],
                then: &[T],
                id: impl Fn(&T) -> u64,
                unchanged: &impl Fn(u64, bool) -> bool,
            ) -> Vec<u64> {
                now.iter()
                    .filter(|entry| {
                        let found = then.iter().find(|old| id(old) == id(entry));
                        unchanged(id(entry), found == Some(*entry))
                    })
                    .map(&id)
                    .collect()
            }
            let mut keep = HashSet::new();
            keep.extend(kept(&scene.lights, &last.lights, |e| e.id, &unchanged));
            keep.extend(kept(
                &scene.material_variants,
                &last.material_variants,
                |e| e.id,
                &unchanged,
            ));
            keep
        });
        for id in previous {
            if !scene.lights.iter().any(|light| light.id == *id)
                && !scene
                    .material_variants
                    .iter()
                    .any(|variant| variant.id == *id)
            {
                let _ = self.instances_mut().destroy(*id);
            }
        }
        for light in &scene.lights {
            if keep.contains(&light.id) {
                continue;
            }
            let class = match light.kind {
                0 => ClassId::PointLight,
                1 => ClassId::SpotLight,
                2 => ClassId::SurfaceLight,
                3 => ClassId::AreaLight,
                _ => continue,
            };
            let component = InstanceComponent::Light(LightComponent {
                enabled: light.enabled,
                shadows: light.shadows,
                color: light.color,
                brightness: light.brightness,
                range: light.range,
                angle: light.angle,
                face: light.face,
                temperature: light.temperature,
                source_radius: light.source_radius,
                render_layer: light.render_layer,
                width: light.width,
                height: light.height,
                two_sided: light.two_sided,
                volumetric: light.volumetric,
                volumetric_intensity: light.volumetric_intensity,
                contact_shadows: light.contact_shadows,
                texture: light.texture.clone(),
                ies_profile: light.ies_profile.clone(),
            });
            self.apply_replicated_child(light.id, light.parent, class, &light.name, component);
        }
        if let Some(service) = self.data_model.get_service(ClassId::Materials) {
            for variant in &scene.material_variants {
                if keep.contains(&variant.id) {
                    continue;
                }
                let component = InstanceComponent::MaterialVariant(MaterialVariantComponent {
                    base_material: variant.base_material,
                    material_asset: variant.material_asset.clone(),
                    metres_per_tile: variant.metres_per_tile,
                    roughness: variant.roughness,
                    metalness: variant.metalness,
                    channels: variant.channels,
                    shader: variant.shader,
                    surface_shader: variant.surface_shader.clone(),
                    shader_params: variant.shader_params.clone(),
                });
                self.apply_replicated_child(
                    variant.id,
                    service,
                    ClassId::MaterialVariant,
                    &variant.name,
                    component,
                );
            }
        }
    }

    fn apply_replicated_child(
        &mut self,
        id: u64,
        parent: u64,
        class: ClassId,
        name: &str,
        component: InstanceComponent,
    ) {
        if self.in_engine_interface(id) {
            return;
        }
        if let Some(node) = self.node_mut(id) {
            node.component = component;
            node.class = class;
            node.name = name.to_owned();
        } else if self
            .instances_mut()
            .insert_with_id(id, class, name, component)
            .is_err()
        {
            return;
        }
        let _ = self.instances_mut().set_parent(id, Some(parent));
    }
}
