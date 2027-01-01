use asterune_entities::glam::{Quat, Vec3};
use asterune_entities::{Color, ComponentId, EntityWorld, EnumValue, component};

component! {
    pub struct Transform { pub position: Vec3, pub rotation: Quat, pub scale: f32 }
}
component! {
    pub struct NonUniformScale { pub scale: Vec3 }
}
component! {
    pub struct Mesh { pub asset: u32, pub variant: u16 }
}
component! {
    pub struct Renderable { pub color: Color }
}
component! {
    pub struct Velocity { pub linear: Vec3, pub angular: Vec3 }
}
component! {
    pub struct Gravity { pub scale: f32 }
}
component! {
    pub struct Lifetime { pub remaining: f32 }
}
component! {
    pub struct Collider { pub shape: EnumValue, pub size: Vec3 }
}
component! {
    pub struct Projectile { pub radius: f32, pub ignore_owner: bool }
}
component! {
    pub struct Wind { pub stiffness: f32, pub phase: f32 }
}
component! {
    pub struct LodRange { pub cull_distance: f32 }
}
component! {
    pub struct AttachedTo {
        pub instance: u32,
        pub offset_position: Vec3,
        pub offset_rotation: Quat,
        pub offset_scale: f32,
    }
}
component! {
    pub struct Promotable { pub template: u32 }
}
component! {
    pub struct SavedRow { pub cell: u32, pub row: u32 }
}

component! {
    pub struct Replicated { pub id: u32 }
}

impl BuiltinIds {
    pub const REPLICATED: ComponentId = ComponentId(14);
}

pub const COLLIDER_SHAPES: [&str; 3] = ["Ball", "Capsule", "Box"];

impl Collider {
    pub const BALL: EnumValue = EnumValue(0);
    pub const CAPSULE: EnumValue = EnumValue(1);
    pub const BOX: EnumValue = EnumValue(2);
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: 1.0,
    };

    pub fn at(position: Vec3) -> Transform {
        Transform {
            position,
            ..Transform::IDENTITY
        }
    }

    pub fn matrix(&self) -> asterune_entities::glam::Mat4 {
        asterune_entities::glam::Mat4::from_scale_rotation_translation(
            Vec3::splat(self.scale),
            self.rotation,
            self.position,
        )
    }
}

impl Velocity {
    pub fn moving(linear: Vec3) -> Velocity {
        Velocity {
            linear,
            angular: Vec3::ZERO,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BuiltinIds {
    pub transform: ComponentId,
    pub non_uniform_scale: ComponentId,
    pub mesh: ComponentId,
    pub renderable: ComponentId,
    pub velocity: ComponentId,
    pub gravity: ComponentId,
    pub lifetime: ComponentId,
    pub collider: ComponentId,
    pub projectile: ComponentId,
    pub wind: ComponentId,
    pub lod_range: ComponentId,
    pub attached_to: ComponentId,
    pub promotable: ComponentId,
    pub saved_row: ComponentId,
    pub replicated: ComponentId,
}

pub const BUILTIN_NAMES: [&str; 15] = [
    "Transform",
    "NonUniformScale",
    "Mesh",
    "Renderable",
    "Velocity",
    "Gravity",
    "Lifetime",
    "Collider",
    "Projectile",
    "Wind",
    "LodRange",
    "AttachedTo",
    "Promotable",
    "SavedRow",
    "Replicated",
];

pub fn register(world: &mut EntityWorld) -> BuiltinIds {
    assert!(world.registry().is_empty(), "the built-ins register first");
    let ids = BuiltinIds {
        transform: world.register::<Transform>(),
        non_uniform_scale: world.register::<NonUniformScale>(),
        mesh: world.register::<Mesh>(),
        renderable: world.register::<Renderable>(),
        velocity: world.register::<Velocity>(),
        gravity: world.register::<Gravity>(),
        lifetime: world.register::<Lifetime>(),
        collider: world.register::<Collider>(),
        projectile: world.register::<Projectile>(),
        wind: world.register::<Wind>(),
        lod_range: world.register::<LodRange>(),
        attached_to: world.register::<AttachedTo>(),
        promotable: world.register::<Promotable>(),
        saved_row: world.register::<SavedRow>(),
        replicated: world.register::<Replicated>(),
    };
    for (index, name) in BUILTIN_NAMES.iter().enumerate() {
        assert_eq!(&world.registry().info(ComponentId(index as u32)).name, name);
    }
    ids
}
