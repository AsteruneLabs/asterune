use glam::{Mat4, Vec2, Vec3};

use crate::texture::ImportedTexture;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceFormat {
    Gltf,
    Glb,
    Obj,
    Stl,
    Ply,
    Blend,
    Fbx,
    Collada,
    Usd,
}

impl SourceFormat {
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Gltf => &["gltf"],
            Self::Glb => &["glb", "vrm"],
            Self::Obj => &["obj"],
            Self::Stl => &["stl"],
            Self::Ply => &["ply"],
            Self::Blend => &["blend"],
            Self::Fbx => &["fbx"],
            Self::Collada => &["dae"],
            Self::Usd => &["usd", "usda", "usdc", "usdz"],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Gltf | Self::Glb => "glTF 2.0",
            Self::Obj => "Wavefront OBJ",
            Self::Stl => "STL",
            Self::Ply => "Stanford PLY",
            Self::Blend => "Blender",
            Self::Fbx => "FBX",
            Self::Collada => "Collada",
            Self::Usd => "USD",
        }
    }

    pub fn needs_blender(self) -> bool {
        matches!(self, Self::Blend | Self::Collada | Self::Usd)
    }

    pub const ALL: &'static [Self] = &[
        Self::Glb,
        Self::Gltf,
        Self::Fbx,
        Self::Obj,
        Self::Stl,
        Self::Ply,
        Self::Blend,
        Self::Collada,
        Self::Usd,
    ];

    pub fn from_extension(extension: &str) -> Option<Self> {
        let extension = extension.trim_start_matches('.').to_ascii_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|format| format.extensions().contains(&extension.as_str()))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum UpAxis {
    #[default]
    Y,
    Z,
}

impl UpAxis {
    pub fn to_y_up(self) -> Mat4 {
        match self {
            Self::Y => Mat4::IDENTITY,
            Self::Z => Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ImportedSkin {
    pub name: String,
    pub joints: Vec<usize>,
    pub inverse_bind: Vec<Mat4>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChannelPath {
    Translation,
    Rotation,
    Scale,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Interpolation {
    Step,
    Linear,
    CubicSpline,
}

#[derive(Clone, Debug)]
pub struct ImportedChannel {
    pub node: usize,
    pub path: ChannelPath,
    pub interpolation: Interpolation,
    pub times: Vec<f32>,
    pub values: Vec<[f32; 4]>,
}

impl ImportedChannel {
    pub fn end(&self) -> f32 {
        self.times.last().copied().unwrap_or(0.0)
    }

    fn value(&self, key: usize) -> [f32; 4] {
        match self.interpolation {
            Interpolation::CubicSpline => self.values.get(key * 3 + 1).copied(),
            _ => self.values.get(key).copied(),
        }
        .unwrap_or([0.0, 0.0, 0.0, 1.0])
    }

    pub fn sample(&self, time: f32) -> [f32; 4] {
        let count = self.times.len();
        if count == 0 {
            return [0.0, 0.0, 0.0, 1.0];
        }
        let after = self.times.partition_point(|key| *key <= time);
        if after == 0 {
            return self.finish(self.value(0));
        }
        if after >= count {
            return self.finish(self.value(count - 1));
        }
        let (from, to) = (after - 1, after);
        let span = (self.times[to] - self.times[from]).max(f32::EPSILON);
        let alpha = ((time - self.times[from]) / span).clamp(0.0, 1.0);
        let (a, b) = (self.value(from), self.value(to));
        let mixed = match self.interpolation {
            Interpolation::Step => a,
            Interpolation::Linear => {
                if self.path == ChannelPath::Rotation {
                    let qa = glam::Quat::from_array(a).normalize();
                    let mut qb = glam::Quat::from_array(b).normalize();
                    if qa.dot(qb) < 0.0 {
                        qb = -qb;
                    }
                    qa.slerp(qb, alpha).to_array()
                } else {
                    std::array::from_fn(|lane| a[lane] + (b[lane] - a[lane]) * alpha)
                }
            }
            Interpolation::CubicSpline => {
                let out_a = self.values.get(from * 3 + 2).copied().unwrap_or([0.0; 4]);
                let in_b = self.values.get(to * 3).copied().unwrap_or([0.0; 4]);
                let (t, t2, t3) = (alpha, alpha * alpha, alpha * alpha * alpha);
                let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
                let h10 = t3 - 2.0 * t2 + t;
                let h01 = -2.0 * t3 + 3.0 * t2;
                let h11 = t3 - t2;
                std::array::from_fn(|lane| {
                    h00 * a[lane]
                        + h10 * span * out_a[lane]
                        + h01 * b[lane]
                        + h11 * span * in_b[lane]
                })
            }
        };
        self.finish(mixed)
    }

    fn finish(&self, value: [f32; 4]) -> [f32; 4] {
        if self.path == ChannelPath::Rotation {
            let quat = glam::Quat::from_array(value);
            if quat.length_squared() > f32::EPSILON {
                return quat.normalize().to_array();
            }
            return [0.0, 0.0, 0.0, 1.0];
        }
        value
    }
}

#[derive(Clone, Debug, Default)]
pub struct ImportedAnimation {
    pub name: String,
    pub channels: Vec<ImportedChannel>,
}

impl ImportedAnimation {
    pub fn length(&self) -> f32 {
        self.channels
            .iter()
            .map(ImportedChannel::end)
            .fold(0.0, f32::max)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ImportedNode {
    pub name: String,
    pub transform: Mat4,
    pub mesh: Option<usize>,
    pub skin: Option<usize>,
    pub morph_weights: Vec<f32>,
    pub children: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct ImportedMesh {
    pub name: String,
    pub primitives: Vec<Primitive>,
}

impl ImportedMesh {
    pub fn triangle_count(&self) -> usize {
        self.primitives
            .iter()
            .map(|primitive| primitive.indices.len() / 3)
            .sum()
    }
}

pub(crate) fn vertex_colors(colors: impl Iterator<Item = [f32; 4]>, opaque: bool) -> Vec<[f32; 4]> {
    let colors: Vec<[f32; 4]> = colors
        .map(|color| {
            let [r, g, b, a] = color.map(|channel| {
                if channel.is_finite() {
                    channel.clamp(0.0, 1.0)
                } else {
                    1.0
                }
            });
            [r, g, b, if opaque { 1.0 } else { a }]
        })
        .collect();
    if colors.iter().all(|color| *color == [1.0; 4]) {
        return Vec::new();
    }
    colors
}

#[derive(Clone, Debug, Default)]
pub struct Primitive {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub uvs: Vec<Vec2>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
    pub material: Option<usize>,
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    pub morphs: Vec<ImportedMorph>,
}

#[derive(Clone, Debug, Default)]
pub struct ImportedMorph {
    pub name: String,
    pub deltas: Vec<Vec3>,
    pub weight: f32,
}

impl Primitive {
    pub fn is_drawable(&self) -> bool {
        self.positions.len() >= 3 && self.indices.len() >= 3
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Point,
    Spot { inner: f32, outer: f32 },
    Directional,
    Area { width: f32, height: f32 },
}

#[derive(Clone, Debug)]
pub struct ImportedLight {
    pub name: String,
    pub node: usize,
    pub kind: LightKind,
    pub color: [f32; 3],
    pub intensity: f32,
    pub range: Option<f32>,
    pub shadows: bool,
    pub direction: Vec3,
}

#[derive(Clone, Debug)]
pub struct ImportedCamera {
    pub name: String,
    pub node: usize,
    pub fov: f32,
    pub forward: Vec3,
    pub up: Vec3,
}

#[derive(Clone, Debug)]
pub struct ImportedEnvironment {
    pub path: std::path::PathBuf,
    pub intensity: f32,
    pub explicit: bool,
    pub sky_level: f32,
    pub sun: Option<Vec3>,
}

#[derive(Clone, Debug)]
pub struct ImportedMaterial {
    pub name: String,
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: [f32; 3],
    pub double_sided: bool,
    pub alpha_mode: u8,
    pub alpha_cutoff: f32,
    pub normal_scale: f32,
    pub occlusion_strength: f32,
    pub color_texture: Option<ImportedTexture>,
    pub normal_texture: Option<ImportedTexture>,
    pub metallic_roughness_texture: Option<ImportedTexture>,
    pub occlusion_texture: Option<ImportedTexture>,
    pub emissive_texture: Option<ImportedTexture>,
    pub roughness_texture: Option<ImportedTexture>,
    pub metalness_texture: Option<ImportedTexture>,
    pub texture_average: Option<[f32; 4]>,
    pub texture_name: Option<String>,
    pub transmission: f32,
    pub ior: f32,
    pub emissive_average: Option<[f32; 3]>,
}

impl Default for ImportedMaterial {
    fn default() -> Self {
        Self {
            name: String::new(),
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 0.0,
            roughness: 1.0,
            emissive: [0.0; 3],
            double_sided: false,
            alpha_mode: 0,
            alpha_cutoff: 0.5,
            normal_scale: 1.0,
            occlusion_strength: 1.0,
            color_texture: None,
            normal_texture: None,
            metallic_roughness_texture: None,
            occlusion_texture: None,
            emissive_texture: None,
            roughness_texture: None,
            metalness_texture: None,
            texture_average: None,
            texture_name: None,
            transmission: 0.0,
            ior: 1.5,
            emissive_average: None,
        }
    }
}

impl ImportedMaterial {
    pub fn textures(&self) -> impl Iterator<Item = &ImportedTexture> {
        [
            &self.color_texture,
            &self.normal_texture,
            &self.metallic_roughness_texture,
            &self.occlusion_texture,
            &self.emissive_texture,
            &self.roughness_texture,
            &self.metalness_texture,
        ]
        .into_iter()
        .filter_map(Option::as_ref)
    }
    pub fn part_color(&self) -> [f32; 4] {
        if self.color_texture.is_some() {
            return self.base_color;
        }
        match self.texture_average {
            Some(texture) => [
                self.base_color[0] * texture[0],
                self.base_color[1] * texture[1],
                self.base_color[2] * texture[2],
                self.base_color[3] * texture[3],
            ],
            None => self.base_color,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ImportedScene {
    pub name: String,
    pub format: SourceFormat,
    pub nodes: Vec<ImportedNode>,
    pub roots: Vec<usize>,
    pub meshes: Vec<ImportedMesh>,
    pub materials: Vec<ImportedMaterial>,
    pub skins: Vec<ImportedSkin>,
    pub animations: Vec<ImportedAnimation>,
    pub up: UpAxis,
    pub unit_scale: f32,
    pub warnings: Vec<String>,
    pub collision: Option<Box<ImportedScene>>,
    pub lights: Vec<ImportedLight>,
    pub cameras: Vec<ImportedCamera>,
    pub environment: Option<ImportedEnvironment>,
}

impl ImportedScene {
    pub fn new(name: impl Into<String>, format: SourceFormat) -> Self {
        Self {
            name: name.into(),
            format,
            nodes: Vec::new(),
            roots: Vec::new(),
            meshes: Vec::new(),
            materials: Vec::new(),
            skins: Vec::new(),
            animations: Vec::new(),
            up: UpAxis::Y,
            unit_scale: 1.0,
            warnings: Vec::new(),
            collision: None,
            lights: Vec::new(),
            cameras: Vec::new(),
            environment: None,
        }
    }

    pub fn single(name: impl Into<String>, format: SourceFormat, mesh: ImportedMesh) -> Self {
        let name = name.into();
        let mut scene = Self::new(name.clone(), format);
        scene.meshes.push(mesh);
        scene.nodes.push(ImportedNode {
            name,
            transform: Mat4::IDENTITY,
            mesh: Some(0),
            skin: None,
            morph_weights: Vec::new(),
            children: Vec::new(),
        });
        scene.roots.push(0);
        scene
    }

    pub fn triangle_count(&self) -> usize {
        self.meshes.iter().map(ImportedMesh::triangle_count).sum()
    }

    pub fn is_rigged(&self) -> bool {
        self.skins.iter().any(|skin| !skin.joints.is_empty())
    }

    pub fn vertex_count(&self) -> usize {
        self.meshes
            .iter()
            .flat_map(|mesh| &mesh.primitives)
            .map(|primitive| primitive.positions.len())
            .sum()
    }

    pub fn world_transforms(&self) -> Vec<Mat4> {
        let mut world = vec![Mat4::IDENTITY; self.nodes.len()];
        for (index, transform) in self.flatten() {
            world[index] = transform;
        }
        world
    }

    pub fn is_empty(&self) -> bool {
        !self
            .meshes
            .iter()
            .flat_map(|mesh| &mesh.primitives)
            .any(Primitive::is_drawable)
    }

    pub fn warn(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !self.warnings.contains(&message) {
            self.warnings.push(message);
        }
    }

    pub(crate) fn parents(&self) -> Vec<Option<usize>> {
        let mut parents = vec![None; self.nodes.len()];
        for (index, node) in self.nodes.iter().enumerate() {
            for child in &node.children {
                if let Some(slot) = parents.get_mut(*child) {
                    *slot = Some(index);
                }
            }
        }
        parents
    }

    pub fn flatten(&self) -> Vec<(usize, Mat4)> {
        let mut out = Vec::with_capacity(self.nodes.len());
        let mut seen = vec![false; self.nodes.len()];
        let mut stack: Vec<(usize, Mat4)> = self
            .roots
            .iter()
            .rev()
            .filter(|index| **index < self.nodes.len())
            .map(|index| (*index, Mat4::IDENTITY))
            .collect();
        while let Some((index, parent)) = stack.pop() {
            if std::mem::replace(&mut seen[index], true) {
                continue;
            }
            let node = &self.nodes[index];
            let world = parent * node.transform;
            out.push((index, world));
            for child in node.children.iter().rev() {
                if *child < self.nodes.len() && !seen[*child] {
                    stack.push((*child, world));
                }
            }
        }
        out
    }
}

pub(crate) fn vec2(value: [f32; 2]) -> Vec2 {
    Vec2::new(value[0], value[1])
}

pub(crate) fn vec3(value: [f32; 3]) -> Vec3 {
    Vec3::new(value[0], value[1], value[2])
}
