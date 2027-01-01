use glam::Vec3;

use super::component_view::component_view;
use super::math::Color;
use super::object::{finite_in, finite_size, linear, setters};
use super::{ComponentMut, ComponentRef, EntitySpawner, WorldError, finite};
use crate::instance::FoliageComponent;
use crate::instance::object::Shape;

pub type EntitySpawnerRef<'w> = ComponentRef<'w, EntitySpawner>;
pub type EntitySpawnerMut<'w> = ComponentMut<'w, EntitySpawner>;

impl EntitySpawnerRef<'_> {
    pub fn shape(&self) -> Shape {
        Shape::from_wire_id(self.shape)
    }

    pub fn color(&self) -> Color {
        let [r, g, b] = self.color;
        Color::from_linear([r, g, b, 1.0])
    }

    pub fn entity_count(&self) -> usize {
        self.world().entities().spawned_by(self.id())
    }
}

setters!(EntitySpawner {
    set_enabled(enabled: bool) => "EntitySpawner.Enabled";
    set_count(count: u32) => "EntitySpawner.Count", check |value: u32| Ok(value.min(EntitySpawner::MAX_COUNT));
    set_shape(shape: Shape) => "EntitySpawner.Shape", check |shape: Shape| Ok(shape as u8);
    set_color(color: Color) => "EntitySpawner.Color", check |color: Color| Ok(linear(color));
    set_entity_size(entity_size: Vec3) => "EntitySpawner.EntitySize", check finite_size("EntitySize", 0.001);
    set_speed(speed: f32) => "EntitySpawner.Speed", check finite_in("Speed", 0.0, f32::MAX);
    set_spin(spin: f32) => "EntitySpawner.Spin", check finite_in("Spin", 0.0, f32::MAX);
    set_lifetime(lifetime: f32) => "EntitySpawner.Lifetime", check finite_in("Lifetime", 0.0, f32::MAX);
    set_gravity_scale(gravity_scale: f32) => "EntitySpawner.GravityScale", check finite_in("GravityScale", f32::MIN, f32::MAX);
});

component_view!(
    FoliageRef,
    FoliageMut,
    FoliageComponent,
    "Foliage",
    foliage,
    foliage_mut
);

impl FoliageRef<'_> {
    pub fn stream_distance(&self) -> f32 {
        self.component.stream_distance
    }
}

#[asterune_macros::api(class = "Foliage", family = "foliage.counts", read = FoliageRef)]
impl FoliageRef<'_> {
    /// How many placements it has.
    #[api(
        property = "FoliageCount", read_only,
        reflect = property("FoliageCount", Variant::Int(0)).read_only()
    )]
    pub fn foliage_count(&self) -> f64 {
        self.component.count() as f64
    }

    /// How many of its placements are entities now.
    #[api(
        property = "EntityCount", read_only,
        reflect = property("EntityCount", Variant::Int(0)).read_only()
    )]
    pub fn entity_count(&self) -> f64 {
        self.world.entities().count_for(self.id) as f64
    }
}

#[asterune_macros::api(class = "Foliage", family = "foliage.streaming", read = FoliageRef)]
impl FoliageMut<'_> {
    /// How far from a viewer its placements are kept, in metres (0 keeps
    /// them all; below 0 is 0).
    #[api(
        property = "StreamDistance", get = stream_distance, replicate, changed,
        reflect = property("StreamDistance", Variant::Float(0.0))
    )]
    pub fn set_stream_distance(&mut self, distance: f32) -> Result<(), WorldError> {
        let distance = finite("StreamDistance", distance)?.max(0.0);
        self.set("StreamDistance", distance, |foliage| {
            &mut foliage.stream_distance
        })
    }

    /// Chops the placement with a template nearest `position` (within
    /// `radius` metres, 4 by default): the Model that takes its place
    /// (unanchored, so it falls), or nil.
    #[api(
        method = "Promote", args = "position, radius", returns = "Object?", parallel = "SerialOnly",
        reflect = method("Promote")
    )]
    pub fn promote(
        &mut self,
        position: glam::Vec3,
        radius: Option<f64>,
    ) -> Result<Option<crate::world_api::Handle<crate::world_api::Object>>, WorldError> {
        FoliageRef::of(self.world, self.id)?;
        let radius = radius.unwrap_or(4.0) as f32;
        if !radius.is_finite() || radius <= 0.0 {
            return Err(WorldError::Invalid {
                property: "radius",
                reason: "must be a positive number".into(),
            });
        }
        let scene = self.world.scene_id();
        Ok(self
            .world
            .promote_foliage(self.id, position, radius)
            .map(|model| crate::world_api::Handle::new(scene, model)))
    }
}
