use std::sync::Arc;

use super::{
    Class, Color, Handle, Instance, Material, Object, Transform, Vec3, WorldEdit, WorldError,
};
use crate::instance::object::{
    BuiltinComponent, Climbable, Collider, ColliderShape, Geometry, Renderable, RigidBody, Shape,
};

pub trait Spawn {
    type Class: Class;

    fn spawn_under<P: Class>(
        self,
        scene: &mut WorldEdit<'_>,
        parent: Handle<P>,
    ) -> Result<Handle<Self::Class>, WorldError>;
}

impl WorldEdit<'_> {
    pub fn random(&mut self) -> f64 {
        (self.world.next_random() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn random_range(&mut self, range: std::ops::Range<f32>) -> f32 {
        range.start + (range.end - range.start) * self.random() as f32
    }

    pub fn random_int(&mut self, range: std::ops::Range<i64>) -> i64 {
        let span = (range.end - range.start).max(1) as u64;
        range.start + (self.world.next_random() % span) as i64
    }

    pub fn spawn<S: Spawn, P: Class>(
        &mut self,
        what: S,
        parent: Handle<P>,
    ) -> Result<Handle<S::Class>, WorldError> {
        self.atomically(|scene| what.spawn_under(scene, parent))
    }

    fn atomically<T>(
        &mut self,
        build: impl FnOnce(&mut Self) -> Result<T, WorldError>,
    ) -> Result<T, WorldError> {
        let checkpoint = self.world.instances().checkpoint();
        build(self).inspect_err(|_| self.world.instances_mut().roll_back(checkpoint))
    }

    fn give(
        &mut self,
        id: crate::instance::InstanceId,
        builtin: BuiltinComponent,
    ) -> Result<(), WorldError> {
        let kind = builtin.kind();
        self.world
            .add_builtin(id, builtin)
            .map_err(|error| WorldError::Refused {
                operation: "add component",
                reason: format!("{}: {error}", kind.name()),
            })
            .map(|_| ())
    }
}

pub trait ChildSpec: std::fmt::Debug + Send + Sync {
    fn spawn_child(
        &self,
        scene: &mut WorldEdit<'_>,
        parent: Handle<Instance>,
    ) -> Result<(), WorldError>;
}

impl<S: Spawn + Clone + std::fmt::Debug + Send + Sync> ChildSpec for S {
    fn spawn_child(
        &self,
        scene: &mut WorldEdit<'_>,
        parent: Handle<Instance>,
    ) -> Result<(), WorldError> {
        self.clone().spawn_under(scene, parent).map(|_| ())
    }
}

type Children = Vec<Arc<dyn ChildSpec>>;

fn spawn_children(
    scene: &mut WorldEdit<'_>,
    children: Children,
    parent: crate::instance::InstanceId,
) -> Result<(), WorldError> {
    let parent = Handle::<Instance>::new(scene.id(), parent);
    for child in children {
        child.spawn_child(scene, parent)?;
    }
    Ok(())
}

#[derive(Clone, Debug)]
#[must_use = "an Object is made only when given to `scene.spawn`"]
pub struct ObjectSpec {
    name: Option<String>,
    transform: Option<Transform>,
    position: Option<Vec3>,
    geometry: Option<Geometry>,
    renderable: Option<Renderable>,
    collider: Option<Collider>,
    body: Option<RigidBody>,
    extras: Vec<BuiltinComponent>,
    tags: Vec<String>,
    children: Children,
}

impl ObjectSpec {
    pub fn empty() -> Self {
        Self {
            name: None,
            transform: None,
            position: None,
            geometry: None,
            renderable: None,
            collider: None,
            body: None,
            extras: Vec::new(),
            tags: Vec::new(),
            children: Vec::new(),
        }
    }

    pub fn preset(shape: Shape) -> Self {
        let mut spec = Self::empty();
        spec.geometry = Some(Geometry::primitive(shape, Geometry::default().size));
        spec.renderable = Some(Renderable::default());
        spec.collider = Some(Collider::default());
        spec.body = Some(RigidBody::default());
        if shape == Shape::Truss {
            spec.extras
                .push(BuiltinComponent::Climbable(Climbable::default()));
        }
        spec
    }

    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn shape(mut self, shape: Shape) -> Self {
        let geometry = self.geometry.get_or_insert_with(Geometry::default);
        geometry.source = crate::instance::object::GeometrySource::Primitive(shape);
        self
    }

    pub fn size(mut self, size: Vec3) -> Self {
        self.geometry.get_or_insert_with(Geometry::default).size = size;
        self
    }

    pub fn cube(self, side: f32) -> Self {
        self.size(Vec3::splat(side))
    }

    pub fn at(mut self, position: Vec3) -> Self {
        self.position = Some(position);
        self
    }

    pub fn transform(mut self, transform: Transform) -> Self {
        self.transform = Some(transform);
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        let [r, g, b] = super::object::linear(color);
        self.renderable
            .get_or_insert_with(Renderable::default)
            .color = [r, g, b, 1.0];
        self
    }

    pub fn material(mut self, material: Material) -> Self {
        self.renderable
            .get_or_insert_with(Renderable::default)
            .material = material.index();
        if let Some(collider) = self.collider.as_mut() {
            collider.material = material.index();
        }
        self
    }

    pub fn transparency(mut self, transparency: f32) -> Self {
        self.renderable
            .get_or_insert_with(Renderable::default)
            .transparency = transparency.clamp(0.0, 1.0);
        self
    }

    pub fn reflectance(mut self, reflectance: f32) -> Self {
        self.renderable
            .get_or_insert_with(Renderable::default)
            .reflectance = reflectance.clamp(0.0, 1.0);
        self
    }

    pub fn anchored(mut self) -> Self {
        self.body = None;
        self
    }

    pub fn dynamic(mut self) -> Self {
        self.body.get_or_insert_with(RigidBody::default);
        self
    }

    pub fn kinematic(mut self) -> Self {
        self.body = Some(RigidBody::kinematic());
        self
    }

    pub fn ghost(mut self) -> Self {
        if let Some(collider) = self.collider.as_mut() {
            collider.sensor = true;
        }
        self
    }

    pub fn visual_only(mut self) -> Self {
        self.collider = None;
        self.body = None;
        self
    }

    pub fn invisible(mut self) -> Self {
        self.renderable = None;
        self
    }

    pub fn can_touch(mut self, can_touch: bool) -> Self {
        if let Some(collider) = self.collider.as_mut() {
            collider.can_touch = can_touch;
        }
        self
    }

    pub fn can_query(mut self, can_query: bool) -> Self {
        if let Some(collider) = self.collider.as_mut() {
            collider.can_query = can_query;
        }
        self
    }

    pub fn collider(mut self, shape: ColliderShape, size: Vec3) -> Self {
        let mut collider = self.collider.take().unwrap_or_default();
        collider.source = crate::instance::object::ColliderSource::Primitive { shape, size };
        self.collider = Some(collider);
        self
    }

    pub fn shadowless(mut self) -> Self {
        if let Some(renderable) = self.renderable.as_mut() {
            renderable.cast_shadow = false;
        }
        self
    }

    pub fn massless(mut self) -> Self {
        if let Some(collider) = self.collider.as_mut() {
            collider.massless = true;
        }
        self
    }

    pub fn with(mut self, builtin: impl Into<BuiltinComponent>) -> Self {
        match builtin.into() {
            BuiltinComponent::Geometry(geometry) => self.geometry = Some(geometry),
            BuiltinComponent::Renderable(renderable) => self.renderable = Some(renderable),
            BuiltinComponent::Collider(collider) => self.collider = Some(collider),
            BuiltinComponent::RigidBody(body) => self.body = Some(*body),
            other => {
                self.extras.retain(|held| held.kind() != other.kind());
                self.extras.push(other);
            }
        }
        self
    }

    pub fn tagged(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(tag.into());
        self
    }

    pub fn child(mut self, child: impl ChildSpec + 'static) -> Self {
        self.children.push(Arc::new(child));
        self
    }
}

impl Spawn for ObjectSpec {
    type Class = Object;

    fn spawn_under<P: Class>(
        self,
        scene: &mut WorldEdit<'_>,
        parent: Handle<P>,
    ) -> Result<Handle<Object>, WorldError> {
        let handle = self.build(scene)?;
        scene.set_parent(handle, Some(parent))?;
        Ok(handle)
    }
}

impl ObjectSpec {
    pub fn make(self, scene: &mut WorldEdit<'_>) -> Result<Handle<Object>, WorldError> {
        scene.atomically(|scene| self.build(scene))
    }

    fn build(mut self, scene: &mut WorldEdit<'_>) -> Result<Handle<Object>, WorldError> {
        let tags = std::mem::take(&mut self.tags);
        let children = std::mem::take(&mut self.children);
        let handle = self.untagged(scene)?;
        for tag in tags {
            scene.instance_mut(handle)?.add_tag(tag)?;
        }
        spawn_children(scene, children, handle.id())?;
        Ok(handle)
    }

    fn untagged(self, scene: &mut WorldEdit<'_>) -> Result<Handle<Object>, WorldError> {
        let handle = scene.create_object(self.name.as_deref().unwrap_or("Object"), None)?;
        {
            let mut object = scene.object_mut(handle)?;
            for builtin in [
                self.geometry.map(BuiltinComponent::Geometry),
                self.renderable.map(BuiltinComponent::Renderable),
                self.collider.map(BuiltinComponent::Collider),
                self.body
                    .map(|body| BuiltinComponent::RigidBody(Box::new(body))),
            ]
            .into_iter()
            .flatten()
            .chain(self.extras)
            {
                object.add_builtin(builtin)?;
            }
            if let Some(transform) = self.transform {
                object.set_transform(transform)?;
            }
            if let Some(position) = self.position {
                object.set_position(position)?;
            }
        }
        Ok(handle)
    }
}

impl Object {
    pub fn recipe(recipe: crate::instance::object::Recipe) -> ObjectSpec {
        let object = recipe.object();
        object
            .kinds()
            .filter_map(|kind| object.get(kind))
            .fold(ObjectSpec::empty().named(recipe.key()), ObjectSpec::with)
    }

    pub fn empty() -> ObjectSpec {
        ObjectSpec::empty()
    }

    pub fn block() -> ObjectSpec {
        ObjectSpec::preset(Shape::Block)
    }

    pub fn ball(diameter: f32) -> ObjectSpec {
        ObjectSpec::preset(Shape::Ball).cube(diameter)
    }

    pub fn cylinder(length: f32, diameter: f32) -> ObjectSpec {
        ObjectSpec::preset(Shape::Cylinder).size(Vec3::new(length, diameter, diameter))
    }

    pub fn wedge() -> ObjectSpec {
        ObjectSpec::preset(Shape::Wedge)
    }

    pub fn corner_wedge() -> ObjectSpec {
        ObjectSpec::preset(Shape::CornerWedge)
    }

    pub fn truss() -> ObjectSpec {
        ObjectSpec::preset(Shape::Truss)
    }

    pub fn mesh() -> ObjectSpec {
        let mut spec = ObjectSpec::preset(Shape::Block);
        if let Some(geometry) = spec.geometry.as_mut() {
            geometry.source = crate::instance::object::GeometrySource::Asset(Box::default());
        }
        spec
    }

    pub fn collider(size: Vec3) -> ObjectSpec {
        ObjectSpec::empty().with(BuiltinComponent::Collider(Collider::primitive(
            ColliderShape::Box,
            size,
        )))
    }

    pub fn body() -> ObjectSpec {
        ObjectSpec::empty().dynamic()
    }
}

#[must_use = "an instance is made only when given to `scene.spawn`"]
pub struct Named<C> {
    name: String,
    tags: Vec<String>,
    components: Vec<BuiltinComponent>,
    children: Children,
    class: std::marker::PhantomData<C>,
}

impl<C> Clone for Named<C> {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            tags: self.tags.clone(),
            components: self.components.clone(),
            children: self.children.clone(),
            class: std::marker::PhantomData,
        }
    }
}

impl<C: Class> std::fmt::Debug for Named<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Named")
            .field("class", &C::NAME)
            .field("name", &self.name)
            .field("tags", &self.tags)
            .field("components", &self.components)
            .field("children", &self.children)
            .finish()
    }
}

impl<C> Named<C> {
    pub fn tagged(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(tag.into());
        self
    }

    pub fn with(mut self, builtin: impl Into<BuiltinComponent>) -> Self {
        let builtin = builtin.into();
        self.components.retain(|held| held.kind() != builtin.kind());
        self.components.push(builtin);
        self
    }

    pub fn child(mut self, child: impl ChildSpec + 'static) -> Self {
        self.children.push(Arc::new(child));
        self
    }
}

pub trait NamedClass: Class + Sized {
    fn named(name: impl Into<String>) -> Named<Self> {
        Named {
            name: name.into(),
            tags: Vec::new(),
            components: Vec::new(),
            children: Vec::new(),
            class: std::marker::PhantomData,
        }
    }
}

impl<C: Class> NamedClass for C {}

impl<C: Class> Spawn for Named<C> {
    type Class = C;

    fn spawn_under<P: Class>(
        self,
        scene: &mut WorldEdit<'_>,
        parent: Handle<P>,
    ) -> Result<Handle<C>, WorldError> {
        let handle: Handle<C> = scene.create(parent)?;
        scene.set_name(handle, &self.name)?;
        for tag in self.tags {
            scene.instance_mut(handle)?.add_tag(tag)?;
        }
        for builtin in self.components {
            scene.give(handle.id(), builtin)?;
        }
        spawn_children(scene, self.children, handle.id())?;
        Ok(handle)
    }
}
