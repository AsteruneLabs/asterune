use asterune_game_core::World;
use asterune_game_core::baked_lighting::{self, LightmapBake, ProbeGridOrCube};
use asterune_game_core::instance::InstanceId;
use asterune_game_core::instance::object::{GeometrySource, Shape};
use glam::Mat4;

use crate::mesh::{
    self, BALL_RINGS, BALL_SEGMENTS, CYLINDER_SEGMENTS, Vertex, corner_wedge, cuboid, cylinder,
    pyramid, ramp, sphere, triangular_prism, wedge,
};

pub struct ObjectMesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub model: Mat4,
    pub source: u64,
    pub primitive: bool,
}

pub fn object_mesh(world: &World, id: InstanceId) -> Option<ObjectMesh> {
    let geometry = world.object(id)?.geometry.as_ref()?;
    let source = baked_lighting::object_source(geometry)?;
    let (vertices, indices, primitive) = match &geometry.source {
        GeometrySource::Primitive(shape) => {
            let (vertices, indices) = match shape {
                Shape::Truss => mesh::truss_mesh(geometry.size, mesh::TrussStyle::default()),
                Shape::Block => mesh::subdivided_cuboid(mesh::block_subdivisions(geometry.size)),
                shape => shape_mesh(*shape),
            };
            (vertices, indices, true)
        }
        GeometrySource::Mesh(mesh) => {
            let baked = mesh.baked();
            if baked.is_empty() {
                return None;
            }
            let vertices = baked
                .vertices
                .iter()
                .map(|vertex| Vertex {
                    position: vertex.position,
                    normal: vertex.normal,
                    uv: vertex.uv,
                    uv2: vertex.uv2,
                    color: Vertex::linear_color(vertex.color),
                })
                .collect();
            (vertices, baked.indices.clone(), false)
        }
        GeometrySource::Asset(asset) => {
            let (vertices, indices) = asset_mesh(asset)?;
            (vertices, indices, false)
        }
    };
    Some(ObjectMesh {
        vertices,
        indices,
        model: object_model(world, id)?,
        source,
        primitive,
    })
}

pub fn asset_mesh(
    asset: &asterune_game_core::instance::object::MeshAsset,
) -> Option<(Vec<Vertex>, Vec<u32>)> {
    let (mut vertices, mut indices) = crate::app::load_custom_mesh_data(asset.asset.trim()).ok()?;
    crate::mesh::compact::compact(&mut vertices, &mut indices);
    (!indices.is_empty()).then_some((vertices, indices))
}

pub fn object_model(world: &World, id: InstanceId) -> Option<Mat4> {
    let geometry = world.object(id)?.geometry.as_ref()?;
    let pose = world.world_pose(id)?;
    Some(match &geometry.source {
        GeometrySource::Primitive(_) => {
            Mat4::from_scale_rotation_translation(geometry.size, pose.rotation, pose.position)
        }
        GeometrySource::Mesh(mesh) => Mat4::from_scale_rotation_translation(
            mesh.scale_for(geometry.size),
            pose.rotation,
            pose.position,
        ),
        GeometrySource::Asset(asset) => {
            Mat4::from_rotation_translation(pose.rotation, pose.position)
                * Mat4::from_translation(asset.offset)
                * Mat4::from_scale(asset.scale.abs())
        }
    })
}

pub(crate) fn shape_mesh(shape: Shape) -> (Vec<Vertex>, Vec<u32>) {
    match shape {
        Shape::Ball => sphere(BALL_SEGMENTS, BALL_RINGS),
        Shape::Block => cuboid(glam::Vec3::ONE),
        Shape::Cylinder => cylinder(CYLINDER_SEGMENTS),
        Shape::Wedge => wedge(),
        Shape::CornerWedge => corner_wedge(),
        Shape::Truss => mesh::truss(),
        Shape::Prism => triangular_prism(),
        Shape::Pyramid => pyramid(),
        Shape::Ramp => ramp(false),
        Shape::InvertedRamp => ramp(true),
    }
}

pub fn lightmapped(world: &World, id: InstanceId, bake: &ProbeGridOrCube) -> Option<usize> {
    let lightmaps = bake.as_lightmaps()?;
    baked_lighting::lightmap_scale(world, id)?;
    let geometry = world.object(id)?.geometry.as_ref()?;
    let index = lightmaps.object_index(world.instances().unique_id(id)?)?;
    (lightmaps.objects[index].source == baked_lighting::object_source(geometry)?).then_some(index)
}

pub fn drawn_mesh(bake: &LightmapBake, index: usize) -> (Vec<Vertex>, Vec<u32>) {
    let object = &bake.objects[index];
    let vertices = object
        .vertices
        .iter()
        .map(|vertex| Vertex {
            position: vertex.position,
            normal: vertex.normal,
            uv: vertex.uv,
            uv2: Vertex::lightmap_uv(object.page, vertex.uv2),
            color: Vertex::linear_color(vertex.color),
        })
        .collect();
    (vertices, object.indices.clone())
}

pub fn light_texture(source: &str, profile: bool) -> Option<image::RgbaImage> {
    let source = source.trim();
    if source.is_empty() {
        return None;
    }
    let image = if profile {
        crate::app::load_light_profile(source)
    } else {
        crate::app::load_light_cookie(source)
    }
    .ok()?;
    Some(image::imageops::resize(
        &image,
        256,
        256,
        image::imageops::FilterType::Triangle,
    ))
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkySource {
    hdr: String,
    brightness: f32,
    rotation: f32,
    faces: [String; 6],
    scale: f32,
}

impl SkySource {
    pub fn of(world: &World) -> Option<Self> {
        let sky = world.sky()?;
        let faces = [
            &sky.skybox_rt,
            &sky.skybox_lf,
            &sky.skybox_up,
            &sky.skybox_dn,
            &sky.skybox_bk,
            &sky.skybox_ft,
        ]
        .map(|face| face.trim().to_owned());
        let hdr = sky.skybox_hdr.trim().to_owned();
        (!hdr.is_empty() || faces.iter().all(|face| !face.is_empty())).then(|| Self {
            hdr,
            brightness: sky.skybox_brightness.max(0.0),
            rotation: sky.skybox_rotation,
            faces,
            scale: world.lighting.environment_diffuse_scale.max(0.0),
        })
    }

    pub fn load(&self) -> Option<Box<dyn Fn(glam::Vec3) -> glam::Vec3 + Send + Sync>> {
        use glam::Vec3;
        let scale = self.scale;
        if !self.hdr.is_empty() {
            let map = crate::app::load_environment(&self.hdr).ok()?;
            let brightness = self.brightness * scale;
            let (sin, cos) = (-self.rotation.to_radians()).sin_cos();
            let (width, height) = (map.width() as usize, map.height() as usize);
            let raw = map.into_raw();
            return Some(Box::new(move |d: Vec3| {
                let d = d.normalize_or_zero();
                let d = Vec3::new(cos * d.x + sin * d.z, d.y, -sin * d.x + cos * d.z);
                let (u, v) = asterune_texture::equirect::direction_to_uv(d.to_array());
                let texel = |x: usize, y: usize| {
                    let at = (y.min(height - 1) * width + x % width) * 3;
                    Vec3::new(raw[at], raw[at + 1], raw[at + 2])
                };
                let fx = u * width as f32 - 0.5;
                let fy = (v * height as f32 - 0.5).max(0.0);
                let (x0, y0) = (fx.floor(), fy.floor());
                let (ax, ay) = (fx - x0, fy - y0);
                let x0 = (x0 as isize).rem_euclid(width as isize) as usize;
                let y0 = y0 as usize;
                let top = texel(x0, y0).lerp(texel(x0 + 1, y0), ax);
                let bottom = texel(x0, y0 + 1).lerp(texel(x0 + 1, y0 + 1), ax);
                top.lerp(bottom, ay) * brightness
            }));
        }
        let faces: Vec<(Vec<u8>, u32)> = self
            .faces
            .iter()
            .map(|source| crate::app::load_sky_face_pixels(source).ok())
            .collect::<Option<_>>()?;
        Some(Box::new(move |d: Vec3| {
            let d = d.normalize_or_zero();
            let a = d.abs();
            let (face, s, t) = if a.x >= a.y && a.x >= a.z {
                if d.x > 0.0 {
                    (0, -d.z / a.x, -d.y / a.x)
                } else {
                    (1, d.z / a.x, -d.y / a.x)
                }
            } else if a.y >= a.z {
                if d.y > 0.0 {
                    (2, d.x / a.y, d.z / a.y)
                } else {
                    (3, d.x / a.y, -d.z / a.y)
                }
            } else if d.z > 0.0 {
                (4, d.x / a.z, -d.y / a.z)
            } else {
                (5, -d.x / a.z, -d.y / a.z)
            };
            let (pixels, side) = &faces[face];
            let side = *side as usize;
            let x = (((s + 1.0) * 0.5 * side as f32) as usize).min(side - 1);
            let y = (((t + 1.0) * 0.5 * side as f32) as usize).min(side - 1);
            let at = (y * side + x) * 4;
            let srgb = Vec3::new(
                f32::from(pixels[at]),
                f32::from(pixels[at + 1]),
                f32::from(pixels[at + 2]),
            ) / 255.0;
            asterune_render::color::srgb_to_linear(srgb) * scale
        }))
    }
}
