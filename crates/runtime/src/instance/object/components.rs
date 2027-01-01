use std::sync::Arc;

use glam::Vec3;

use crate::enums::{
    MATERIAL_PLASTIC, MATERIAL_WATER, PhysicalProperties, RENDER_LAYER_DEFAULT,
    material_physical_properties,
};
use crate::instance::{GeometryComponent, InstanceId, SurfaceAppearanceComponent};

macro_rules! component_kinds {
    (
        object { $($object:ident),* $(,)? }
        gui { $($gui:ident),* $(,)? }
        environment { $($environment:ident),* $(,)? }
    ) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum ComponentKind {
            $($object,)*
            $($gui,)*
            $($environment,)*
        }

        impl ComponentKind {
            pub const COUNT: usize =
                [$(stringify!($object),)* $(stringify!($gui),)* $(stringify!($environment),)*].len();

            pub const ALL: [ComponentKind; Self::COUNT] = [$(Self::$object,)* $(Self::$gui,)* $(Self::$environment,)*];

            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$object => stringify!($object),)*
                    $(Self::$gui => stringify!($gui),)*
                    $(Self::$environment => stringify!($environment),)*
                }
            }

            pub fn saved_key(self) -> &'static str {
                match self {
                    $(Self::$object => concat!("@", stringify!($object)),)*
                    $(Self::$gui => concat!("@", stringify!($gui)),)*
                    $(Self::$environment => concat!("@", stringify!($environment)),)*
                }
            }

            pub fn environment(self) -> bool {
                matches!(self, $(Self::$environment)|*)
            }
        }
    };
}

component_kinds! {
    object {
        Geometry,
        Renderable,
        Collider,
        RigidBody,
        Climbable,
        Controllable,
        WalkMode,
        FallMode,
        SwimMode,
        ClimbMode,
        FlyMode,
        Trigger,
        CameraCollision,
        CameraRig,
        Follow,
        Orbit,
        ThirdPerson,
        FirstPerson,
        Dolly,
        LookAt,
        Composer,
        PanTilt,
        Confiner,
        CameraNoise,
        ImpulseSource,
        ImpulseListener,
        TargetGroup,
        GroupComposer,
        StateDrivenRig,
        LodGroup,
        Animator,
        NavArea,
        Clickable,
        ProximityPrompt,
        ParticleAttractor,
        EntitySpawner,
        FogVolume,
        ReflectionProbe,
        LightProbeVolume,
        DecalProjector,
        Volume,
        GravityField,
        Highlight,
        Movement,
        TrackedPose,
        Curve,
        FollowCurve,
        CurveMesh,
        CurveScatter,
        CurveTerrain,
        TerrainStamp,
        Water,
        Destructible,
        FarLook,
    }
    gui {
        Layout,
        Padding,
        Scale,
        SizeLimit,
        TextSizeLimit,
        AspectRatio,
        Corner,
        Stroke,
        Outline,
        Gradient,
        Shadow,
        InnerShadow,
        Backdrop,
        Line,
        Effect,
    }
    environment {
        Sky,
        Atmosphere,
        Clouds,
        Lightmaps,
        Bloom,
        Blur,
        ColorCorrection,
        ColorGrading,
        DepthOfField,
        SunRays,
        Vignette,
        ChromaticAberration,
        LensDistortion,
        FilmGrain,
        MotionBlur,
        LocalExposure,
        GlobalIllumination,
        LensFlare,
        Wetness,
        Snow,
        Fog,
    }
}

impl ComponentKind {
    pub const SAVED_PREFIX: &'static str = "@";

    pub fn gui(self) -> Option<crate::gui::GuiLayoutKind> {
        use crate::gui::GuiLayoutKind as G;
        Some(match self {
            Self::Layout => G::Layout,
            Self::Padding => G::Padding,
            Self::Scale => G::Scale,
            Self::SizeLimit => G::SizeConstraint,
            Self::TextSizeLimit => G::TextSizeConstraint,
            Self::AspectRatio => G::AspectRatioConstraint,
            Self::Corner => G::Corner,
            Self::Stroke => G::Stroke,
            Self::Outline => G::Outline,
            Self::Gradient => G::Gradient,
            Self::Shadow => G::Shadow,
            Self::InnerShadow => G::InnerShadow,
            Self::Backdrop => G::Backdrop,
            Self::Line => G::Line,
            Self::Effect => G::Effect,
            _ => return None,
        })
    }

    pub fn of_gui(kind: crate::gui::GuiLayoutKind) -> Self {
        use crate::gui::GuiLayoutKind as G;
        match kind {
            G::Layout => Self::Layout,
            G::Padding => Self::Padding,
            G::Scale => Self::Scale,
            G::SizeConstraint => Self::SizeLimit,
            G::TextSizeConstraint => Self::TextSizeLimit,
            G::AspectRatioConstraint => Self::AspectRatio,
            G::Corner => Self::Corner,
            G::Stroke => Self::Stroke,
            G::Outline => Self::Outline,
            G::Gradient => Self::Gradient,
            G::Shadow => Self::Shadow,
            G::InnerShadow => Self::InnerShadow,
            G::Backdrop => Self::Backdrop,
            G::Line => Self::Line,
            G::Effect => Self::Effect,
        }
    }

    pub fn post_effect(self) -> bool {
        self.environment()
            && !matches!(
                self,
                Self::Sky | Self::Atmosphere | Self::Clouds | Self::Lightmaps
            )
    }

    pub fn on_object(self) -> bool {
        self.gui().is_none() && !self.environment()
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    pub fn from_saved_key(key: &str) -> Option<Self> {
        Self::from_name(key.strip_prefix(Self::SAVED_PREFIX)?)
    }

    #[inline]
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn requires(self) -> &'static [ComponentKind] {
        self.info().needs
    }
}

impl Collider {
    pub fn needs_geometry(&self) -> bool {
        matches!(self.source, ColliderSource::FromGeometry { .. })
    }
}

macro_rules! builtin_components {
    (
        plain { $($plain:ident),* $(,)? }
        boxed { $($boxed:ident($boxed_ty:ty)),* $(,)? }
    ) => {
        #[derive(Clone, Debug, PartialEq)]
        pub enum BuiltinComponent {
            $($plain($plain),)*
            $($boxed(Box<$boxed_ty>),)*
            Gui(Box<crate::gui::GuiLayoutComponent>),
            Environment(Box<crate::instance::EnvironmentComponent>),
        }

        $(impl From<$plain> for BuiltinComponent {
            fn from(value: $plain) -> Self {
                Self::$plain(value)
            }
        })*
        $(impl From<$boxed_ty> for BuiltinComponent {
            fn from(value: $boxed_ty) -> Self {
                Self::$boxed(Box::new(value))
            }
        })*
        impl From<crate::gui::GuiLayoutComponent> for BuiltinComponent {
            fn from(value: crate::gui::GuiLayoutComponent) -> Self {
                Self::Gui(Box::new(value))
            }
        }
        impl From<crate::instance::EnvironmentComponent> for BuiltinComponent {
            fn from(value: crate::instance::EnvironmentComponent) -> Self {
                Self::Environment(Box::new(value))
            }
        }

        impl BuiltinComponent {
            pub fn kind(&self) -> ComponentKind {
                match self {
                    $(Self::$plain(_) => ComponentKind::$plain,)*
                    $(Self::$boxed(_) => ComponentKind::$boxed,)*
                    Self::Gui(c) => ComponentKind::of_gui(c.kind),
                    Self::Environment(c) => c.kind(),
                }
            }

            pub fn default_of(kind: ComponentKind) -> Self {
                match kind {
                    $(ComponentKind::$plain => Self::$plain($plain::default()),)*
                    $(ComponentKind::$boxed => Self::$boxed(Box::default()),)*
                    kind if kind.environment() => Self::Environment(Box::new(
                        crate::instance::EnvironmentComponent::new(
                            crate::instance::Environment::default_of(kind)
                                .expect("an environment kind has a default"),
                        ),
                    )),
                    gui => Self::Gui(Box::new(crate::gui::GuiLayoutComponent::new(
                        gui.gui().expect("the rest are GUI kinds"),
                    ))),
                }
            }

            pub fn stamp(&self) -> u64 {
                match self {
                    $(Self::$plain(c) => c.stamp,)*
                    $(Self::$boxed(c) => c.stamp,)*
                    Self::Gui(c) => c.stamp,
                    Self::Environment(c) => c.stamp,
                }
            }

            pub fn set_stamp(&mut self, stamp: u64) {
                match self {
                    $(Self::$plain(c) => c.stamp = stamp,)*
                    $(Self::$boxed(c) => c.stamp = stamp,)*
                    Self::Gui(c) => c.stamp = stamp,
                    Self::Environment(c) => c.stamp = stamp,
                }
            }
        }
    };
}

builtin_components! {
    plain {
        Geometry,
        Renderable,
        Collider,
        Climbable,
        Controllable,
        WalkMode,
        FallMode,
        SwimMode,
        ClimbMode,
        FlyMode,
        Trigger,
        CameraCollision,
        CameraRig,
        Follow,
        Orbit,
        ThirdPerson,
        FirstPerson,
        Dolly,
        LookAt,
        Composer,
        PanTilt,
        Confiner,
        CameraNoise,
        ImpulseSource,
        ImpulseListener,
        TrackedPose,
        TargetGroup,
        GroupComposer,
        StateDrivenRig,
        LodGroup,
        Animator,
        Highlight,
        GravityField,
        Clickable,
        ProximityPrompt,
        ParticleAttractor,
        EntitySpawner,
        FogVolume,
        ReflectionProbe,
        LightProbeVolume,
        DecalProjector,
        Volume,
        NavArea,
        Curve,
        FollowCurve,
        CurveMesh,
        CurveScatter,
        CurveTerrain,
        TerrainStamp,
        Water,
        Destructible,
        FarLook,
    }
    boxed {
        RigidBody(RigidBody),
        Movement(crate::instance::MovementComponent),
    }
}

impl BuiltinComponent {
    pub fn needs(&self) -> impl Iterator<Item = ComponentKind> + '_ {
        let geometry = matches!(self, Self::Collider(collider) if collider.needs_geometry());
        self.kind()
            .requires()
            .iter()
            .copied()
            .chain(geometry.then_some(ComponentKind::Geometry))
    }

    pub fn default_on(kind: ComponentKind, object: &super::ObjectComponent) -> Self {
        match kind {
            ComponentKind::Collider if object.geometry.is_none() => {
                Self::Collider(Collider::primitive(ColliderShape::Box, Vec3::ONE))
            }
            kind => Self::default_of(kind),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Shape {
    Ball = 0,
    #[default]
    Block = 1,
    Cylinder = 2,
    Wedge = 3,
    CornerWedge = 4,

    Truss = 5,
    Prism = 6,
    Pyramid = 7,
    Ramp = 8,
    InvertedRamp = 9,
}

impl Shape {
    pub const ALL: [Shape; 10] = [
        Shape::Ball,
        Shape::Block,
        Shape::Cylinder,
        Shape::Wedge,
        Shape::CornerWedge,
        Shape::Truss,
        Shape::Prism,
        Shape::Pyramid,
        Shape::Ramp,
        Shape::InvertedRamp,
    ];

    pub fn from_wire_id(value: u8) -> Self {
        Self::ALL
            .into_iter()
            .find(|shape| *shape as u8 == value)
            .unwrap_or(Self::Block)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Ball => "Ball",
            Self::Block => "Block",
            Self::Cylinder => "Cylinder",
            Self::Wedge => "Wedge",
            Self::CornerWedge => "CornerWedge",
            Self::Truss => "Truss",
            Self::Prism => "Prism",
            Self::Pyramid => "Pyramid",
            Self::Ramp => "Ramp",
            Self::InvertedRamp => "InvertedRamp",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|shape| shape.name() == name)
    }

    pub fn volume(self, size: Vec3) -> f32 {
        let box_volume = size.x * size.y * size.z;
        match self {
            Self::Block | Self::Truss => box_volume,
            Self::Ball => {
                let radius = size.max_element() * 0.5;
                (4.0 / 3.0) * std::f32::consts::PI * radius.powi(3)
            }
            Self::Cylinder => {
                let radius = size.y.max(size.z) * 0.5;
                std::f32::consts::PI * radius.powi(2) * size.x
            }
            Self::Wedge | Self::Prism | Self::Ramp | Self::InvertedRamp => box_volume * 0.5,
            Self::CornerWedge | Self::Pyramid => box_volume / 3.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    pub stamp: u64,
    pub size: Vec3,
    pub source: GeometrySource,
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            stamp: 0,
            size: Vec3::ONE,
            source: GeometrySource::Primitive(Shape::Block),
        }
    }
}

pub const MESH_SHAPE_REFUSAL: &str = "cannot set Shape on mesh Geometry; edit it with GetMesh()";

#[derive(Clone, Debug, PartialEq)]
pub enum GeometrySource {
    Primitive(Shape),
    Mesh(Box<GeometryComponent>),
    Asset(Box<MeshAsset>),
}

impl GeometrySource {
    pub fn shape(&self) -> Option<Shape> {
        match self {
            Self::Primitive(shape) => Some(*shape),
            _ => None,
        }
    }

    pub fn mesh(&self) -> Option<&GeometryComponent> {
        match self {
            Self::Mesh(mesh) => Some(mesh),
            _ => None,
        }
    }

    pub fn mesh_mut(&mut self) -> Option<&mut GeometryComponent> {
        match self {
            Self::Mesh(mesh) => Some(mesh),
            _ => None,
        }
    }

    pub fn asset(&self) -> Option<&MeshAsset> {
        match self {
            Self::Asset(asset) => Some(asset),
            _ => None,
        }
    }

    pub fn source_name(&self) -> &'static str {
        match self {
            Self::Primitive(_) => "Primitive",
            Self::Mesh(_) => "Mesh",
            Self::Asset(_) => "Asset",
        }
    }
}

impl Geometry {
    pub fn primitive(shape: Shape, size: Vec3) -> Self {
        Self {
            stamp: 0,
            size,
            source: GeometrySource::Primitive(shape),
        }
    }

    pub fn block(size: Vec3) -> Self {
        Self::primitive(Shape::Block, size)
    }

    pub fn ball(diameter: f32) -> Self {
        Self::primitive(Shape::Ball, Vec3::splat(diameter))
    }

    pub fn cylinder(length: f32, diameter: f32) -> Self {
        Self::primitive(Shape::Cylinder, Vec3::new(length, diameter, diameter))
    }

    pub fn wedge(size: Vec3) -> Self {
        Self::primitive(Shape::Wedge, size)
    }

    pub fn shape(&self) -> Option<Shape> {
        self.source.shape()
    }

    pub fn volume(&self) -> f32 {
        match &self.source {
            GeometrySource::Primitive(shape) => shape.volume(self.size),
            GeometrySource::Mesh(mesh) => mesh
                .volume_for(self.size)
                .unwrap_or(self.size.x * self.size.y * self.size.z),
            GeometrySource::Asset(_) => self.size.x * self.size.y * self.size.z,
        }
    }

    pub fn collision_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = rustc_hash::FxHasher::default();
        self.size.to_array().map(f32::to_bits).hash(&mut hasher);
        match &self.source {
            GeometrySource::Primitive(shape) => (0u8, *shape as u8).hash(&mut hasher),
            GeometrySource::Mesh(mesh) => (1u8, mesh.collision_key()).hash(&mut hasher),
            GeometrySource::Asset(asset) => {
                2u8.hash(&mut hasher);
                asset.asset.hash(&mut hasher);
                asset.offset.to_array().map(f32::to_bits).hash(&mut hasher);
                asset.scale.to_array().map(f32::to_bits).hash(&mut hasher);
            }
        }
        hasher.finish()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshAsset {
    pub asset: String,
    pub offset: Vec3,
    pub scale: Vec3,
}

impl Default for MeshAsset {
    fn default() -> Self {
        Self {
            asset: String::new(),
            offset: Vec3::ZERO,
            scale: Vec3::ONE,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Renderable {
    pub stamp: u64,
    pub color: [f32; 4],
    pub material: u8,
    pub visible: bool,
    pub transparency: f32,
    pub reflectance: f32,
    pub cast_shadow: bool,
    pub render_layer: u8,
    pub visibility_mask: u32,
    pub material_asset: Option<Arc<str>>,
    pub material_variant: Option<Arc<str>>,

    pub texture: Option<Arc<str>>,
    pub vertex_color: [f32; 3],
    pub surface: Option<Box<SurfaceAppearanceComponent>>,
    pub lightmap_scale: f32,
    pub hidden_bones: Option<Arc<str>>,
}

impl Default for Renderable {
    fn default() -> Self {
        Self {
            stamp: 0,
            color: [0.37, 0.37, 0.37, 1.0],
            material: MATERIAL_PLASTIC,
            visible: true,
            transparency: 0.0,
            reflectance: 0.0,
            cast_shadow: true,
            render_layer: RENDER_LAYER_DEFAULT,
            visibility_mask: 1,
            material_asset: None,
            material_variant: None,
            lightmap_scale: 1.0,
            hidden_bones: None,
            texture: None,
            vertex_color: [1.0; 3],
            surface: None,
        }
    }
}

impl Renderable {
    pub fn hidden_bones(&self) -> impl Iterator<Item = &str> {
        self.hidden_bones
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }

    pub fn material_asset(&self) -> &str {
        self.material_asset.as_deref().unwrap_or("")
    }

    pub fn material_variant(&self) -> &str {
        self.material_variant.as_deref().unwrap_or("")
    }

    pub fn texture(&self) -> &str {
        self.texture.as_deref().unwrap_or("")
    }

    pub fn invisible(&self) -> bool {
        self.transparency >= 1.0
    }

    pub fn wear_baked(&mut self, maps: &[(String, String)]) {
        self.color = [1.0, 1.0, 1.0, self.color[3]];
        self.texture = None;
        self.material_variant = None;
        let surface = self.surface.get_or_insert_with(Default::default);
        for name in [
            "ColorMap",
            "NormalMap",
            "MetalnessMap",
            "RoughnessMap",
            "EmissiveMask",
            "OcclusionMap",
            "MetallicRoughnessMap",
        ] {
            if let Some(held) = surface.map_mut(name) {
                held.clear();
            }
        }
        for (map, image) in maps {
            if let Some(held) = surface.map_mut(map) {
                held.clone_from(image);
            }
        }
        surface.color = [1.0; 3];
        surface.roughness = 1.0;
        surface.metalness = 1.0;
        surface.normal_scale = 1.0;
        surface.occlusion_strength = 1.0;
    }
}

pub fn optional_text(text: &str) -> Option<Arc<str>> {
    (!text.is_empty()).then(|| Arc::from(text))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ColliderShape {
    #[default]
    Box = 0,
    Ball = 1,
    Capsule = 2,
    Cylinder = 3,
    Wedge = 4,
}

impl ColliderShape {
    pub const ALL: [ColliderShape; 5] = [
        Self::Box,
        Self::Ball,
        Self::Capsule,
        Self::Cylinder,
        Self::Wedge,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Box => "Box",
            Self::Ball => "Ball",
            Self::Capsule => "Capsule",
            Self::Cylinder => "Cylinder",
            Self::Wedge => "Wedge",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|shape| shape.name() == name)
    }

    pub fn from_wire_id(value: u8) -> Self {
        Self::ALL
            .into_iter()
            .find(|shape| *shape as u8 == value)
            .unwrap_or_default()
    }

    pub fn volume(self, size: Vec3) -> f32 {
        let box_volume = size.x * size.y * size.z;
        match self {
            Self::Box => box_volume,
            Self::Ball => {
                let radius = size.max_element() * 0.5;
                (4.0 / 3.0) * std::f32::consts::PI * radius.powi(3)
            }
            Self::Capsule => {
                let radius = size.x.min(size.z) * 0.5;
                let length = (size.y - 2.0 * radius).max(0.0);
                std::f32::consts::PI * radius.powi(2) * length
                    + (4.0 / 3.0) * std::f32::consts::PI * radius.powi(3)
            }
            Self::Cylinder => {
                let radius = size.x.min(size.z) * 0.5;
                std::f32::consts::PI * radius.powi(2) * size.y
            }
            Self::Wedge => box_volume * 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Fidelity {
    #[default]
    Exact = 0,
    Box = 1,
    Hull = 2,
}

impl Fidelity {
    pub const ALL: [Fidelity; 3] = [Self::Exact, Self::Box, Self::Hull];

    pub fn name(self) -> &'static str {
        match self {
            Self::Exact => "Exact",
            Self::Box => "Box",
            Self::Hull => "Hull",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|fidelity| fidelity.name() == name)
    }

    pub fn from_wire_id(value: u8) -> Self {
        Self::ALL
            .into_iter()
            .find(|fidelity| *fidelity as u8 == value)
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColliderSource {
    Primitive { shape: ColliderShape, size: Vec3 },
    FromGeometry { fidelity: Fidelity },
}

impl Default for ColliderSource {
    fn default() -> Self {
        Self::FromGeometry {
            fidelity: Fidelity::Exact,
        }
    }
}

impl ColliderSource {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Primitive { .. } => "Primitive",
            Self::FromGeometry { .. } => "FromGeometry",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Collider {
    pub stamp: u64,
    pub enabled: bool,
    pub source: ColliderSource,
    pub sensor: bool,
    pub can_query: bool,
    pub can_touch: bool,
    pub massless: bool,
    pub material: u8,
    pub custom_physical_properties: Option<PhysicalProperties>,
    pub collision_group: Option<Arc<str>>,
    pub surface_velocity: Vec3,
}

impl Default for Collider {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            source: ColliderSource::default(),
            sensor: false,
            can_query: true,
            can_touch: true,
            massless: false,
            material: MATERIAL_PLASTIC,
            custom_physical_properties: None,
            collision_group: None,
            surface_velocity: Vec3::ZERO,
        }
    }
}

impl Collider {
    pub fn primitive(shape: ColliderShape, size: Vec3) -> Self {
        Self {
            source: ColliderSource::Primitive { shape, size },
            ..Self::default()
        }
    }

    pub fn from_geometry() -> Self {
        Self::default()
    }

    pub fn boxed(size: Vec3) -> Self {
        Self::primitive(ColliderShape::Box, size)
    }

    pub fn ball(diameter: f32) -> Self {
        Self::primitive(ColliderShape::Ball, Vec3::splat(diameter))
    }

    pub fn sensor() -> Self {
        Self::default().as_sensor()
    }

    pub fn as_sensor(mut self) -> Self {
        self.sensor = true;
        self
    }

    pub fn group(mut self, group: impl Into<Arc<str>>) -> Self {
        self.collision_group = Some(group.into());
        self
    }

    pub fn physical_properties(&self) -> PhysicalProperties {
        self.custom_physical_properties
            .unwrap_or_else(|| material_physical_properties(self.material))
    }

    pub fn collision_group_name(&self) -> &str {
        self.collision_group.as_deref().unwrap_or("Default")
    }

    pub fn is_water(&self) -> bool {
        self.material == MATERIAL_WATER
    }

    pub fn is_solid(&self) -> bool {
        self.enabled && !self.sensor && !self.is_water()
    }

    pub fn is_active(&self) -> bool {
        self.enabled && (!self.sensor || self.can_touch || self.can_query || self.is_water())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum BodyMode {
    #[default]
    Dynamic = 0,
    Kinematic = 1,
}

impl BodyMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Dynamic => "Dynamic",
            Self::Kinematic => "Kinematic",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Dynamic, Self::Kinematic]
            .into_iter()
            .find(|mode| mode.name() == name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum KinematicTarget {
    #[default]
    World = 0,
    Parent = 1,
    Rig = 2,
}

impl KinematicTarget {
    pub fn name(self) -> &'static str {
        match self {
            Self::World => "World",
            Self::Parent => "Parent",
            Self::Rig => "Rig",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::World, Self::Parent, Self::Rig]
            .into_iter()
            .find(|target| target.name() == name)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NetworkOwner {
    #[default]
    Server,
    Player(i64),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NetworkOwnershipRule {
    #[default]
    Automatic,
    Manual,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RigidBody {
    pub stamp: u64,
    pub mode: BodyMode,
    pub target: KinematicTarget,
    pub parent_offset: super::Pose,
    pub linear_velocity: Vec3,
    pub angular_velocity: Vec3,
    pub gravity_scale: f32,
    pub mass: Option<f32>,
    pub massless: bool,
    pub network_owner: NetworkOwner,
    pub ownership_rule: NetworkOwnershipRule,
    pub owner_cooldown: f32,
    pub authority_epoch: u32,
}

impl Default for RigidBody {
    fn default() -> Self {
        Self {
            stamp: 0,
            mode: BodyMode::Dynamic,
            target: KinematicTarget::World,
            parent_offset: super::Pose::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            gravity_scale: 1.0,
            mass: None,
            massless: false,
            network_owner: NetworkOwner::Server,
            ownership_rule: NetworkOwnershipRule::Automatic,
            owner_cooldown: 0.0,
            authority_epoch: 0,
        }
    }
}

impl RigidBody {
    pub fn dynamic() -> Self {
        Self::default()
    }

    pub fn kinematic() -> Self {
        Self {
            mode: BodyMode::Kinematic,
            ..Self::default()
        }
    }

    pub fn mass(mut self, mass: f32) -> Self {
        self.mass = Some(mass);
        self
    }

    pub fn gravity_scale(mut self, scale: f32) -> Self {
        self.gravity_scale = finite_gravity_scale(scale);
        self
    }

    pub fn velocity(mut self, velocity: Vec3) -> Self {
        self.linear_velocity = velocity;
        self
    }

    pub fn rig_driven(&self) -> bool {
        self.mode == BodyMode::Kinematic && self.target == KinematicTarget::Rig
    }
}

pub fn finite_gravity_scale(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-64.0, 64.0)
    } else {
        1.0
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Climbable {
    pub stamp: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WalkMode {
    pub stamp: u64,
    pub walk_speed: f32,
    pub acceleration: f32,
    pub deceleration: f32,
    pub responsiveness: f32,
    pub step_height: f32,
    pub max_slope_angle: f32,
    pub floor_snap: f32,
    pub coyote_time: f32,
    pub auto_jump: bool,
    pub root_motion: bool,
}

impl Default for WalkMode {
    fn default() -> Self {
        Self {
            stamp: 0,
            walk_speed: crate::world::DEFAULT_WALK_SPEED,
            acceleration: 140.0,
            deceleration: 140.0,
            responsiveness: 150.0,
            step_height: 0.7,
            max_slope_angle: 89.0,
            floor_snap: 0.4,
            coyote_time: 0.125,
            auto_jump: true,
            root_motion: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FallMode {
    pub stamp: u64,
    pub jump_height: f32,
    pub air_acceleration: f32,
    pub air_jumps: u32,
    pub jump_buffer: f32,
    pub gravity_scale: f32,
}

impl Default for FallMode {
    fn default() -> Self {
        Self {
            stamp: 0,
            jump_height: crate::world::DEFAULT_JUMP_HEIGHT,
            air_acceleration: 40.0,
            air_jumps: 0,
            jump_buffer: 0.0,
            gravity_scale: crate::world::CHARACTER_GRAVITY_SCALE,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SwimMode {
    pub stamp: u64,
    pub speed: f32,
    pub acceleration: f32,
    pub vertical_acceleration: f32,
    pub responsiveness: f32,
    pub depth: f32,
}

impl Default for SwimMode {
    fn default() -> Self {
        Self {
            stamp: 0,
            speed: 1.0,
            acceleration: 28.0,
            vertical_acceleration: 17.0,
            responsiveness: 35.0,
            depth: 0.3,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClimbMode {
    pub stamp: u64,
    pub speed: f32,
    pub reach: f32,
    pub engage: f32,
}

impl Default for ClimbMode {
    fn default() -> Self {
        Self {
            stamp: 0,
            speed: 0.7,
            reach: 0.21,
            engage: 0.5,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlyMode {
    pub stamp: u64,
    pub active: bool,
    pub speed: f32,
    pub acceleration: f32,
}

impl Default for FlyMode {
    fn default() -> Self {
        Self {
            stamp: 0,
            active: false,
            speed: 16.0,
            acceleration: 40.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trigger {
    pub stamp: u64,
    pub enabled: bool,
    pub below: bool,
}

impl Default for Trigger {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            below: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CameraCollision {
    pub stamp: u64,
    pub radius: f32,
    pub damping: f32,
}

impl Default for CameraCollision {
    fn default() -> Self {
        Self {
            stamp: 0,
            radius: 0.2,
            damping: 0.3,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CameraRig {
    pub stamp: u64,
    pub enabled: bool,
    pub priority: i32,
    pub channels: i32,
    pub field_of_view: f32,
    pub blend_time: f32,
    pub blend_style: u8,
    pub update_always: bool,
}

impl Default for CameraRig {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            priority: 10,
            channels: 1,
            field_of_view: 70.0,
            blend_time: -1.0,
            blend_style: 0,
            update_always: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Follow {
    pub stamp: u64,
    pub target: Option<InstanceId>,
    pub offset: Vec3,
    pub in_target_space: bool,
    pub damping: f32,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            stamp: 0,
            target: None,
            offset: Vec3::new(0.0, 2.0, 6.0),
            in_target_space: true,
            damping: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Orbit {
    pub stamp: u64,
    pub target: Option<InstanceId>,
    pub distance: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub height: f32,
    pub damping: f32,
    pub zoom_action: String,
    pub first_person_below: f32,
    pub zoom_damping: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            stamp: 0,
            target: None,
            distance: 12.5,
            min_distance: 0.5,
            max_distance: 100.0,
            yaw: 0.0,
            pitch: -17.0,
            height: 1.26,
            damping: 0.0,
            zoom_action: String::new(),
            first_person_below: 0.0,
            zoom_damping: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThirdPerson {
    pub stamp: u64,
    pub target: Option<InstanceId>,
    pub distance: f32,
    pub shoulder_offset: Vec3,
    pub damping: f32,
}

impl Default for ThirdPerson {
    fn default() -> Self {
        Self {
            stamp: 0,
            target: None,
            distance: 4.0,
            shoulder_offset: Vec3::new(0.6, 1.6, 0.0),
            damping: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FirstPerson {
    pub stamp: u64,
    pub target: Option<InstanceId>,
    pub height: f32,
}

impl Default for FirstPerson {
    fn default() -> Self {
        Self {
            stamp: 0,
            target: None,
            height: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Curve {
    pub stamp: u64,
    shape: Arc<asterune_geometry::Curve>,
    table: Arc<std::sync::OnceLock<asterune_geometry::CurveTable>>,
    fingerprint: Arc<std::sync::OnceLock<u64>>,
}

impl PartialEq for Curve {
    fn eq(&self, other: &Self) -> bool {
        self.stamp == other.stamp && self.shape == other.shape
    }
}

impl Default for Curve {
    fn default() -> Self {
        Self::of(asterune_geometry::Curve::new(
            asterune_geometry::CurveKind::CatmullRom,
            false,
            vec![
                asterune_geometry::CurvePoint::at(Vec3::new(-4.0, 0.0, 0.0)),
                asterune_geometry::CurvePoint::at(Vec3::new(0.0, 0.0, -3.0)),
                asterune_geometry::CurvePoint::at(Vec3::new(4.0, 0.0, 0.0)),
            ],
        ))
    }
}

impl Curve {
    pub const MAX_POINTS: usize = 4096;

    pub fn of(mut shape: asterune_geometry::Curve) -> Self {
        shape.points.truncate(Self::MAX_POINTS);
        for point in &mut shape.points {
            if !point.position.is_finite() {
                point.position = Vec3::ZERO;
            }
            if !point.handle_in.is_finite() {
                point.handle_in = Vec3::ZERO;
            }
            if !point.handle_out.is_finite() {
                point.handle_out = Vec3::ZERO;
            }
            point.roll = if point.roll.is_finite() {
                point.roll
            } else {
                0.0
            };
            point.scale = if point.scale.is_finite() {
                point.scale.max(0.0)
            } else {
                1.0
            };
            point.data = if point.data.is_finite() {
                point.data
            } else {
                0.0
            };
        }
        Self {
            stamp: 0,
            shape: Arc::new(shape),
            table: Arc::default(),
            fingerprint: Arc::default(),
        }
    }

    pub fn through(points: impl IntoIterator<Item = Vec3>) -> Self {
        Self::of(asterune_geometry::Curve::new(
            asterune_geometry::CurveKind::CatmullRom,
            false,
            points
                .into_iter()
                .map(asterune_geometry::CurvePoint::at)
                .collect(),
        ))
    }

    pub fn shape(&self) -> &asterune_geometry::Curve {
        &self.shape
    }

    pub fn set_shape(&mut self, shape: asterune_geometry::Curve) {
        let stamp = self.stamp;
        *self = Self::of(shape);
        self.stamp = stamp;
    }

    pub fn edit(&mut self, change: impl FnOnce(&mut asterune_geometry::Curve)) {
        let mut shape = (*self.shape).clone();
        change(&mut shape);
        self.set_shape(shape);
    }

    pub fn is_bezier(&self) -> bool {
        self.shape.kind == asterune_geometry::CurveKind::Bezier
    }

    pub fn table(&self) -> &asterune_geometry::CurveTable {
        self.table.get_or_init(|| self.shape.table())
    }

    pub fn fingerprint(&self) -> u64 {
        *self.fingerprint.get_or_init(|| {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            let shape = &*self.shape;
            (shape.closed, self.is_bezier()).hash(&mut hasher);
            for point in &shape.points {
                for value in point
                    .position
                    .to_array()
                    .into_iter()
                    .chain(point.handle_in.to_array())
                    .chain(point.handle_out.to_array())
                    .chain([point.roll, point.scale, point.data])
                {
                    value.to_bits().hash(&mut hasher);
                }
            }
            hasher.finish()
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CurveMesh {
    pub stamp: u64,
    pub curve: Option<InstanceId>,
    pub profile: u8,
    pub width: f32,
    pub height: f32,
    pub sides: u32,
    pub spacing: f32,
    pub texture_length: f32,
    pub built: u64,
}

impl Default for CurveMesh {
    fn default() -> Self {
        let sweep = asterune_geometry::Sweep::default();
        Self {
            stamp: 0,
            curve: None,
            profile: 0,
            width: sweep.width,
            height: sweep.height,
            sides: sweep.sides,
            spacing: sweep.spacing,
            texture_length: sweep.texture_length,
            built: 0,
        }
    }
}

impl CurveMesh {
    pub const PROFILES: [&'static str; 5] = ["Road", "Pipe", "Rail", "Wall", "Fence"];

    pub fn of(profile: u8) -> Self {
        let (width, height) = match profile {
            1 => (0.6, 0.6),
            2 => (1.5, 0.15),
            3 => (0.3, 3.0),
            4 => (0.12, 1.2),
            _ => (4.0, 0.2),
        };
        Self {
            profile: profile.min(4),
            width,
            height,
            ..Self::default()
        }
    }

    pub fn sweep(&self) -> asterune_geometry::Sweep {
        use asterune_geometry::SweepProfile as P;
        asterune_geometry::Sweep {
            profile: match self.profile {
                1 => P::Pipe,
                2 => P::Rail,
                3 => P::Wall,
                4 => P::Fence,
                _ => P::Road,
            },
            width: self.width,
            height: self.height,
            sides: self.sides,
            spacing: self.spacing,
            texture_length: self.texture_length,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CurveScatter {
    pub stamp: u64,
    pub curve: Option<InstanceId>,
    pub template: Option<InstanceId>,
    pub spacing: f32,
    pub jitter: f32,
    pub spread: f32,
    pub align: bool,
    pub turn: f32,
    pub seed: u32,
    pub offset: Vec3,
    pub stretch: bool,
    pub built: u64,
    pub cloned: u64,
}

impl Default for CurveScatter {
    fn default() -> Self {
        Self {
            stamp: 0,
            curve: None,
            template: None,
            spacing: 4.0,
            jitter: 0.0,
            spread: 0.0,
            align: true,
            turn: 0.0,
            seed: 1,
            offset: Vec3::ZERO,
            stretch: false,
            built: 0,
            cloned: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CurveTerrain {
    pub stamp: u64,
    pub enabled: bool,
    pub curve: Option<InstanceId>,
    pub mode: u8,
    pub width: f32,
    pub depth: f32,
    pub shoulder: f32,
    pub material: u8,
    pub layer: String,
    pub softness: f32,
    pub breakup: f32,
    pub order: i32,
}

impl Default for CurveTerrain {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            curve: None,
            mode: 0,
            width: 6.0,
            depth: 2.0,
            shoulder: 3.0,
            material: crate::enums::MATERIALS
                .iter()
                .position(|(name, _)| *name == "Asphalt")
                .unwrap_or(0) as u8,
            layer: String::new(),
            softness: 0.0,
            breakup: 0.0,
            order: 0,
        }
    }
}

impl CurveTerrain {
    pub const MODES: [&'static str; 5] = ["Flatten", "Carve", "Raise", "Paint", "Tunnel"];
    pub const WIDEST: f32 = 1000.0;

    pub fn radius(&self) -> f32 {
        (self.width * 0.5).max(0.5)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainStamp {
    pub stamp: u64,
    pub enabled: bool,
    pub shape: u8,
    pub image: String,
    pub size: Vec3,
    pub mode: u8,
    pub falloff: f32,
    pub seed: u32,
    pub material: u8,
    pub layer: String,
    pub bare_slope: f32,
    pub order: i32,
}

impl Default for TerrainStamp {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            shape: Self::HILL,
            image: String::new(),
            size: Vec3::new(120.0, 24.0, 120.0),
            mode: 0,
            falloff: 0.25,
            seed: 1,
            material: crate::enums::MATERIALS
                .iter()
                .position(|(name, _)| *name == "Rock")
                .unwrap_or(0) as u8,
            layer: String::new(),
            bare_slope: 36.0,
            order: 0,
        }
    }
}

impl TerrainStamp {
    pub const HILL: u8 = 0;
    pub const MOUNTAIN: u8 = 1;
    pub const IMAGE: u8 = 5;
    pub const WIDEST: f32 = 16_384.0;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Water {
    pub stamp: u64,
    pub enabled: bool,
    pub form: WaterForm,
    pub curve: Option<InstanceId>,
    pub width: f32,
    pub depth: f32,
    pub bank: f32,
    pub bed: u8,
    pub bed_layer: String,
    pub speed: f32,
    pub reach: f32,
    pub live: bool,
    pub sound_volume: f32,
    pub look: asterune_game_protocol::WaterLook,
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[repr(u8)]
pub enum WaterForm {
    #[default]
    Lake,
    River,
    Sea,
    Pool,
}

impl WaterForm {
    pub fn from_token(token: u32) -> Self {
        match token {
            1 => Self::River,
            2 => Self::Sea,
            3 => Self::Pool,
            _ => Self::Lake,
        }
    }

    pub fn uses(self, field: &str) -> bool {
        match field {
            "Width" | "Depth" | "Speed" | "Bank" | "BedMaterial" | "BedLayer" | "Curve" => {
                self == Self::River
            }
            "Reach" => self == Self::Lake,
            "Live" => matches!(self, Self::Lake | Self::River),
            _ => true,
        }
    }
}

impl Default for Water {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            form: WaterForm::Lake,
            curve: None,
            width: 10.0,
            depth: 1.5,
            bank: 4.0,
            bed: crate::enums::MATERIALS
                .iter()
                .position(|(name, _)| *name == "Ground")
                .unwrap_or(0) as u8,
            bed_layer: String::new(),
            speed: 1.5,
            reach: 200.0,
            live: false,
            sound_volume: 1.0,
            look: asterune_game_protocol::WaterLook::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Destructible {
    pub stamp: u64,
    pub pattern: u8,
    pub pieces: u32,
    pub seed: u32,
    pub inside_color: [f32; 3],
    pub inside_material: u8,
    pub inside_texture: Option<Arc<str>>,
    pub strength: f32,
    pub damage_radius: f32,
    pub break_on_impact: bool,
    pub collapse: bool,
    pub debris_lifetime: f32,
    pub max_debris: u32,
}

impl Destructible {
    pub const MAX_PIECES: u32 = 512;
}

#[derive(Clone, Debug, PartialEq)]
pub struct FarLook {
    pub stamp: u64,
    pub from_level: u8,
    pub color_map: Option<Arc<str>>,
    pub normal_map: Option<Arc<str>>,
    pub roughness_map: Option<Arc<str>>,
    pub metalness_map: Option<Arc<str>>,
    pub occlusion_map: Option<Arc<str>>,
    pub emissive_mask: Option<Arc<str>>,
}

impl FarLook {
    pub fn maps(&self) -> Vec<(String, String)> {
        [
            ("ColorMap", &self.color_map),
            ("NormalMap", &self.normal_map),
            ("RoughnessMap", &self.roughness_map),
            ("MetalnessMap", &self.metalness_map),
            ("OcclusionMap", &self.occlusion_map),
            ("EmissiveMask", &self.emissive_mask),
        ]
        .into_iter()
        .filter_map(|(name, image)| Some((name.to_owned(), image.as_deref()?.to_owned())))
        .collect()
    }

    pub fn from_maps(from_level: u8, maps: &[(&str, String)]) -> Self {
        let mut look = Self {
            from_level,
            ..Self::default()
        };
        for (name, image) in maps {
            let slot = match *name {
                "ColorMap" => &mut look.color_map,
                "NormalMap" => &mut look.normal_map,
                "RoughnessMap" => &mut look.roughness_map,
                "MetalnessMap" => &mut look.metalness_map,
                "OcclusionMap" => &mut look.occlusion_map,
                "EmissiveMask" => &mut look.emissive_mask,
                _ => continue,
            };
            *slot = optional_text(image);
        }
        look
    }

    pub fn worn_by(&self, renderable: &Renderable) -> Renderable {
        let mut far = renderable.clone();
        far.wear_baked(&self.maps());
        far
    }
}

impl Default for FarLook {
    fn default() -> Self {
        Self {
            stamp: 0,
            from_level: 1,
            color_map: None,
            normal_map: None,
            roughness_map: None,
            metalness_map: None,
            occlusion_map: None,
            emissive_mask: None,
        }
    }
}

impl Default for Destructible {
    fn default() -> Self {
        Self {
            stamp: 0,
            pattern: 0,
            pieces: 24,
            seed: 1,
            inside_color: [0.42, 0.38, 0.34],
            inside_material: Renderable::default().material,
            inside_texture: None,
            strength: 1000.0,
            damage_radius: 1.5,
            break_on_impact: true,
            collapse: true,
            debris_lifetime: 10.0,
            max_debris: 64,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FollowCurve {
    pub stamp: u64,
    pub curve: Option<InstanceId>,
    pub speed: f32,
    pub distance: f32,
    pub end: u8,
    pub align: bool,
    pub playing: bool,
    pub offset: Vec3,
    pub reversed: bool,
}

impl Default for FollowCurve {
    fn default() -> Self {
        Self {
            stamp: 0,
            curve: None,
            speed: 4.0,
            distance: 0.0,
            end: 1,
            align: true,
            playing: true,
            offset: Vec3::ZERO,
            reversed: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dolly {
    pub stamp: u64,
    pub path: Option<InstanceId>,
    pub position: f32,
    pub track: Option<InstanceId>,
    pub damping: f32,
}

impl Default for Dolly {
    fn default() -> Self {
        Self {
            stamp: 0,
            path: None,
            position: 0.0,
            track: None,
            damping: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LookAt {
    pub stamp: u64,
    pub target: Option<InstanceId>,
    pub offset: Vec3,
    pub damping: f32,
}

impl Default for LookAt {
    fn default() -> Self {
        Self {
            stamp: 0,
            target: None,
            offset: Vec3::ZERO,
            damping: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Composer {
    pub stamp: u64,
    pub target: Option<InstanceId>,
    pub offset: Vec3,
    pub screen_x: f32,
    pub screen_y: f32,
    pub dead_zone_width: f32,
    pub dead_zone_height: f32,
    pub soft_zone_width: f32,
    pub soft_zone_height: f32,
    pub damping: f32,
}

impl Default for Composer {
    fn default() -> Self {
        Self {
            stamp: 0,
            target: None,
            offset: Vec3::ZERO,
            screen_x: 0.5,
            screen_y: 0.5,
            dead_zone_width: 0.1,
            dead_zone_height: 0.1,
            soft_zone_width: 0.8,
            soft_zone_height: 0.8,
            damping: 0.5,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanTilt {
    pub stamp: u64,
    pub yaw: f32,
    pub pitch: f32,
    pub min_pitch: f32,
    pub max_pitch: f32,
    pub action: String,
    pub sensitivity: f32,
}

impl Default for PanTilt {
    fn default() -> Self {
        Self {
            stamp: 0,
            yaw: 0.0,
            pitch: 0.0,
            min_pitch: -80.0,
            max_pitch: 80.0,
            action: String::new(),
            sensitivity: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Confiner {
    pub stamp: u64,
    pub bounds: Option<InstanceId>,
    pub padding: f32,
}

impl Default for Confiner {
    fn default() -> Self {
        Self {
            stamp: 0,
            bounds: None,
            padding: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CameraNoise {
    pub stamp: u64,
    pub amplitude: f32,
    pub position_amplitude: f32,
    pub frequency: f32,
}

impl Default for CameraNoise {
    fn default() -> Self {
        Self {
            stamp: 0,
            amplitude: 0.5,
            position_amplitude: 0.0,
            frequency: 0.8,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImpulseSource {
    pub stamp: u64,
    pub shape: u8,
    pub strength: f32,
    pub duration: f32,
    pub radius: f32,
    pub propagation_speed: f32,
    pub channels: i32,
}

impl Default for ImpulseSource {
    fn default() -> Self {
        Self {
            stamp: 0,
            shape: 0,
            strength: 0.3,
            duration: 0.5,
            radius: 40.0,
            propagation_speed: 0.0,
            channels: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImpulseListener {
    pub stamp: u64,
    pub channels: i32,
    pub gain: f32,
}

impl Default for ImpulseListener {
    fn default() -> Self {
        Self {
            stamp: 0,
            channels: 1,
            gain: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrackedPose {
    pub stamp: u64,
    pub source: u8,
}

impl Default for TrackedPose {
    fn default() -> Self {
        Self {
            stamp: 0,
            source: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TargetGroup {
    pub stamp: u64,
    pub tag: String,
    pub padding: f32,
}

impl Default for TargetGroup {
    fn default() -> Self {
        Self {
            stamp: 0,
            tag: String::new(),
            padding: 0.5,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GroupComposer {
    pub stamp: u64,
    pub target: Option<InstanceId>,
    pub framing: f32,
    pub adjust_field_of_view: bool,
    pub min_field_of_view: f32,
    pub max_field_of_view: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub damping: f32,
}

impl Default for GroupComposer {
    fn default() -> Self {
        Self {
            stamp: 0,
            target: None,
            framing: 0.6,
            adjust_field_of_view: false,
            min_field_of_view: 10.0,
            max_field_of_view: 90.0,
            min_distance: 2.0,
            max_distance: 120.0,
            damping: 0.5,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StateDrivenRig {
    pub stamp: u64,
    pub target: Option<InstanceId>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Controllable {
    pub stamp: u64,
    pub contexts: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LodGroup {
    pub stamp: u64,
    pub mode: u8,
    pub visibility_range: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Animator {
    pub stamp: u64,
    pub skeleton_root: Option<InstanceId>,
}

pub fn material_density(material: u8) -> f32 {
    material_physical_properties(material).density
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavArea {
    pub stamp: u64,
    pub label: String,
    pub pass_through: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clickable {
    pub stamp: u64,
    pub max_activation_distance: f32,
}

impl Default for Clickable {
    fn default() -> Self {
        Self {
            stamp: 0,
            max_activation_distance: 8.96,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProximityPrompt {
    pub stamp: u64,
    pub enabled: bool,
    pub action_text: String,
    pub object_text: String,
    pub hold_duration: f32,
    pub max_activation_distance: f32,
    pub requires_line_of_sight: bool,
    pub keyboard_key_code: u32,
    pub gamepad_key_code: u32,
    pub clickable_prompt: bool,
    pub exclusivity: u8,
    pub style: u8,
    pub ui_offset: [f32; 2],
}

impl Default for ProximityPrompt {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            action_text: String::new(),
            object_text: String::new(),
            hold_duration: 0.0,
            max_activation_distance: 3.0,
            requires_line_of_sight: true,
            keyboard_key_code: 101,
            gamepad_key_code: 1002,
            clickable_prompt: true,
            exclusivity: 0,
            style: crate::enums::PROXIMITY_PROMPT_STYLE_DEFAULT,
            ui_offset: [0.0; 2],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GravityField {
    pub stamp: u64,
    pub enabled: bool,
    pub shape: u8,
    pub strength: f32,
    pub radius: f32,
    pub direction: [f32; 3],
    pub falloff: u8,
    pub priority: i32,
    pub additive: bool,
}

impl Default for GravityField {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            shape: 0,
            strength: crate::world::DEFAULT_GRAVITY,
            radius: 28.0,
            direction: [0.0, -1.0, 0.0],
            falloff: 0,
            priority: 0,
            additive: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Highlight {
    pub stamp: u64,
    pub enabled: bool,
    pub shape: u8,
    pub color: [f32; 3],
    pub transparency: f32,
    pub line_thickness: f32,
    pub fill_color: [f32; 3],
    pub fill_transparency: f32,
    pub always_on_top: bool,
}

impl Default for Highlight {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            shape: 0,
            color: [0.0, 0.0, 1.0],
            transparency: 0.0,
            line_thickness: 0.042,
            fill_color: [0.0, 0.0, 1.0],
            fill_transparency: 1.0,
            always_on_top: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParticleAttractor {
    pub stamp: u64,
    pub enabled: bool,
    pub strength: f32,
    pub shape: u8,
    pub radius: f32,
    pub attenuation: f32,
    pub directionality: f32,
}

impl Default for ParticleAttractor {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            strength: 5.0,
            shape: 0,
            radius: 3.0,
            attenuation: 1.0,
            directionality: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EntitySpawner {
    pub stamp: u64,
    pub enabled: bool,
    pub count: u32,
    pub shape: u8,
    pub color: [f32; 3],
    pub entity_size: Vec3,
    pub speed: f32,
    pub spin: f32,
    pub lifetime: f32,
    pub gravity_scale: f32,
}

impl Default for EntitySpawner {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            count: 100,
            shape: Shape::Block as u8,
            color: [0.64; 3],
            entity_size: Vec3::splat(0.5),
            speed: 0.0,
            spin: 0.0,
            lifetime: 0.0,
            gravity_scale: 0.0,
        }
    }
}

impl EntitySpawner {
    pub const MAX_COUNT: u32 = 10_000_000;
}

#[derive(Clone, Debug, PartialEq)]
pub struct FogVolume {
    pub stamp: u64,
    pub enabled: bool,
    pub shape: u8,
    pub density: f32,
    pub albedo: [f32; 3],
    pub emission: [f32; 3],
    pub emission_brightness: f32,
    pub height_falloff: f32,
    pub edge_fade: f32,
    pub anisotropy: f32,
    pub noise: f32,
    pub noise_scale: f32,
    pub noise_velocity: [f32; 3],
    pub density_texture: String,
}

impl Default for FogVolume {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            shape: 0,
            density: 0.09,
            albedo: [1.0; 3],
            emission: [0.0; 3],
            emission_brightness: 1.0,
            height_falloff: 0.0,
            edge_fade: 0.5,
            anisotropy: 0.2,
            noise: 0.0,
            noise_scale: 4.0,
            noise_velocity: [0.0; 3],
            density_texture: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReflectionProbe {
    pub stamp: u64,
    pub enabled: bool,
    pub intensity: f32,
    pub blend_distance: f32,
    pub parallax_correction: bool,
    pub update_mode: u8,
    pub projection_size: [f32; 3],
    pub projection_offset: [f32; 3],
    pub priority: i32,
    pub baked_lighting: String,
    pub bake_request: u32,
    pub bake_state: u8,
}

impl Default for ReflectionProbe {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            intensity: 1.0,
            blend_distance: 0.5,
            parallax_correction: true,
            update_mode: 0,
            projection_size: [0.0; 3],
            projection_offset: [0.0; 3],
            priority: 0,
            baked_lighting: String::new(),
            bake_request: 0,
            bake_state: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LightProbeVolume {
    pub stamp: u64,
    pub enabled: bool,
    pub intensity: f32,
    pub probe_spacing: f32,
    pub bounces: u8,
    pub blend_distance: f32,
    pub sky_occlusion: bool,
    pub normal_bias: f32,
    pub view_bias: f32,
    pub priority: i32,
    pub baked_lighting: String,
    pub bake_request: u32,
    pub bake_state: u8,
}

impl LightProbeVolume {
    pub const MIN_SIZE: f32 = 1.0;

    pub fn resolution(&self, size: Vec3) -> [u32; 3] {
        crate::baked_lighting::grid_resolution(size.to_array(), self.probe_spacing)
    }
}

impl Default for LightProbeVolume {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            intensity: 1.0,
            probe_spacing: 1.0,
            bounces: 2,
            blend_distance: 0.5,
            sky_occlusion: true,
            normal_bias: 0.084,
            view_bias: 0.084,
            priority: 0,
            baked_lighting: String::new(),
            bake_request: 0,
            bake_state: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DecalProjector {
    pub stamp: u64,
    pub enabled: bool,
    pub texture: String,
    pub normal_map: String,
    pub surface_map: String,
    pub color: [f32; 3],
    pub transparency: f32,
    pub angle_fade: f32,
    pub sort_order: i32,
}

impl Default for DecalProjector {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            texture: "astasset://decals/puddle".to_owned(),
            normal_map: String::new(),
            surface_map: String::new(),
            color: [1.0; 3],
            transparency: 0.0,
            angle_fade: 0.5,
            sort_order: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub stamp: u64,
    pub enabled: bool,
    pub global: bool,
    pub shape: u8,
    pub priority: i32,
    pub blend_distance: f32,
    pub weight: f32,
    pub reverb: u8,
}

impl Default for Volume {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            global: false,
            shape: 0,
            priority: 0,
            blend_distance: 2.0,
            weight: 1.0,
            reverb: 0,
        }
    }
}
