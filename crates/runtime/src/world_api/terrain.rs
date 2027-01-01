use std::sync::Arc;

use asterune_core_types::terrain::{
    TerrainAlgorithms, TerrainField, algorithms,
    generate::{Biome, GenerateOptions},
    heightmap::ImportOptions,
    region::TerrainRegion,
    sculpt::{Brush, BrushShape, FlattenMode, SculptOp},
    shapes::Shape,
    water::{TraceOptions, Traced},
};
use glam::{IVec2, Quat, Vec2, Vec3, Vec3Swizzles};

use super::WorldError;
use crate::instance::terrain::edit::Edited;
use crate::instance::terrain::{MOST_RUGGED, MaterialRule, Palette, PaletteEntry, TerrainMaterial};
use crate::instance::{InstanceId, TerrainComponent};
use crate::world::World;
use crate::world::terrain_jobs::{FieldEdit, TerrainJobHandle};

#[derive(Clone)]
pub struct TerrainCopy(pub Arc<TerrainRegion>);

impl std::fmt::Debug for TerrainCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let size = self.0.size;
        write!(f, "TerrainCopy({}×{}×{})", size.x, size.y, size.z)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeightRows(pub Vec<Vec<f32>>);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SculptOptions {
    pub shape: Option<String>,
    pub rotation: Option<super::Transform>,
    pub height: Option<f32>,
    pub strength: Option<f32>,
    pub falloff: Option<f32>,
    pub material: Option<GroundMaterial>,
    pub auto_material: Option<bool>,
    pub plane_position: Option<Vec3>,
    pub plane_normal: Option<Vec3>,
    pub flatten_mode: Option<String>,
    pub from: Option<GroundMaterial>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GenerateSettings {
    pub seed: Option<f64>,
    pub biomes: Option<Vec<String>>,
    pub biome_size: Option<f32>,
    pub amplitude: Option<f32>,
    pub caves: Option<bool>,
    pub erosion: Option<f32>,
    pub sea_level: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TraceSettings {
    pub sea_level: Option<f32>,
    pub rivers: Option<f64>,
    pub least_land: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TracedWater(pub Traced);

fn terrain_algorithms() -> Result<&'static TerrainAlgorithms, WorldError> {
    algorithms().ok_or_else(|| refused("Terrain", "this build has no terrain module"))
}

fn refused(operation: &'static str, reason: impl Into<String>) -> WorldError {
    WorldError::Refused {
        operation,
        reason: reason.into(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum GroundMaterial {
    Material(super::Material),
    Layer(String),
}

impl From<super::Material> for GroundMaterial {
    fn from(material: super::Material) -> Self {
        Self::Material(material)
    }
}

impl From<&str> for GroundMaterial {
    fn from(name: &str) -> Self {
        Self::Layer(name.to_owned())
    }
}

fn rugged(metres: f32) -> f32 {
    if metres.is_finite() {
        metres.clamp(0.0, MOST_RUGGED)
    } else {
        0.0
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainLayer {
    pub material: Option<super::Material>,
    pub variant: Option<String>,
    pub color: Option<super::Color>,
    pub ruggedness: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainRule {
    pub material: GroundMaterial,
    pub over: Vec<GroundMaterial>,
    pub slope: Option<super::NumberRange>,
    pub height: Option<super::NumberRange>,
    pub flow: Option<super::NumberRange>,
    pub sediment: Option<super::NumberRange>,
    pub softness: Option<f32>,
    pub breakup: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainRules(pub Vec<TerrainRule>);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainLayers(pub std::collections::BTreeMap<String, TerrainLayer>);

const MOST_RULES: usize = 64;

fn terrain_material(
    palette: &Palette,
    material: &GroundMaterial,
    operation: &'static str,
) -> Result<TerrainMaterial, WorldError> {
    let (found, name) = match material {
        GroundMaterial::Material(material) => (
            TerrainMaterial::from_part_material(material.value()),
            material.name(),
        ),
        GroundMaterial::Layer(name) => (palette.find(name), name.as_str()),
    };
    found.ok_or_else(|| {
        refused(
            operation,
            format!("{name} is neither a terrain material nor a layer of this terrain"),
        )
    })
}

fn shown(color: super::Color) -> [f32; 3] {
    color.to_array().map(|channel| {
        if channel.is_nan() {
            0.0
        } else {
            channel.clamp(0.0, 1.0)
        }
    })
}

fn ground_material(palette: &Palette, material: TerrainMaterial) -> GroundMaterial {
    if material.layer().is_some() {
        return palette.name(material).into();
    }
    super::Material::from_index(palette.wire(material)).into()
}

fn finite_region(region: super::Region3, operation: &'static str) -> Result<(), WorldError> {
    if region.min.is_finite() && region.max.is_finite() {
        Ok(())
    } else {
        Err(refused(operation, "needs a finite region"))
    }
}

const FARTHEST: f32 = 1_000_000.0;

fn near_region(
    region: super::Region3,
    operation: &'static str,
) -> Result<super::Region3, WorldError> {
    finite_region(region, operation)?;
    let (min, max) = (region.min.min(region.max), region.min.max(region.max));
    if min.min_element() < -FARTHEST || max.max_element() > FARTHEST {
        return Err(refused(
            operation,
            "needs a region within 1,000,000 m of the middle of the world",
        ));
    }
    Ok(super::Region3 { min, max })
}

const WIDEST: f32 = 4096.0;

fn fillable(size: Vec3, operation: &'static str) -> Result<(), WorldError> {
    const MOST: f32 = 2.0e9;
    if size.is_finite() && size.max_element() <= WIDEST && size.element_product() <= MOST {
        return Ok(());
    }
    Err(refused(
        operation,
        "fills at most 4,096 m a side and 2,000,000,000 m³ at once",
    ))
}

fn box_of(region: super::Region3) -> Shape {
    Shape::Block {
        position: (region.min + region.max) * 0.5,
        rotation: Quat::IDENTITY,
        size: (region.max - region.min).max(Vec3::ZERO),
    }
}

fn generate_options(
    region: super::Region3,
    options: &GenerateSettings,
    operation: &'static str,
) -> Result<GenerateOptions, WorldError> {
    let region = near_region(region, operation)?;
    let size = region.max - region.min;
    if size.x.max(size.z) > WIDEST || size.y > 1024.0 {
        return Err(refused(
            operation,
            "fills at most 4,096 m a side and 1,024 m tall",
        ));
    }
    let defaults = GenerateOptions::default();
    let biomes = match &options.biomes {
        Some(names) => names
            .iter()
            .map(|name| {
                Biome::from_name(name).ok_or_else(|| {
                    refused(
                        operation,
                        format!(
                            "{name:?} is not a biome (Water, Plains, Dunes, Mountains, Arctic, \
                             Marsh, Hills, Canyons, Lavascape)"
                        ),
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
        None => defaults.biomes.clone(),
    };
    Ok(GenerateOptions {
        min: region.min,
        max: region.max,
        seed: options
            .seed
            .map_or(defaults.seed, |seed| seed as i64 as u32),
        biomes,
        biome_size: options
            .biome_size
            .unwrap_or(defaults.biome_size)
            .clamp(32.0, 8192.0),
        amplitude: options.amplitude.unwrap_or(defaults.amplitude),
        caves: options.caves.unwrap_or(false),
        erosion: options.erosion.unwrap_or(defaults.erosion).clamp(0.0, 1.0),
        sea_level: options.sea_level.unwrap_or(defaults.sea_level),
    })
}

#[derive(Clone, Copy)]
pub struct TerrainRef<'w> {
    terrain: &'w TerrainComponent,
    algorithms: &'static TerrainAlgorithms,
}

impl<'w> TerrainRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        let algorithms = terrain_algorithms()?;
        match world.instances().component::<TerrainComponent>(id) {
            Some(terrain) => Ok(Self {
                terrain,
                algorithms,
            }),
            None => Err(super::component_view::wrong(world, id, "Terrain")),
        }
    }

    pub fn extents(&self) -> super::Region3 {
        self.terrain
            .field
            .bounds()
            .map_or_else(super::Region3::default, |(min, max)| super::Region3 {
                min,
                max,
            })
    }
}

pub struct TerrainMut<'w> {
    world: &'w mut World,
    id: InstanceId,
}

impl<'w> TerrainMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
        Self { world, id }
    }

    fn terrain(&mut self) -> Result<&mut TerrainComponent, WorldError> {
        terrain_algorithms()?;
        let id = self.id;
        if self
            .world
            .instances()
            .component::<TerrainComponent>(id)
            .is_none()
        {
            return Err(super::component_view::wrong(self.world, id, "Terrain"));
        }
        Ok(self
            .world
            .instances_mut()
            .component_mut::<TerrainComponent>(id)
            .expect("checked"))
    }

    fn material(
        &mut self,
        material: &GroundMaterial,
        operation: &'static str,
    ) -> Result<TerrainMaterial, WorldError> {
        terrain_material(self.terrain()?.field.palette(), material, operation)
    }

    fn solid(
        &mut self,
        material: &GroundMaterial,
        operation: &'static str,
    ) -> Result<TerrainMaterial, WorldError> {
        let found = self.material(material, operation)?;
        if found.is_solid() {
            return Ok(found);
        }
        Err(refused(
            operation,
            "takes no Air: FillRegion takes ground away",
        ))
    }

    fn fill(
        &mut self,
        operation: &'static str,
        material: GroundMaterial,
        shape: Shape,
    ) -> Result<(), WorldError> {
        let material = self.material(&material, operation)?;
        let (min, max) = shape.bounds();
        let span = max - min;
        fillable(span, operation)?;
        self.edit(|algorithms, field| {
            (algorithms.fill)(field, &shape, Some(material).filter(|m| m.is_solid()))
        })
        .map(drop)
    }

    fn edit(
        &mut self,
        edit: impl FnOnce(&TerrainAlgorithms, &mut TerrainField) -> Edited,
    ) -> Result<bool, WorldError> {
        let algorithms = terrain_algorithms()?;
        Ok(edit(algorithms, &mut self.terrain()?.field).tiles > 0)
    }

    fn job(&mut self, edit: FieldEdit) -> Result<TerrainJobHandle, WorldError> {
        self.terrain()?;
        let job = self.world.start_terrain_edit(self.id, edit);
        Ok(self.world.terrain_job_handle(job))
    }
}

#[asterune_macros::api(class = "Terrain", family = "terrain.extent", read = TerrainRef)]
impl TerrainRef<'_> {
    /// The box all of its ground is in.
    #[api(property = "Extents", read_only, ty = "Region3")]
    pub fn extents_property(&self) -> crate::world_api::Region3 {
        self.extents()
    }
}

#[asterune_macros::api(class = "Terrain", family = "terrain.queries", read = TerrainRef)]
impl TerrainRef<'_> {
    /// The height of the ground's top at `(x, z)`, if there is ground.
    #[api(
        method = "GetHeight",
        args = "x, z",
        returns = "number?",
        parallel = "ReadParallel"
    )]
    pub fn get_height(&self, x: f32, z: f32) -> Result<Option<f32>, WorldError> {
        const HIGHEST: f32 = 100_000.0;
        let field = &self.terrain.field;
        Ok((self.algorithms.surface_height)(
            field, x, z, HIGHEST, -HIGHEST,
        ))
    }

    /// About how far `position` is from the surface (below zero in the
    /// ground, exact only near it), which way the surface there faces, and
    /// what it is made of.
    #[api(
        method = "Sample",
        args = "position",
        returns = "(number, Vector3, EnumItem)",
        parallel = "ReadParallel"
    )]
    pub fn sample(
        &self,
        position: glam::Vec3,
    ) -> Result<(f32, glam::Vec3, crate::world_api::Material), WorldError> {
        if !position.is_finite() {
            return Err(refused("Sample", "needs a finite position"));
        }
        let sample = (self.algorithms.sample)(&self.terrain.field, position);
        Ok((
            sample.distance,
            sample.normal,
            crate::world_api::Material::from_index(
                self.terrain.field.palette().wire(sample.material),
            ),
        ))
    }

    /// The landscape's heights over `region`, a metre apart: a row for each
    /// whole Z, along X, not a number where there is no ground (at most
    /// 4,194,304 of them). Caves and overhangs are not in it, nor what
    /// Objects such as a TerrainStamp make of it.
    #[api(
        method = "ReadHeights",
        args = "region",
        returns = "{ { number } }",
        parallel = "ReadParallel"
    )]
    pub fn read_heights(
        &self,
        region: crate::world_api::Region3,
    ) -> Result<crate::world_api::HeightRows, WorldError> {
        let region = near_region(region, "ReadHeights")?;
        let min = Vec2::new(region.min.x, region.min.z).ceil().as_ivec2();
        let max = Vec2::new(region.max.x, region.max.z).floor().as_ivec2();
        let size = (max - min + 1).max(IVec2::ZERO);
        if i64::from(size.x) * i64::from(size.y) > 4_194_304 {
            return Err(refused(
                "ReadHeights",
                "reads at most 4,194,304 heights at once",
            ));
        }
        let heights = (self.algorithms.heights)(&self.terrain.field, min, size);
        Ok(crate::world_api::HeightRows(
            heights
                .chunks(size.x.max(1) as usize)
                .map(<[f32]>::to_vec)
                .collect(),
        ))
    }

    /// The ground in `region`, lifted out for `PasteRegion`: to a quarter
    /// metre in a small box, a metre in a large one (at most 512 m a side).
    #[api(
        method = "CopyRegion",
        returns = "TerrainRegion",
        parallel = "ReadParallel"
    )]
    pub fn copy_region(
        &self,
        region: crate::world_api::Region3,
    ) -> Result<crate::world_api::TerrainCopy, WorldError> {
        let region = near_region(region, "CopyRegion")?;
        let size = region.max - region.min;
        if size.max_element() > 512.0 || size.element_product() > 16_777_216.0 {
            return Err(refused(
                "CopyRegion",
                "copies at most 512 m a side and 16,777,216 m³ at once",
            ));
        }
        Ok(crate::world_api::TerrainCopy(Arc::new((self
            .algorithms
            .copy)(
            &self.terrain.field,
            region.min,
            region.max,
        ))))
    }

    /// The colour `material` is drawn with here.
    #[api(
        method = "GetMaterialColor",
        args = "material",
        arg_types = "EnumItem | string",
        parallel = "ReadParallel"
    )]
    pub fn get_material_color(
        &self,
        material: crate::world_api::GroundMaterial,
    ) -> Result<crate::world_api::Color, WorldError> {
        let palette = self.terrain.field.palette();
        let material = terrain_material(palette, &material, "GetMaterialColor")?;
        Ok(crate::world_api::Color::from_array(palette.color(material)))
    }

    /// The MaterialVariant `material` is drawn with here, if one is chosen.
    #[api(
        method = "GetMaterialVariant",
        args = "material",
        arg_types = "EnumItem | string",
        returns = "string?",
        parallel = "ReadParallel"
    )]
    pub fn get_material_variant(
        &self,
        material: crate::world_api::GroundMaterial,
    ) -> Result<Option<String>, WorldError> {
        let palette = self.terrain.field.palette();
        let material = terrain_material(palette, &material, "GetMaterialVariant")?;
        Ok(palette.variant(material).map(str::to_owned))
    }

    /// How far beds and clefts shape the landscape's steep faces of
    /// `material`, in metres.
    #[api(
        method = "GetMaterialRuggedness",
        args = "material",
        arg_types = "EnumItem | string",
        returns = "number",
        parallel = "ReadParallel"
    )]
    pub fn get_material_ruggedness(
        &self,
        material: crate::world_api::GroundMaterial,
    ) -> Result<f32, WorldError> {
        let palette = self.terrain.field.palette();
        let material = terrain_material(palette, &material, "GetMaterialRuggedness")?;
        Ok(palette.ruggedness(material))
    }

    /// The layers `SetLayer` added, by name.
    #[api(
        method = "GetLayers",
        returns = "{ [string]: TerrainLayer }",
        parallel = "ReadParallel"
    )]
    pub fn get_layers(&self) -> Result<crate::world_api::TerrainLayers, WorldError> {
        let palette = self.terrain.field.palette();
        let layer = |(material, entry): (TerrainMaterial, &PaletteEntry)| {
            let layer = TerrainLayer {
                material: Some(super::Material::from_index(palette.wire(material))),
                variant: entry.variant.clone(),
                color: entry.color.map(super::Color::from_array),
                ruggedness: entry.ruggedness,
            };
            (palette.name(material).to_owned(), layer)
        };
        Ok(TerrainLayers(palette.layers().map(layer).collect()))
    }

    /// The rules `SetMaterialRules` set.
    #[api(
        method = "GetMaterialRules",
        returns = "{ TerrainRule }",
        parallel = "ReadParallel"
    )]
    pub fn get_material_rules(&self) -> Result<crate::world_api::TerrainRules, WorldError> {
        let palette = self.terrain.field.palette();
        let range =
            |range: Option<[f32; 2]>| range.map(|[low, high]| super::NumberRange::new(low, high));
        Ok(TerrainRules(
            palette
                .rules
                .iter()
                .map(|rule| TerrainRule {
                    material: ground_material(palette, rule.material),
                    over: rule
                        .over
                        .iter()
                        .map(|material| ground_material(palette, *material))
                        .collect(),
                    slope: range(rule.slope),
                    height: range(rule.height),
                    flow: range(rule.flow),
                    sediment: range(rule.sediment),
                    softness: Some(rule.softness),
                    breakup: Some(rule.breakup),
                })
                .collect(),
        ))
    }

    /// Where water would run and gather on the landscape in `region`, the
    /// largest first: rivers as places for a Curve with how wide each is
    /// there, and lakes as a place on the surface over the deepest one.
    #[api(
        method = "TraceWater",
        args = "region, options",
        arg_types = "Region3, { SeaLevel: number?, Rivers: number?, LeastLand: number? }?",
        returns = "TracedWater",
        parallel = "ReadParallel"
    )]
    pub fn trace_water(
        &self,
        region: crate::world_api::Region3,
        options: Option<crate::world_api::TraceSettings>,
    ) -> Result<crate::world_api::TracedWater, WorldError> {
        const OP: &str = "TraceWater";
        const MOST: f32 = 8192.0;
        let region = near_region(region, OP)?;
        if (region.max - region.min).xz().max_element() > MOST {
            return Err(refused(OP, "looks at 8,192 m a side at most"));
        }
        let (min, max) = (region.min.xz().as_ivec2(), region.max.xz().as_ivec2());
        let given = options.unwrap_or_default();
        let plain = TraceOptions::default();
        let options = TraceOptions {
            sea: given.sea_level.unwrap_or(plain.sea),
            most: given
                .rivers
                .map_or(plain.most, |most| most.clamp(0.0, 64.0) as usize),
            least_land: given.least_land.unwrap_or(plain.least_land).max(100.0),
        };
        let traced = (self.algorithms.trace)(&self.terrain.field, min, max, &options);
        Ok(TracedWater(traced))
    }
}

#[asterune_macros::api(class = "Terrain", family = "terrain.edits", read = TerrainRef)]
impl TerrainMut<'_> {
    /// Lays a landscape from `(x, z)` on: `heights` a metre apart, a row for
    /// each Z along X, all of `material`. What was there goes; a height that
    /// is not a number leaves no ground.
    #[api(
        method = "WriteHeights",
        args = "x, z, heights, material",
        arg_types = "number, number, { { number } }, EnumItem | string",
        parallel = "SerialOnly"
    )]
    pub fn write_heights(
        &mut self,
        x: i32,
        z: i32,
        heights: crate::world_api::HeightRows,
        material: crate::world_api::GroundMaterial,
    ) -> Result<(), WorldError> {
        const OP: &str = "WriteHeights";
        let material = self.solid(&material, OP)?;
        let width = heights.0.first().map_or(0, Vec::len);
        if heights.0.iter().any(|row| row.len() != width) {
            return Err(refused(OP, "every row must be as long as the first"));
        }
        if width.max(heights.0.len()) as f32 > WIDEST {
            return Err(refused(OP, "writes at most 4,096 m a side at once"));
        }
        if width == 0 {
            return Ok(());
        }
        if x.unsigned_abs().max(z.unsigned_abs()) as f32 > FARTHEST {
            return Err(refused(
                OP,
                "writes within 1,000,000 m of the middle of the world",
            ));
        }
        let (min, size) = (
            IVec2::new(x, z),
            IVec2::new(width as i32, heights.0.len() as i32),
        );
        let heights = heights.0.concat();
        self.edit(|algorithms, field| (algorithms.lay)(field, min, size, &heights, material))
            .map(drop)
    }

    /// Fills the box of `size` at `transform` with `material`.
    #[api(
        method = "FillBlock",
        args = "transform, size, material",
        arg_types = "Transform, Vector3, EnumItem | string",
        parallel = "SerialOnly"
    )]
    pub fn fill_block(
        &mut self,
        transform: crate::world_api::Transform,
        size: glam::Vec3,
        material: crate::world_api::GroundMaterial,
    ) -> Result<(), WorldError> {
        self.fill(
            "FillBlock",
            material,
            Shape::Block {
                position: transform.position,
                rotation: transform.rotation,
                size,
            },
        )
    }

    /// Fills the ball of `radius` round `center` with `material`.
    #[api(
        method = "FillBall",
        args = "center, radius, material",
        arg_types = "Vector3, number, EnumItem | string",
        parallel = "SerialOnly"
    )]
    pub fn fill_ball(
        &mut self,
        center: glam::Vec3,
        radius: f32,
        material: crate::world_api::GroundMaterial,
    ) -> Result<(), WorldError> {
        self.fill(
            "FillBall",
            material,
            Shape::Ball {
                center,
                radius: radius.max(0.0),
            },
        )
    }

    /// Fills the cylinder of `height` and `radius` at `transform` (its axis
    /// along the frame's Y) with `material`.
    #[api(
        method = "FillCylinder",
        args = "transform, height, radius, material",
        arg_types = "Transform, number, number, EnumItem | string",
        parallel = "SerialOnly"
    )]
    pub fn fill_cylinder(
        &mut self,
        transform: crate::world_api::Transform,
        height: f32,
        radius: f32,
        material: crate::world_api::GroundMaterial,
    ) -> Result<(), WorldError> {
        self.fill(
            "FillCylinder",
            material,
            Shape::Cylinder {
                position: transform.position,
                rotation: transform.rotation,
                height: height.abs(),
                radius: radius.max(0.0),
            },
        )
    }

    /// Fills the wedge of `size` at `transform` with `material`.
    #[api(
        method = "FillWedge",
        args = "transform, size, material",
        arg_types = "Transform, Vector3, EnumItem | string",
        parallel = "SerialOnly"
    )]
    pub fn fill_wedge(
        &mut self,
        transform: crate::world_api::Transform,
        size: glam::Vec3,
        material: crate::world_api::GroundMaterial,
    ) -> Result<(), WorldError> {
        self.fill(
            "FillWedge",
            material,
            Shape::Wedge {
                position: transform.position,
                rotation: transform.rotation,
                size,
            },
        )
    }

    /// Fills the capsule of `radius` from `from` to `to` with `material`.
    #[api(
        method = "FillCapsule",
        args = "from, to, radius, material",
        arg_types = "Vector3, Vector3, number, EnumItem | string",
        parallel = "SerialOnly"
    )]
    pub fn fill_capsule(
        &mut self,
        from: glam::Vec3,
        to: glam::Vec3,
        radius: f32,
        material: crate::world_api::GroundMaterial,
    ) -> Result<(), WorldError> {
        self.fill(
            "FillCapsule",
            material,
            Shape::Capsule {
                from,
                to,
                radius: radius.max(0.0),
            },
        )
    }

    /// Fills the box `region` with `material`.
    #[api(
        method = "FillRegion",
        args = "region, material",
        arg_types = "Region3, EnumItem | string",
        parallel = "SerialOnly"
    )]
    pub fn fill_region(
        &mut self,
        region: crate::world_api::Region3,
        material: crate::world_api::GroundMaterial,
    ) -> Result<(), WorldError> {
        finite_region(region, "FillRegion")?;
        self.fill("FillRegion", material, box_of(region))
    }

    /// Turns `sourceMaterial` into `targetMaterial` in `region`.
    #[api(
        method = "ReplaceMaterial",
        args = "region, sourceMaterial, targetMaterial",
        arg_types = "Region3, EnumItem | string, EnumItem | string",
        parallel = "SerialOnly"
    )]
    pub fn replace_material(
        &mut self,
        region: crate::world_api::Region3,
        source: crate::world_api::GroundMaterial,
        target: crate::world_api::GroundMaterial,
    ) -> Result<(), WorldError> {
        finite_region(region, "ReplaceMaterial")?;
        let from = self.solid(&source, "ReplaceMaterial")?;
        let to = self.solid(&target, "ReplaceMaterial")?;
        self.edit(|algorithms, field| {
            (algorithms.replace_material)(field, region.min, region.max, from, to)
        })
        .map(drop)
    }

    /// Takes all of the ground away.
    #[api(method = "Clear", parallel = "SerialOnly")]
    pub fn clear(&mut self) -> Result<(), WorldError> {
        self.terrain()?.field.clear();
        Ok(())
    }

    /// Stamps a brush of `radius` at `center`: `operation` is Add, Subtract,
    /// Grow, Erode, Smooth, Flatten, Paint or Replace; whether anything
    /// changed.
    #[api(
        method = "Sculpt",
        args = "operation, center, radius, options",
        arg_types = "string, Vector3, number, table?",
        returns = "boolean",
        parallel = "SerialOnly"
    )]
    pub fn sculpt(
        &mut self,
        operation: String,
        center: glam::Vec3,
        radius: f32,
        options: Option<crate::world_api::SculptOptions>,
    ) -> Result<bool, WorldError> {
        const OP: &str = "Sculpt";
        if !center.is_finite() || !radius.is_finite() || radius <= 0.0 {
            return Err(refused(OP, "needs a finite centre and a radius above zero"));
        }
        let options = options.unwrap_or_default();
        let shape = match &options.shape {
            Some(name) => BrushShape::from_name(name).ok_or_else(|| {
                refused(
                    OP,
                    format!("Shape is Sphere, Cube or Cylinder, not {name:?}"),
                )
            })?,
            None => BrushShape::Sphere,
        };
        let material = match &options.material {
            Some(material) => self.solid(material, OP)?,
            None => TerrainMaterial::GRASS,
        };
        let brush = Brush {
            shape,
            center,
            radius: radius.min(512.0),
            half_height: options
                .height
                .map_or(radius, |height| (height * 0.5).max(0.5))
                .min(512.0),
            rotation: options
                .rotation
                .map_or(Quat::IDENTITY, |frame| frame.rotation),
            strength: options.strength.unwrap_or(1.0),
            falloff: options.falloff.unwrap_or(0.0),
            material,
            auto_material: options.auto_material.unwrap_or(false),
            within: None,
        };
        let op = match operation.as_str() {
            "Add" => SculptOp::Add,
            "Subtract" => SculptOp::Subtract,
            "Grow" => SculptOp::Grow,
            "Erode" => SculptOp::Erode,
            "Smooth" => SculptOp::Smooth,
            "Paint" => SculptOp::Paint,
            "Flatten" => SculptOp::Flatten {
                point: options.plane_position.unwrap_or(center),
                normal: options.plane_normal.unwrap_or(Vec3::Y),
                mode: match &options.flatten_mode {
                    Some(name) => FlattenMode::from_name(name).ok_or_else(|| {
                        refused(
                            OP,
                            format!("FlattenMode is Both, Erode or Grow, not {name:?}"),
                        )
                    })?,
                    None => FlattenMode::Both,
                },
            },
            "Replace" => SculptOp::Replace {
                from: self.solid(
                    options
                        .from
                        .as_ref()
                        .ok_or_else(|| refused(OP, "\"Replace\" needs a From material"))?,
                    OP,
                )?,
            },
            other => {
                return Err(refused(
                    OP,
                    format!(
                        "{other:?} is not an operation (Add, Subtract, Grow, Erode, Smooth, \
                         Flatten, Paint, Replace)"
                    ),
                ));
            }
        };
        self.edit(|algorithms, field| (algorithms.sculpt)(field, op, &brush))
    }

    /// Fills `region` with a generated landscape in place of what was
    /// there; whether anything changed.
    #[api(
        method = "Generate",
        args = "region, options",
        arg_types = "Region3, table?",
        returns = "boolean",
        parallel = "SerialOnly"
    )]
    pub fn generate(
        &mut self,
        region: crate::world_api::Region3,
        options: Option<crate::world_api::GenerateSettings>,
    ) -> Result<bool, WorldError> {
        let options = generate_options(region, &options.unwrap_or_default(), "Generate")?;
        self.edit(|algorithms, field| (algorithms.generate)(field, &options, &mut |_| true))
    }

    /// Raises ground over `region` from a heightmap image (and colours it
    /// from a colour map); whether anything changed. In a browser it yields
    /// while a texture graph's image is being made.
    #[api(
        method = "ImportHeightmap",
        args = "region, heightmap, colormap, material",
        arg_types = "Region3, string, string?, (EnumItem | string)?",
        returns = "boolean",
        parallel = "SerialOnly"
    )]
    pub fn import_heightmap(
        &mut self,
        region: crate::world_api::Region3,
        heightmap: String,
        colormap: Option<String>,
        material: Option<crate::world_api::GroundMaterial>,
    ) -> Result<bool, WorldError> {
        const OP: &str = "ImportHeightmap";
        let region = near_region(region, OP)?;
        if (region.max - region.min).xz().max_element() > WIDEST {
            return Err(refused(OP, "covers at most 4,096 m a side"));
        }
        let read = |reference: &str| {
            crate::assets::read_content(reference, crate::assets::AssetKind::Image)
                .map_err(|error| refused(OP, format!("could not read {reference}: {error}")))
        };
        let heights = (terrain_algorithms()?.decode_heightmap)(&read(&heightmap)?)
            .map_err(|error| refused(OP, format!("{heightmap}: {error}")))?;
        let colors = match colormap.as_deref().filter(|name| !name.is_empty()) {
            Some(name) => Some(
                (terrain_algorithms()?.decode_colormap)(&read(name)?)
                    .map_err(|error| refused(OP, format!("{name}: {error}")))?,
            ),
            None => None,
        };
        let material = match material {
            Some(material) => self.solid(&material, OP)?,
            None => TerrainMaterial::GRASS,
        };
        let options = ImportOptions {
            min: region.min,
            max: region.max,
            material,
        };
        self.edit(|algorithms, field| {
            (algorithms.import_heightmap)(field, &heights, colors.as_ref(), &options)
        })
    }

    /// Sets a copied `region` down with its low corner at `corner`: its air
    /// too, unless `pasteAir` is false; whether anything changed.
    #[api(
        method = "PasteRegion",
        args = "region, corner, pasteAir",
        arg_types = "TerrainRegion, Vector3, boolean?",
        returns = "boolean",
        parallel = "SerialOnly"
    )]
    pub fn paste_region(
        &mut self,
        region: crate::world_api::TerrainCopy,
        corner: glam::Vec3,
        paste_air: Option<bool>,
    ) -> Result<bool, WorldError> {
        if !corner.is_finite() {
            return Err(refused("PasteRegion", "needs a finite corner"));
        }
        self.edit(|algorithms, field| {
            (algorithms.paste)(field, &region.0, corner, paste_air.unwrap_or(true))
        })
    }
}

#[asterune_macros::api(class = "Terrain", family = "terrain.materials", read = TerrainRef)]
impl TerrainMut<'_> {
    /// Draws `material` in `value` here (its own colour again when `value`
    /// is its default).
    #[api(
        method = "SetMaterialColor",
        args = "material, value",
        arg_types = "EnumItem | string, Color",
        parallel = "SerialOnly"
    )]
    pub fn set_material_color(
        &mut self,
        material: crate::world_api::GroundMaterial,
        value: crate::world_api::Color,
    ) -> Result<(), WorldError> {
        let material = self.solid(&material, "SetMaterialColor")?;
        let color = shown(value);
        self.terrain()?.field.edit_palette(|palette| {
            let own = palette.base(material).default_color();
            palette.change(material, |entry| {
                entry.color = Some(color).filter(|color| *color != own);
            });
        });
        Ok(())
    }

    /// Draws `material` with the MaterialVariant named `variant` here (its
    /// own look again when nil or empty).
    #[api(
        method = "SetMaterialVariant",
        args = "material, variant",
        arg_types = "EnumItem | string, string?",
        parallel = "SerialOnly"
    )]
    pub fn set_material_variant(
        &mut self,
        material: crate::world_api::GroundMaterial,
        variant: Option<String>,
    ) -> Result<(), WorldError> {
        let material = self.solid(&material, "SetMaterialVariant")?;
        let variant = variant.filter(|name| !name.is_empty());
        self.terrain()?.field.edit_palette(|palette| {
            palette.change(material, |entry| entry.variant = variant);
        });
        Ok(())
    }

    /// Shapes the landscape's steep faces of `material` with beds and clefts
    /// up to `metres` deep (0 to 3; nil for its own). What was filled or
    /// sculpted by hand stays as it is.
    #[api(
        method = "SetMaterialRuggedness",
        args = "material, metres",
        arg_types = "EnumItem | string, number?",
        parallel = "SerialOnly"
    )]
    pub fn set_material_ruggedness(
        &mut self,
        material: crate::world_api::GroundMaterial,
        metres: Option<f32>,
    ) -> Result<(), WorldError> {
        let material = self.solid(&material, "SetMaterialRuggedness")?;
        self.terrain()?.field.edit_palette(|palette| {
            palette.change(material, |entry| entry.ruggedness = metres.map(rugged));
        });
        Ok(())
    }

    /// Adds a layer: a material of this terrain's own, which everything here
    /// that takes a material takes by its `name`. One of that name is changed
    /// (a terrain has at most 127).
    #[api(
        method = "SetLayer",
        args = "name, layer",
        arg_types = "string, TerrainLayer",
        parallel = "SerialOnly"
    )]
    pub fn set_layer(
        &mut self,
        name: String,
        layer: crate::world_api::TerrainLayer,
    ) -> Result<(), WorldError> {
        const OP: &str = "SetLayer";
        if name.is_empty() || TerrainMaterial::from_name(&name).is_some() {
            return Err(refused(OP, "needs a name no material has"));
        }
        let material = layer.material.unwrap_or(super::Material::GROUND);
        let material = TerrainMaterial::from_part_material(material.value())
            .filter(|material| material.is_solid())
            .ok_or_else(|| refused(OP, format!("{} makes no ground", material.name())))?;
        let entry = PaletteEntry {
            name: Some(name),
            material: Some(material),
            variant: layer.variant.filter(|name| !name.is_empty()),
            color: layer.color.map(shown),
            ruggedness: layer.ruggedness.map(rugged),
        };
        let mut added = None;
        self.terrain()?
            .field
            .edit_palette(|palette| added = palette.set_layer(entry));
        added
            .map(drop)
            .ok_or_else(|| refused(OP, "the terrain has all the layers it can"))
    }

    /// Takes a layer away. Ground made of it turns into the material the
    /// layer was; rules that lay it go.
    #[api(
        method = "RemoveLayer",
        args = "name",
        arg_types = "string",
        parallel = "SerialOnly"
    )]
    pub fn remove_layer(&mut self, name: String) -> Result<(), WorldError> {
        let palette = Arc::clone(self.terrain()?.field.palette());
        let Some((layer, _)) = palette
            .layers()
            .find(|(_, entry)| entry.name.as_deref() == Some(&name))
        else {
            return Err(refused("RemoveLayer", format!("there is no layer {name}")));
        };
        let base = palette.base(layer);
        self.edit(|algorithms, field| {
            let edited = (algorithms.replace_material)(
                field,
                Vec3::NEG_INFINITY,
                Vec3::INFINITY,
                layer,
                base,
            );
            field.edit_palette(|palette| palette.remove_layer(layer));
            edited
        })
        .map(drop)
    }

    /// Lays materials by where the landscape is steep, high or wet, the later
    /// rule over the earlier and none of them over what was painted (at most
    /// 64).
    #[api(
        method = "SetMaterialRules",
        args = "rules",
        arg_types = "{ TerrainRule }",
        parallel = "SerialOnly"
    )]
    pub fn set_material_rules(
        &mut self,
        rules: crate::world_api::TerrainRules,
    ) -> Result<(), WorldError> {
        const OP: &str = "SetMaterialRules";
        if rules.0.len() > MOST_RULES {
            return Err(refused(OP, "takes at most 64 rules"));
        }
        let end = |value: f32, open: f32| if value.is_nan() { open } else { value };
        let range = |range: Option<super::NumberRange>| {
            range.map(|range| {
                [
                    end(range.min, f32::NEG_INFINITY),
                    end(range.max, f32::INFINITY),
                ]
            })
        };
        let part = |value: Option<f32>, own: f32| match value {
            Some(value) if value.is_finite() => value.clamp(0.0, 1.0),
            _ => own,
        };
        let plain = MaterialRule::default();
        let rules = rules
            .0
            .iter()
            .map(|rule| {
                Ok(MaterialRule {
                    material: self.solid(&rule.material, OP)?,
                    over: rule
                        .over
                        .iter()
                        .map(|material| self.solid(material, OP))
                        .collect::<Result<_, _>>()?,
                    slope: range(rule.slope),
                    height: range(rule.height),
                    flow: range(rule.flow),
                    sediment: range(rule.sediment),
                    softness: part(rule.softness, plain.softness),
                    breakup: part(rule.breakup, plain.breakup),
                })
            })
            .collect::<Result<Vec<_>, WorldError>>()?;
        self.terrain()?
            .field
            .edit_palette(|palette| palette.rules = rules);
        Ok(())
    }
}

#[asterune_macros::api(class = "Terrain", family = "terrain.jobs", read = TerrainRef)]
impl TerrainMut<'_> {
    /// [`TerrainMut::fill_region`] on another thread.
    #[api(
        method = "FillRegionAsync",
        args = "region, material",
        arg_types = "Region3, EnumItem | string",
        returns = "TerrainJob",
        parallel = "SerialOnly"
    )]
    pub fn fill_region_async(
        &mut self,
        region: crate::world_api::Region3,
        material: crate::world_api::GroundMaterial,
    ) -> Result<crate::world::terrain_jobs::TerrainJobHandle, WorldError> {
        const OP: &str = "FillRegionAsync";
        finite_region(region, OP)?;
        fillable(region.max - region.min, OP)?;
        let material = self.material(&material, OP)?;
        let fill = terrain_algorithms()?.fill;
        self.job(Arc::new(move |field, _| {
            let material = Some(material).filter(|material| material.is_solid());
            fill(field, &box_of(region), material);
        }))
    }

    /// Takes the ground in `region` away, on another thread.
    #[api(
        method = "ClearRegionAsync",
        args = "region",
        returns = "TerrainJob",
        parallel = "SerialOnly"
    )]
    pub fn clear_region_async(
        &mut self,
        region: crate::world_api::Region3,
    ) -> Result<crate::world::terrain_jobs::TerrainJobHandle, WorldError> {
        self.fill_region_async(region, "Air".into())
    }

    /// [`TerrainMut::replace_material`] on another thread.
    #[api(
        method = "ReplaceMaterialAsync",
        args = "region, sourceMaterial, targetMaterial",
        arg_types = "Region3, EnumItem | string, EnumItem | string",
        returns = "TerrainJob",
        parallel = "SerialOnly"
    )]
    pub fn replace_material_async(
        &mut self,
        region: crate::world_api::Region3,
        source: crate::world_api::GroundMaterial,
        target: crate::world_api::GroundMaterial,
    ) -> Result<crate::world::terrain_jobs::TerrainJobHandle, WorldError> {
        finite_region(region, "ReplaceMaterialAsync")?;
        let from = self.solid(&source, "ReplaceMaterialAsync")?;
        let to = self.solid(&target, "ReplaceMaterialAsync")?;
        let replace = terrain_algorithms()?.replace_material;
        self.job(Arc::new(move |field, _| {
            replace(field, region.min, region.max, from, to);
        }))
    }

    /// [`TerrainMut::generate`] on another thread.
    #[api(
        method = "GenerateAsync",
        args = "region, options",
        arg_types = "Region3, { [string]: any }?",
        returns = "TerrainJob",
        parallel = "SerialOnly"
    )]
    pub fn generate_async(
        &mut self,
        region: crate::world_api::Region3,
        options: Option<crate::world_api::GenerateSettings>,
    ) -> Result<crate::world::terrain_jobs::TerrainJobHandle, WorldError> {
        let options = generate_options(region, &options.unwrap_or_default(), "GenerateAsync")?;
        let generate = terrain_algorithms()?.generate;
        self.job(Arc::new(move |field, progress| {
            generate(field, &options, &mut |done| progress.report(done));
        }))
    }
}

impl<'w> super::WorldRead<'w> {
    pub fn terrain(&self) -> Result<TerrainRef<'w>, WorldError> {
        let id = self
            .world
            .terrain_id()
            .ok_or_else(|| refused("Terrain", "this place has no Terrain"))?;
        TerrainRef::of(self.world, id)
    }
}

impl super::WorldEdit<'_> {
    pub fn terrain_mut(&mut self) -> Result<TerrainMut<'_>, WorldError> {
        let id = self
            .world
            .terrain_id()
            .ok_or_else(|| refused("Terrain", "this place has no Terrain"))?;
        TerrainRef::of(self.world, id)?;
        Ok(TerrainMut::unchecked(self.world, id))
    }
}
