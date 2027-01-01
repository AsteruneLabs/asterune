use std::sync::atomic::{AtomicUsize, Ordering};

use asterune_geometry::bake_maps::{
    BakeMesh, Progress, SurfacePoint as MeshPoint, pad, surface_points,
};
use asterune_texture_graph::{Picture, ShaderRunner, SurfacePoint, SurfaceResult};
use glam::{Mat4, Vec3, Vec4};
use rayon::prelude::*;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum MaterialMap {
    Color,
    Normal,
    Roughness,
    Metalness,
    Emissive,
    Occlusion,
}

impl MaterialMap {
    pub const ALL: [MaterialMap; 6] = [
        MaterialMap::Color,
        MaterialMap::Normal,
        MaterialMap::Roughness,
        MaterialMap::Metalness,
        MaterialMap::Emissive,
        MaterialMap::Occlusion,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MaterialMap::Color => "Color",
            MaterialMap::Normal => "Normal",
            MaterialMap::Roughness => "Roughness",
            MaterialMap::Metalness => "Metalness",
            MaterialMap::Emissive => "Emissive",
            MaterialMap::Occlusion => "Occlusion",
        }
    }

    pub fn surface_map(self) -> &'static str {
        match self {
            MaterialMap::Color => "ColorMap",
            MaterialMap::Normal => "NormalMap",
            MaterialMap::Roughness => "RoughnessMap",
            MaterialMap::Metalness => "MetalnessMap",
            MaterialMap::Emissive => "EmissiveMask",
            MaterialMap::Occlusion => "OcclusionMap",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|map| map.name().eq_ignore_ascii_case(name))
    }
}

#[derive(Clone, Debug, Default)]
pub struct SourceMaps {
    pub color: Option<Picture>,
    pub normal: Option<Picture>,
    pub roughness: Option<Picture>,
    pub metalness: Option<Picture>,
    pub metallic_roughness: Option<Picture>,
    pub emissive: Option<Picture>,
    pub occlusion: Option<Picture>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PictureMaps {
    pub size: u32,
    pub color: Vec<Vec3>,
    pub normal: Vec<glam::Vec2>,
    pub surface: Vec<Vec3>,
    pub tiling: f32,
    pub brightness: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub normal_strength: f32,
    pub color_influence: f32,
    pub mean: [f32; 4],
    pub roughness_override: Option<f32>,
    pub metalness_override: Option<f32>,
}

impl PictureMaps {
    fn sample<T>(&self, texels: &[T], uv: glam::Vec2, value: impl Fn(&T) -> Vec3) -> Option<Vec3> {
        let size = self.size as usize;
        if texels.len() < size * size || size == 0 {
            return None;
        }
        let x = uv.x * self.size as f32 - 0.5;
        let y = uv.y * self.size as f32 - 0.5;
        let (x0, y0) = (x.floor(), y.floor());
        let (ax, ay) = (x - x0, y - y0);
        let wrap = |value: f32| (value as i64).rem_euclid(size as i64) as usize;
        let (x0, y0) = (wrap(x0), wrap(y0));
        let (x1, y1) = ((x0 + 1) % size, (y0 + 1) % size);
        let at = |x: usize, y: usize| value(&texels[y * size + x]);
        Some(
            at(x0, y0)
                .lerp(at(x1, y0), ax)
                .lerp(at(x0, y1).lerp(at(x1, y1), ax), ay),
        )
    }
}

fn set_projection(position: Vec3, normal: Vec3) -> (glam::Vec2, Vec3, Vec3) {
    let p = position / 0.28;
    let axis = normal.abs();
    if axis.y >= axis.x && axis.y >= axis.z {
        (glam::Vec2::new(p.x, p.z), Vec3::X, Vec3::Z)
    } else if axis.x >= axis.z {
        (glam::Vec2::new(p.z, p.y), Vec3::Z, Vec3::Y)
    } else {
        (glam::Vec2::new(p.x, p.y), Vec3::X, Vec3::Y)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Script {
    pub code: String,
    pub params: Vec<[f32; 4]>,
}

#[derive(Clone, Debug)]
pub struct MaterialSource {
    pub color: [f32; 3],
    pub transparency: f32,
    pub roughness: f32,
    pub metalness: f32,
    pub normal_scale: f32,
    pub occlusion_strength: f32,
    pub maps: SourceMaps,
    pub vertex_colors: bool,
    pub script: Option<Script>,
    pub to_object: Mat4,
    pub pictures: Option<PictureMaps>,
}

impl Default for MaterialSource {
    fn default() -> Self {
        Self {
            color: [1.0; 3],
            transparency: 0.0,
            roughness: 0.5,
            metalness: 0.0,
            normal_scale: 1.0,
            occlusion_strength: 1.0,
            maps: SourceMaps::default(),
            vertex_colors: true,
            script: None,
            to_object: Mat4::IDENTITY,
            pictures: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterialSettings {
    pub width: u32,
    pub height: u32,
    pub padding: u32,
    pub maps: Vec<MaterialMap>,
}

impl Default for MaterialSettings {
    fn default() -> Self {
        Self {
            width: 1024,
            height: 1024,
            padding: 8,
            maps: MaterialMap::ALL.to_vec(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BakedMaterial {
    pub width: u32,
    pub height: u32,
    pub maps: Vec<(MaterialMap, Vec<[f32; 4]>)>,
    pub covered: usize,
    pub issues: Vec<String>,
}

impl BakedMaterial {
    pub fn map(&self, map: MaterialMap) -> Option<&[[f32; 4]]> {
        self.maps
            .iter()
            .find(|(kind, _)| *kind == map)
            .map(|(_, texels)| texels.as_slice())
    }
}

pub async fn bake_material(
    mesh: &BakeMesh,
    source: &MaterialSource,
    settings: &MaterialSettings,
    runner: Option<&dyn ShaderRunner>,
    progress: Progress<'_>,
) -> Result<BakedMaterial, String> {
    let (width, height) = (settings.width.max(1), settings.height.max(1));
    if mesh.triangle_count() == 0 {
        return Err("the mesh has no triangles".into());
    }
    if mesh.uvs.len() != mesh.positions.len() {
        return Err("the mesh needs a UV per vertex".into());
    }
    let points = surface_points(mesh, width, height);
    let covered = points.iter().filter(|point| point.is_some()).count();
    if covered == 0 {
        return Err("the mesh's UVs cover no texel".into());
    }
    let done = AtomicUsize::new(0);
    let mut surfaces: Vec<Option<(MeshPoint, SurfaceResult)>> = points
        .par_iter()
        .map(|point| {
            let point = (*point)?;
            let count = done.fetch_add(1, Ordering::Relaxed);
            if count.is_multiple_of(8192) {
                progress(0.6 * count as f32 / covered as f32);
            }
            Some((point, base_surface(&point, source)))
        })
        .collect();
    if !progress(0.6) {
        return Err("stopped".into());
    }
    let mut issues = Vec::new();
    if let Some(script) = source
        .script
        .as_ref()
        .filter(|script| !script.code.trim().is_empty())
    {
        match run_script(&surfaces, script, source, runner).await {
            Ok(results) => {
                let mut results = results.into_iter();
                for (_, surface) in surfaces.iter_mut().flatten() {
                    if let Some(result) = results.next() {
                        *surface = result;
                    }
                }
            }
            Err(problem) => issues.push(format!(
                "its surface shader did not run ({problem}): the maps show it without"
            )),
        }
    }
    if !progress(0.8) {
        return Err("stopped".into());
    }
    let mut maps = Vec::new();
    for map in &settings.maps {
        let mut texels: Vec<[f32; 4]> = surfaces
            .iter()
            .map(|surface| {
                surface
                    .as_ref()
                    .map_or(background(*map), |(point, result)| {
                        stored(*map, point, result)
                    })
            })
            .collect();
        let mut filled: Vec<bool> = surfaces.iter().map(Option::is_some).collect();
        pad(&mut texels, &mut filled, width, height, settings.padding);
        maps.push((*map, texels));
    }
    surfaces.clear();
    progress(1.0);
    Ok(BakedMaterial {
        width,
        height,
        maps,
        covered,
        issues,
    })
}

fn base_surface(point: &MeshPoint, source: &MaterialSource) -> SurfaceResult {
    let maps = &source.maps;
    let own_maps = maps.color.is_some()
        || maps.normal.is_some()
        || maps.roughness.is_some()
        || maps.metalness.is_some()
        || maps.metallic_roughness.is_some()
        || maps.emissive.is_some()
        || maps.occlusion.is_some();
    if let Some(pictures) = source.pictures.as_ref().filter(|_| !own_maps) {
        return picture_surface(point, source, pictures);
    }
    let uv = point.uv;
    let sample = |picture: &Option<Picture>| picture.as_ref().map(|picture| picture.sample(uv));
    let mut color = Vec3::from(source.color);
    let mut alpha = 1.0 - source.transparency.clamp(0.0, 1.0);
    if let Some(texel) = sample(&maps.color) {
        color *= Vec3::new(to_linear(texel.x), to_linear(texel.y), to_linear(texel.z));
        alpha *= texel.w;
    }
    if source.vertex_colors {
        color *= Vec3::new(point.color[0], point.color[1], point.color[2]);
        alpha *= point.color[3];
    }
    let normal = match sample(&maps.normal) {
        Some(texel) => {
            let xy = (Vec4::new(texel.x, texel.y, 0.0, 0.0) * 2.0 - Vec4::new(1.0, 1.0, 0.0, 0.0))
                * source.normal_scale;
            let z = texel.z * 2.0 - 1.0;
            point.decode_normal([xy.x * 0.5 + 0.5, xy.y * 0.5 + 0.5, z * 0.5 + 0.5, 1.0])
        }
        None => point.normal,
    };
    let packed = sample(&maps.metallic_roughness);
    let roughness = packed
        .map(|texel| texel.y)
        .or_else(|| sample(&maps.roughness).map(|texel| texel.x))
        .unwrap_or(source.roughness);
    let metallic = packed
        .map(|texel| texel.z)
        .or_else(|| sample(&maps.metalness).map(|texel| texel.x))
        .unwrap_or(source.metalness);
    let emission = sample(&maps.emissive).map_or(0.0, |texel| texel.x);
    let occlusion = sample(&maps.occlusion).map_or(1.0, |texel| {
        1.0 + (texel.x - 1.0) * source.occlusion_strength
    });
    SurfaceResult {
        color: [color.x, color.y, color.z, alpha],
        normal: normal.to_array(),
        roughness: roughness.clamp(0.0, 1.0),
        metallic: metallic.clamp(0.0, 1.0),
        emission: emission.max(0.0),
        occlusion: occlusion.clamp(0.0, 1.0),
    }
}

fn picture_surface(
    point: &MeshPoint,
    source: &MaterialSource,
    pictures: &PictureMaps,
) -> SurfaceResult {
    let object_position = source.to_object.transform_point3(point.position);
    let object_normal = source
        .to_object
        .transform_vector3(point.normal)
        .normalize_or_zero();
    let (uv, along_u, along_v) = set_projection(object_position, object_normal);
    let uv = uv * pictures.tiling;

    let mut color = Vec3::from(source.color);
    if source.vertex_colors {
        color *= Vec3::new(point.color[0], point.color[1], point.color[2]);
    }
    let albedo = pictures
        .sample(&pictures.color, uv, |texel| *texel)
        .unwrap_or(Vec3::ONE)
        * pictures.brightness;
    let influence = pictures.color_influence;
    if pictures.mean[3] > 0.0 {
        let reference = Vec3::splat(pictures.mean[3]).lerp(
            Vec3::new(pictures.mean[0], pictures.mean[1], pictures.mean[2]),
            influence,
        );
        color /= reference.max(Vec3::splat(0.02));
    }
    let tint = Vec3::ONE.lerp(color, influence);
    let color = (albedo * tint).min(Vec3::ONE);
    let surface = pictures.sample(&pictures.surface, uv, |texel| *texel);
    let (occlusion, mut roughness, mut metallic) = match surface {
        Some(texel) => (
            texel.x,
            (texel.y * pictures.roughness).clamp(0.03, 1.0),
            (texel.z * pictures.metallic).clamp(0.0, 1.0),
        ),
        None => (1.0, pictures.roughness, pictures.metallic),
    };
    if let Some(value) = pictures.roughness_override {
        roughness = value;
    }
    if let Some(value) = pictures.metalness_override {
        metallic = value;
    }
    let normal = match pictures.sample(&pictures.normal, uv, |texel| texel.extend(0.0)) {
        Some(axes) => {
            let axes = axes.truncate() * pictures.normal_strength;
            let z = (1.0 - axes.dot(axes)).max(0.0).sqrt();
            let from_object = source.to_object.inverse();
            let n = point.normal;
            let tangent = from_object.transform_vector3(along_u);
            let tangent = (tangent - n * n.dot(tangent)).normalize_or_zero();
            let bitangent = from_object.transform_vector3(along_v);
            let bitangent = (bitangent - n * n.dot(bitangent) - tangent * tangent.dot(bitangent))
                .normalize_or_zero();
            (tangent * axes.x + bitangent * axes.y + n * z).normalize_or(n)
        }
        None => point.normal,
    };
    SurfaceResult {
        color: [
            color.x,
            color.y,
            color.z,
            1.0 - source.transparency.clamp(0.0, 1.0),
        ],
        normal: normal.to_array(),
        roughness: roughness.clamp(0.0, 1.0),
        metallic: metallic.clamp(0.0, 1.0),
        emission: 0.0,
        occlusion: occlusion.clamp(0.0, 1.0),
    }
}

async fn run_script(
    surfaces: &[Option<(MeshPoint, SurfaceResult)>],
    script: &Script,
    source: &MaterialSource,
    runner: Option<&dyn ShaderRunner>,
) -> Result<Vec<SurfaceResult>, String> {
    let runner = runner.ok_or("there is no GPU here")?;
    let normal_matrix = glam::Mat3::from_mat4(source.to_object)
        .inverse()
        .transpose();
    let points: Vec<SurfacePoint> = surfaces
        .iter()
        .flatten()
        .map(|(point, base)| SurfacePoint {
            position: point.position.to_array(),
            normal: base.normal,
            object_position: source.to_object.transform_point3(point.position).to_array(),
            object_normal: (normal_matrix * point.normal)
                .normalize_or(point.normal)
                .to_array(),
            uv: point.uv.to_array(),
            base: *base,
        })
        .collect();
    runner
        .run_surface(&script.code, &points, &script.params)
        .await
}

fn stored(map: MaterialMap, point: &MeshPoint, surface: &SurfaceResult) -> [f32; 4] {
    let grey = |value: f32| {
        let value = value.clamp(0.0, 1.0);
        [value, value, value, 1.0]
    };
    match map {
        MaterialMap::Color => {
            let [r, g, b, a] = surface.color;
            [to_srgb(r), to_srgb(g), to_srgb(b), a.clamp(0.0, 1.0)]
        }
        MaterialMap::Normal => point.encode_normal(Vec3::from(surface.normal)),
        MaterialMap::Roughness => grey(surface.roughness),
        MaterialMap::Metalness => grey(surface.metallic),
        MaterialMap::Emissive => grey(surface.emission),
        MaterialMap::Occlusion => grey(surface.occlusion),
    }
}

fn background(map: MaterialMap) -> [f32; 4] {
    match map {
        MaterialMap::Normal => [0.5, 0.5, 1.0, 1.0],
        MaterialMap::Occlusion => [1.0; 4],
        MaterialMap::Color => [0.0, 0.0, 0.0, 1.0],
        MaterialMap::Roughness => [0.5, 0.5, 0.5, 1.0],
        MaterialMap::Metalness | MaterialMap::Emissive => [0.0, 0.0, 0.0, 1.0],
    }
}

pub fn to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

pub fn to_srgb(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_texture_graph::{Awaited, Shading, Unmade};
    use glam::Vec2;

    fn quad() -> BakeMesh {
        BakeMesh {
            positions: vec![
                Vec3::new(-1.0, 1.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
                Vec3::new(1.0, -1.0, 0.0),
                Vec3::new(-1.0, -1.0, 0.0),
            ],
            normals: vec![Vec3::Z; 4],
            uvs: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(1.0, 0.0),
                Vec2::new(1.0, 1.0),
                Vec2::new(0.0, 1.0),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            ids: vec![0, 0],
            colors: vec![
                [1.0, 0.0, 0.0, 1.0],
                [1.0, 1.0, 1.0, 1.0],
                [1.0, 1.0, 1.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    fn texel(baked: &BakedMaterial, map: MaterialMap, x: u32, y: u32) -> [f32; 4] {
        baked.map(map).unwrap()[(y * baked.width + x) as usize]
    }

    fn settings() -> MaterialSettings {
        MaterialSettings {
            width: 8,
            height: 8,
            padding: 1,
            maps: MaterialMap::ALL.to_vec(),
        }
    }

    struct Doubler;

    impl ShaderRunner for Doubler {
        fn run(&self, _: Shading) -> Result<Picture, Unmade> {
            unreachable!()
        }

        fn run_surface<'a>(
            &'a self,
            _: &'a str,
            points: &'a [SurfacePoint],
            params: &'a [[f32; 4]],
        ) -> Awaited<'a, Result<Vec<SurfaceResult>, String>> {
            let mut asked = false;
            Box::pin(std::future::poll_fn(move |context| {
                if !std::mem::replace(&mut asked, true) {
                    context.waker().wake_by_ref();
                    return std::task::Poll::Pending;
                }
                std::task::Poll::Ready(Ok(points
                    .iter()
                    .map(|point| SurfaceResult {
                        roughness: params[0][0],
                        metallic: point.uv[0],
                        ..point.base
                    })
                    .collect()))
            }))
        }
    }

    fn bake_material(
        mesh: &BakeMesh,
        source: &MaterialSource,
        settings: &MaterialSettings,
        runner: Option<&dyn ShaderRunner>,
        progress: Progress,
    ) -> Result<BakedMaterial, String> {
        pollster::block_on(super::bake_material(
            mesh, source, settings, runner, progress,
        ))
    }

    #[test]
    fn material_pictures_tile_in_object_space() {
        let set = PictureMaps {
            size: 2,
            color: vec![Vec3::X, Vec3::Z, Vec3::X, Vec3::Z],
            surface: vec![Vec3::new(0.5, 0.5, 1.0); 4],
            tiling: 0.14,
            brightness: 1.0,
            roughness: 0.8,
            metallic: 0.5,
            normal_strength: 1.0,
            color_influence: 1.0,
            metalness_override: Some(0.9),
            ..Default::default()
        };
        let source = MaterialSource {
            vertex_colors: false,
            pictures: Some(set.clone()),
            ..Default::default()
        };
        let baked = bake_material(&quad(), &source, &settings(), None, &|_| true).unwrap();
        let left = texel(&baked, MaterialMap::Color, 1, 4);
        let right = texel(&baked, MaterialMap::Color, 6, 4);
        assert!(left[2] > left[0] * 2.0, "x < 0 is blue: {left:?}");
        assert!(right[0] > right[2] * 2.0, "x > 0 is red: {right:?}");
        assert!(
            (texel(&baked, MaterialMap::Roughness, 3, 3)[0] - 0.4).abs() < 1e-4,
            "the map scales the pictures'"
        );
        assert!(
            (texel(&baked, MaterialMap::Metalness, 3, 3)[0] - 0.9).abs() < 1e-4,
            "the variant's wins"
        );
        assert!((texel(&baked, MaterialMap::Occlusion, 3, 3)[0] - 0.5).abs() < 1e-4);

        let moved = MaterialSource {
            to_object: Mat4::from_translation(Vec3::new(-1.0, 0.0, 0.0)),
            ..source
        };
        let mut mesh = quad();
        for position in &mut mesh.positions {
            position.x += 1.0;
        }
        let baked_moved = bake_material(&mesh, &moved, &settings(), None, &|_| true).unwrap();
        assert_eq!(texel(&baked_moved, MaterialMap::Color, 1, 4), left);

        let mut own = MaterialSource {
            pictures: Some(set),
            vertex_colors: false,
            ..Default::default()
        };
        own.maps.color = Some(Picture::filled(4, 4, Vec4::new(0.0, 1.0, 0.0, 1.0)));
        let green = texel(
            &bake_material(&quad(), &own, &settings(), None, &|_| true).unwrap(),
            MaterialMap::Color,
            1,
            4,
        );
        assert!(green[1] > 0.9 && green[2] < 0.1, "{green:?}");
    }

    #[test]
    fn colour_map_and_vertex_colours_multiply_in_linear_light() {
        let mut source = MaterialSource {
            roughness: 0.3,
            metalness: 1.0,
            ..Default::default()
        };
        source.maps.color = Some(Picture::filled(4, 4, Vec4::new(0.5, 0.5, 0.5, 1.0)));
        let baked = bake_material(&quad(), &source, &settings(), None, &|_| true).unwrap();
        assert_eq!(baked.covered, 64);
        let left = texel(&baked, MaterialMap::Color, 0, 4);
        assert!(
            (left[0] - 0.5).abs() < 0.02,
            "grey's red survives: {left:?}"
        );
        assert!(left[1] < 0.15, "the left corners' green is gone: {left:?}");
        let right = texel(&baked, MaterialMap::Color, 7, 4);
        assert!(right[1] > 0.45, "white corners keep the grey: {right:?}");
        assert!((texel(&baked, MaterialMap::Roughness, 3, 3)[0] - 0.3).abs() < 1e-5);
        assert_eq!(texel(&baked, MaterialMap::Metalness, 3, 3)[0], 1.0);
        assert_eq!(texel(&baked, MaterialMap::Occlusion, 3, 3)[0], 1.0);
        let flat = texel(&baked, MaterialMap::Normal, 3, 3);
        assert!(
            (flat[2] - 1.0).abs() < 1e-4,
            "no normal map bakes flat: {flat:?}"
        );
    }

    #[test]
    fn normal_map_preserves_matching_uvs() {
        let mut source = MaterialSource::default();
        source.maps.normal = Some(Picture::filled(4, 4, Vec4::new(0.8, 0.5, 0.9, 1.0)));
        let baked = bake_material(&quad(), &source, &settings(), None, &|_| true).unwrap();
        let n = texel(&baked, MaterialMap::Normal, 5, 2);
        let expected = Vec3::new(0.6, 0.0, 0.8).normalize() * 0.5 + Vec3::splat(0.5);
        assert!(
            Vec3::new(n[0], n[1], n[2]).distance(expected) < 1e-3,
            "{n:?}"
        );
    }

    #[test]
    fn surface_shader_rewrites_maps_or_is_reported() {
        let source = MaterialSource {
            script: Some(Script {
                code: "fn surface(...)".into(),
                params: vec![[0.75, 0.0, 0.0, 0.0]],
            }),
            ..Default::default()
        };
        let baked =
            bake_material(&quad(), &source, &settings(), Some(&Doubler), &|_| true).unwrap();
        assert!(baked.issues.is_empty());
        assert!(
            (texel(&baked, MaterialMap::Roughness, 2, 2)[0] - 0.75).abs() < 1e-5,
            "the parameter reached it"
        );
        let left = texel(&baked, MaterialMap::Metalness, 0, 2)[0];
        let right = texel(&baked, MaterialMap::Metalness, 7, 2)[0];
        assert!(
            left < 0.1 && right > 0.9,
            "each texel ran at its own uv: {left} {right}"
        );
        let without = bake_material(&quad(), &source, &settings(), None, &|_| true).unwrap();
        assert_eq!(without.issues.len(), 1, "no GPU is said");
        assert!(
            (texel(&without, MaterialMap::Roughness, 2, 2)[0] - 0.5).abs() < 1e-5,
            "and the base is kept"
        );
    }
}
