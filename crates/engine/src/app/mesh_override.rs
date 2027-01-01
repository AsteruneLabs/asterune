use std::rc::Rc;

use asterune_game_core::instance::object::{GeometrySource, MeshAsset, Shape};
use glam::{Mat4, Quat, Vec3};

use crate::app::state::EngineState;
use crate::app::static_batch::PartRenderState;
use crate::mesh::{
    BALL_LODS, TrussStyle, block_subdivisions, subdivided_cuboid, truss_mesh, truss_size_key,
};
use crate::render::Geometry;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MeshRenderOverride {
    pub(super) shape: Shape,
    pub(super) scale: Vec3,
    pub(super) offset: Vec3,
    pub(super) local_rotation: Quat,
    pub(super) vertex_color: [f32; 3],
}

impl MeshRenderOverride {
    fn model_matrix(self, part: &PartRenderState) -> Mat4 {
        Mat4::from_translation(part.position)
            * Mat4::from_quat(part.rotation)
            * Mat4::from_translation(self.offset)
            * Mat4::from_quat(self.local_rotation)
            * Mat4::from_scale(self.scale)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CustomMeshRequest {
    pub(super) mesh_id: String,
    pub(super) texture_id: String,
    pub(super) use_part_color: bool,
}

fn mesh_asset(world: &asterune_game_core::World, id: u64) -> Option<&MeshAsset> {
    match &world.object(id)?.geometry.as_ref()?.source {
        GeometrySource::Asset(asset) => Some(asset),
        _ => None,
    }
}

pub(super) fn part_custom_mesh(
    world: &asterune_game_core::World,
    id: u64,
) -> Option<CustomMeshRequest> {
    let asset = mesh_asset(world, id)?;
    let mesh_id = asset.asset.trim();
    if mesh_id.is_empty() {
        return None;
    }
    let texture_id = world
        .object(id)
        .and_then(|object| object.renderable.as_ref())
        .map_or("", |look| look.texture())
        .trim()
        .to_owned();
    Some(CustomMeshRequest {
        mesh_id: mesh_id.to_owned(),
        texture_id,
        use_part_color: false,
    })
}

pub(super) fn part_mesh_override(
    world: &asterune_game_core::World,
    id: u64,
) -> Option<MeshRenderOverride> {
    let asset = mesh_asset(world, id)?;
    let vertex_color = world
        .object(id)
        .and_then(|object| object.renderable.as_ref())
        .map_or([1.0; 3], |look| look.vertex_color);
    let scale = asset.scale.abs();
    if asset.asset.trim().is_empty() {
        return None;
    }
    Some(MeshRenderOverride {
        shape: Shape::Block,
        scale,
        offset: asset.offset,
        local_rotation: Quat::IDENTITY,
        vertex_color,
    })
}

const MAX_TRUSS_MESHES: usize = 256;

pub(super) fn part_geometry(state: &EngineState, shape: Shape, size: Vec3) -> Rc<Geometry> {
    match shape {
        Shape::Ball => Rc::clone(&state.primitives.ball),
        Shape::Block => block_geometry(state, size),
        Shape::Cylinder => Rc::clone(&state.primitives.cylinder),
        Shape::Wedge => Rc::clone(&state.primitives.wedge),
        Shape::CornerWedge => Rc::clone(&state.primitives.corner_wedge),
        Shape::Truss => truss_geometry(state, size),
        Shape::Prism => Rc::clone(&state.primitives.prism),
        Shape::Pyramid => Rc::clone(&state.primitives.pyramid),
        Shape::Ramp => Rc::clone(&state.primitives.ramp),
        Shape::InvertedRamp => Rc::clone(&state.primitives.inverted_ramp),
    }
}

const BALL_SILHOUETTE_PIXELS: f32 = 0.15;

pub(super) fn ball_geometry(state: &EngineState, pixels: f32) -> Rc<Geometry> {
    let off_by = |segments: u32| 1.0 - (std::f32::consts::PI / segments as f32).cos();
    for (lod, (segments, _)) in BALL_LODS.iter().enumerate().rev() {
        if pixels * off_by(*segments) < BALL_SILHOUETTE_PIXELS {
            return Rc::clone(&state.primitives.ball_lods[lod]);
        }
    }
    Rc::clone(&state.primitives.ball)
}

const MAX_BLOCK_MESHES: usize = 128;

pub(super) fn block_geometry(state: &EngineState, size: Vec3) -> Rc<Geometry> {
    let key = block_subdivisions(size);
    if key == [1; 3] {
        return Rc::clone(&state.primitives.cube);
    }
    if let Some(geometry) = state.primitives.blocks.borrow().get(&key) {
        return Rc::clone(geometry);
    }
    let (vertices, indices) = subdivided_cuboid(key);
    let geometry = Geometry::new(&state.gfx, &vertices, &indices);
    let mut cache = state.primitives.blocks.borrow_mut();
    if cache.len() >= MAX_BLOCK_MESHES {
        cache.clear();
    }
    cache.insert(key, Rc::clone(&geometry));
    geometry
}

fn truss_geometry(state: &EngineState, size: Vec3) -> Rc<Geometry> {
    let key = truss_size_key(size);
    if let Some(geometry) = state.primitives.trusses.borrow().get(&key) {
        return Rc::clone(geometry);
    }
    let (vertices, indices) = truss_mesh(size, TrussStyle::default());
    let geometry = Geometry::new(&state.gfx, &vertices, &indices);
    let mut cache = state.primitives.trusses.borrow_mut();
    if cache.len() >= MAX_TRUSS_MESHES {
        cache.clear();
    }
    cache.insert(key, Rc::clone(&geometry));
    geometry
}

pub(super) fn part_model_matrix(part: &PartRenderState) -> Mat4 {
    match part.mesh {
        Some(mesh) => mesh.model_matrix(part),
        None => Mat4::from_scale_rotation_translation(part.size, part.rotation, part.position),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::static_batch::PartLod;
    use asterune_game_core::World;
    use asterune_game_core::instance::object::{BuiltinComponent, Geometry, Renderable};

    fn object_with(world: &mut World, geometry: Geometry) -> u64 {
        let id = world.create_object("Mesh");
        world
            .add_builtin(id, BuiltinComponent::Geometry(geometry))
            .unwrap();
        world
            .add_builtin(id, BuiltinComponent::Renderable(Renderable::default()))
            .unwrap();
        let root = world.world_root_id();
        assert!(world.set_instance_parent(id, Some(root)));
        id
    }

    fn asset_geometry(asset: MeshAsset) -> Geometry {
        Geometry {
            size: Vec3::new(4.0, 2.0, 3.0),
            source: GeometrySource::Asset(Box::new(asset)),
            ..Geometry::default()
        }
    }

    #[test]
    fn file_mesh_absolute_scale() {
        let mut world = World::new();
        let id = object_with(
            &mut world,
            asset_geometry(MeshAsset {
                asset: "astassetid://mesh".to_owned(),
                scale: Vec3::new(-2.0, 1.0, 0.5),
                offset: Vec3::Y,
            }),
        );
        let custom = part_custom_mesh(&world, id).unwrap();
        assert_eq!(custom.mesh_id, "astassetid://mesh");
        assert!(!custom.use_part_color);
        let mesh = part_mesh_override(&world, id).unwrap();
        assert_eq!(mesh.scale, Vec3::new(2.0, 1.0, 0.5));
        assert_eq!(mesh.offset, Vec3::Y);
    }

    #[test]
    fn empty_asset_and_primitive_draw_geometry() {
        let mut world = World::new();
        let empty = object_with(&mut world, asset_geometry(MeshAsset::default()));
        assert!(part_custom_mesh(&world, empty).is_none());
        assert!(part_mesh_override(&world, empty).is_none());
        let ball = object_with(&mut world, Geometry::primitive(Shape::Ball, Vec3::ONE));
        assert!(part_custom_mesh(&world, ball).is_none());
        assert!(part_mesh_override(&world, ball).is_none());
    }

    #[test]
    fn mesh_offset_rotates_with_parent() {
        let mesh = MeshRenderOverride {
            shape: Shape::Block,
            scale: Vec3::ONE,
            offset: Vec3::X,
            local_rotation: Quat::IDENTITY,
            vertex_color: [1.0; 3],
        };
        let part = PartRenderState {
            revision: 0,
            visual_revision: 0,
            geometry: None,
            geometry_scale: Vec3::ONE,
            geometry_texture: String::new(),
            posed: None,
            body: false,
            surface: None,
            far: None,
            lod: PartLod::default(),
            lightmap: None,
            id: 1,
            position: Vec3::ZERO,
            rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            size: Vec3::ONE,
            shape: Shape::Block,
            color: [1.0; 4],
            transparency: 0.0,
            reflectance: 0.0,
            cast_shadow: true,
            render_layer: asterune_game_core::enums::RENDER_LAYER_DEFAULT,
            visibility_mask: 1,
            material: 0,
            material_asset: String::new(),
            material_variant: String::new(),
            anchored: false,
            batchable: false,
            mesh: Some(mesh),
            custom: None,
        };
        let translated = part_model_matrix(&part).transform_point3(Vec3::ZERO);
        assert!(translated.abs_diff_eq(Vec3::NEG_Z, 1e-5));
    }
}
