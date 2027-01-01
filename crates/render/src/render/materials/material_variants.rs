use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use asterune_core_types::materials::MaterialChannels;
use asterune_runtime::world::World;

use crate::render::materials::material_library::{
    FLAG_VARIANT, GpuMaterialEntry, MATERIAL_VARIANT_ROWS, installed_material_library,
    material_slot, packed_material, table_row,
};
use crate::render::materials::surface_shaders;
use crate::render::world_variants::MaterialFacts;

#[derive(Clone, Debug, PartialEq)]
pub struct MaterialVariantDescription {
    pub name: String,
    pub base_material: u8,
    pub material_asset: String,
    pub metres_per_tile: f32,
    pub roughness: f32,
    pub metalness: f32,
    pub channels: MaterialChannels,
    pub surface_shader: String,
    pub shader_params: Vec<[f32; 4]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceAppearanceDescription {
    pub part: u64,
    pub color: [f32; 3],
    pub roughness: f32,
    pub metalness: f32,
    pub channels: MaterialChannels,
    pub variant: Option<(String, u8)>,
}

pub fn material_variants(world: &World) -> Vec<MaterialVariantDescription> {
    use asterune_runtime::instance::{ClassId, ComponentClass, InstanceComponent};
    let instances = world.instances();
    let Some(service) = world.data_model.get_service(ClassId::Materials) else {
        return Vec::new();
    };
    instances
        .component_ids(ComponentClass::VisualEffect)
        .iter()
        .filter_map(|id| {
            let node = instances.get(*id)?;
            let InstanceComponent::MaterialVariant(variant) = &node.component else {
                return None;
            };
            if !instances.is_descendant_of(node.id, service) {
                return None;
            }
            Some(MaterialVariantDescription {
                name: node.name.clone(),
                base_material: variant.base_material,
                material_asset: variant.material_asset.clone(),
                metres_per_tile: variant.metres_per_tile,
                roughness: variant.roughness,
                metalness: variant.metalness,
                channels: variant.channels,
                surface_shader: variant.effective_shader(instances).to_owned(),
                shader_params: variant.shader_params.clone(),
            })
        })
        .collect()
}

pub fn surface_appearances(world: &World) -> Vec<SurfaceAppearanceDescription> {
    use asterune_runtime::instance::object::ComponentKind;
    world
        .instances()
        .builtin_ids(ComponentKind::Renderable)
        .iter()
        .filter_map(|&part| {
            let look = world.world_object(part)?.renderable.as_ref()?;
            let surface = look.surface.as_deref()?;
            Some(SurfaceAppearanceDescription {
                part,
                color: surface.color,
                roughness: surface.roughness,
                metalness: surface.metalness,
                channels: surface.channels,
                variant: look
                    .material_variant
                    .as_deref()
                    .map(|variant| (variant.to_owned(), look.material)),
            })
        })
        .chain(entity_surfaces(world.entities()))
        .collect()
}

fn entity_surfaces(
    entities: &asterune_runtime::entities::Entities,
) -> impl Iterator<Item = SurfaceAppearanceDescription> {
    entities.meshes().iter().flat_map(|(_, asset)| {
        (0..asset.part_shapes().len()).filter_map(|part| entity_surface(asset, part))
    })
}

pub fn entity_surface(
    asset: &asterune_runtime::entities::MeshAsset,
    part: usize,
) -> Option<SurfaceAppearanceDescription> {
    let worn = asset.part_worn(part)?;
    let material = match &asset.source {
        asterune_runtime::entities::MeshSource::Parts(parts) => parts.get(part)?.material,
        _ => None,
    };
    Some(SurfaceAppearanceDescription {
        part: 0,
        color: worn.surface.color,
        roughness: worn.surface.roughness,
        metalness: worn.surface.metalness,
        channels: worn.surface.channels,
        variant: worn
            .variant
            .clone()
            .map(|variant| (variant, material.unwrap_or(asset.material))),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum VariantKey {
    Named { name: String, material: u8 },
    Surface(Vec<u8>, Option<(String, u8)>),
    ShaderParameters { name: String, material: u8 },
    Clock,
    Free,
}

#[derive(Default)]
struct VariantSlots {
    slots: std::collections::HashMap<VariantKey, u32>,
    keys: Vec<VariantKey>,
    free: Vec<u32>,
    generation: u64,
}

impl VariantSlots {
    fn slot(&mut self, key: VariantKey) -> u32 {
        if let Some(slot) = self.slots.get(&key) {
            return *slot;
        }
        let slot = if let Some(slot) = self.free.pop() {
            self.keys[slot as usize - 1] = key.clone();
            slot
        } else if self.keys.len() < MATERIAL_VARIANT_ROWS {
            self.keys.push(key.clone());
            self.keys.len() as u32
        } else {
            return 0;
        };
        self.slots.insert(key, slot);
        self.generation += 1;
        slot
    }

    fn release_surfaces(&mut self, live: &std::collections::HashSet<VariantKey>) {
        for (index, key) in self.keys.iter_mut().enumerate() {
            if matches!(key, VariantKey::Surface(..)) && !live.contains(key) {
                self.slots.remove(key);
                *key = VariantKey::Free;
                self.free.push(index as u32 + 1);
                self.generation += 1;
            }
        }
    }
}

static VARIANT_SLOTS: std::sync::OnceLock<std::sync::Mutex<VariantSlots>> =
    std::sync::OnceLock::new();

fn variant_slots() -> std::sync::MutexGuard<'static, VariantSlots> {
    VARIANT_SLOTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn installed_variant_slot(name: &str, material: u8) -> u32 {
    if name.is_empty() {
        return 0;
    }
    variant_slots().slot(VariantKey::Named {
        name: name.to_owned(),
        material,
    })
}

pub fn surface_appearance_slot(surface: &SurfaceAppearanceDescription) -> u32 {
    variant_slots().slot(surface_key(surface))
}

fn surface_key(surface: &SurfaceAppearanceDescription) -> VariantKey {
    let mut row = GpuMaterialEntry::procedural();
    row.flags |= FLAG_VARIANT;
    row.tint = [surface.color[0], surface.color[1], surface.color[2], 1.0];
    row.overrides = [surface.roughness, surface.metalness, 0.0, 0.0];
    row.apply_channels(&surface.channels);
    VariantKey::Surface(bytemuck::bytes_of(&row).to_vec(), surface.variant.clone())
}

fn clock_slot() -> Option<u32> {
    let slots = variant_slots();
    slots.slots.get(&VariantKey::Clock).copied()
}

pub(crate) fn with_variant(packed: u32, slot: u32) -> u32 {
    (packed & 0xffff) | (slot.min(0xffff) << 16)
}

fn warn_once(message: String) {
    static WARNED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let mut warned = WARNED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if warned.len() < 1024 && warned.insert(message.clone()) {
        tracing::warn!("{message}");
    }
}

pub(crate) fn variant_rows(
    table: &[GpuMaterialEntry],
    variants: &[MaterialVariantDescription],
    _surfaces: &[SurfaceAppearanceDescription],
) -> Vec<GpuMaterialEntry> {
    if variants
        .iter()
        .any(|variant| !variant.surface_shader.is_empty())
    {
        let mut slots = variant_slots();
        let clock = slots.slot(VariantKey::Clock);
        for variant in variants
            .iter()
            .filter(|variant| !variant.surface_shader.is_empty())
        {
            slots.slot(VariantKey::ShaderParameters {
                name: variant.name.clone(),
                material: variant.base_material,
            });
        }
        drop(slots);
        surface_shaders::set_clock_row(clock);
    }
    let keys = variant_slots().keys.clone();
    let slot_of = |wanted: &VariantKey| {
        keys.iter()
            .position(|key| key == wanted)
            .map_or(0, |index| index as u32 + 1)
    };
    let library = installed_material_library();
    let base_row = |asset: &str, material: u8| {
        let packed = packed_material(material, material_slot(&library, asset));
        table
            .get(table_row(packed))
            .copied()
            .unwrap_or_else(GpuMaterialEntry::procedural)
    };
    keys.iter()
        .map(|key| match key {
            VariantKey::Named { name, material } => {
                let variant = variants
                    .iter()
                    .find(|variant| variant.name == *name && variant.base_material == *material)
                    .or_else(|| variants.iter().find(|variant| variant.name == *name));
                let Some(variant) = variant else {
                    return GpuMaterialEntry::procedural();
                };
                let mut row = base_row(&variant.material_asset, variant.base_material);
                row.flags |= FLAG_VARIANT;
                row.tint[3] = f32::from(variant.base_material);
                row.overrides = [
                    variant.roughness,
                    variant.metalness,
                    if variant.metres_per_tile > 0.0 {
                        0.28 / variant.metres_per_tile
                    } else {
                        0.0
                    },
                    0.0,
                ];
                row.apply_channels(&variant.channels);
                if !variant.surface_shader.is_empty() {
                    match surface_shaders::script_index(&variant.surface_shader) {
                        Ok(index) => row.run_script(
                            index,
                            slot_of(&VariantKey::ShaderParameters {
                                name: variant.name.clone(),
                                material: variant.base_material,
                            }),
                        ),
                        Err(error) => warn_once(format!(
                            "MaterialVariant {:?} SurfaceShader failed: {error}",
                            variant.name
                        )),
                    }
                }
                row
            }
            VariantKey::ShaderParameters { name, material } => variants
                .iter()
                .find(|variant| variant.name == *name && variant.base_material == *material)
                .map_or_else(GpuMaterialEntry::procedural, |variant| {
                    GpuMaterialEntry::script_parameters(&variant.shader_params)
                }),
            VariantKey::Clock => GpuMaterialEntry::script_clock(0.0),
            VariantKey::Surface(bytes, variant) => {
                let mut row: GpuMaterialEntry = bytemuck::pod_read_unaligned(bytes);
                let scripted = variant.as_ref().and_then(|(name, material)| {
                    variants.iter().find(|known| {
                        known.name == *name
                            && known.base_material == *material
                            && !known.surface_shader.is_empty()
                    })
                });
                if let Some(scripted) = scripted
                    && let Ok(index) = surface_shaders::script_index(&scripted.surface_shader)
                {
                    row.run_script(
                        index,
                        slot_of(&VariantKey::ShaderParameters {
                            name: scripted.name.clone(),
                            material: scripted.base_material,
                        }),
                    );
                }
                row
            }
            VariantKey::Free => GpuMaterialEntry::procedural(),
        })
        .collect()
}

fn unresolved(variants: &[MaterialVariantDescription]) -> Vec<String> {
    let mut names: Vec<String> = variant_slots()
        .keys
        .iter()
        .filter_map(|key| match key {
            VariantKey::Named { name, .. } => Some(name),
            _ => None,
        })
        .filter(|name| variants.iter().all(|variant| variant.name != **name))
        .cloned()
        .collect();
    names.sort();
    names.dedup();
    names
}

#[derive(Default)]
pub(crate) struct MaterialRows {
    table: Vec<GpuMaterialEntry>,
    variants: Vec<GpuMaterialEntry>,
    last: Option<(
        Vec<MaterialVariantDescription>,
        Vec<SurfaceAppearanceDescription>,
        u64,
    )>,
    revision: u64,
    unresolved: Vec<String>,
}

impl MaterialRows {
    pub(crate) fn new(table: &[GpuMaterialEntry]) -> Self {
        Self {
            table: table[..table.len().saturating_sub(MATERIAL_VARIANT_ROWS)].to_vec(),
            variants: Vec::new(),
            last: None,
            revision: 0,
            unresolved: Vec::new(),
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn unresolved(&self) -> &[String] {
        &self.unresolved
    }

    pub(crate) fn row(&self, packed: u32) -> GpuMaterialEntry {
        let variant = (packed >> 16) as usize;
        if variant > 0
            && let Some(row) = self.variants.get(variant - 1)
            && row.flags & FLAG_VARIANT != 0
        {
            return *row;
        }
        self.table
            .get(table_row(packed))
            .copied()
            .unwrap_or_else(GpuMaterialEntry::procedural)
    }

    pub(crate) fn update(
        &mut self,
        queue: &wgpu::Queue,
        buffer: &wgpu::Buffer,
        variants: Vec<MaterialVariantDescription>,
        surfaces: Vec<SurfaceAppearanceDescription>,
    ) -> bool {
        {
            let live = surfaces.iter().map(surface_key).collect();
            variant_slots().release_surfaces(&live);
        }
        let handed_out = variant_slots().generation;
        if self
            .last
            .as_ref()
            .is_some_and(|(v, s, n)| *v == variants && *s == surfaces && *n == handed_out)
        {
            return false;
        }
        let rows = variant_rows(&self.table, &variants, &surfaces);
        let base = (self.table.len() * std::mem::size_of::<GpuMaterialEntry>()) as u64;
        for (index, row) in rows.iter().enumerate() {
            if self.variants.get(index) != Some(row) {
                queue.write_buffer(
                    buffer,
                    base + (index * std::mem::size_of::<GpuMaterialEntry>()) as u64,
                    bytemuck::bytes_of(row),
                );
            }
        }
        self.revision += 1;
        self.variants = rows;
        self.unresolved = unresolved(&variants);
        self.last = Some((variants, surfaces, handed_out));
        true
    }

    pub(crate) fn refresh(&mut self, queue: &wgpu::Queue, buffer: &wgpu::Buffer) -> bool {
        let handed_out = variant_slots().generation;
        let Some((variants, surfaces, count)) = &self.last else {
            return false;
        };
        if handed_out == *count {
            return false;
        }
        self.update(queue, buffer, variants.clone(), surfaces.clone())
    }

    pub(crate) fn tick(&mut self, queue: &wgpu::Queue, buffer: &wgpu::Buffer, seconds: f32) {
        let Some(slot) = clock_slot() else {
            return;
        };
        let index = slot as usize - 1;
        let row = GpuMaterialEntry::script_clock(seconds);
        let Some(current) = self.variants.get_mut(index) else {
            return;
        };
        *current = row;
        let base = (self.table.len() * std::mem::size_of::<GpuMaterialEntry>()) as u64;
        queue.write_buffer(
            buffer,
            base + (index * std::mem::size_of::<GpuMaterialEntry>()) as u64,
            bytemuck::bytes_of(&row),
        );
    }

    pub(crate) fn reset(&mut self, table: &[GpuMaterialEntry]) {
        *self = Self {
            revision: self.revision + 1,
            ..Self::new(table)
        };
    }

    pub(crate) fn facts(&self) -> MaterialFacts {
        self.table
            .iter()
            .chain(self.variants.iter().filter(|row| row.is_variant()))
            .fold(MaterialFacts::NONE, |facts, row| facts.union(row.facts()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::materials::material_library::{
        FLAG_SCRIPT, MaterialPacks, build_material_table, packed_material,
    };

    fn variant(name: &str, base: u8) -> MaterialVariantDescription {
        MaterialVariantDescription {
            name: name.to_owned(),
            base_material: base,
            material_asset: String::new(),
            metres_per_tile: 0.0,
            roughness: -1.0,
            metalness: 0.9,
            channels: MaterialChannels {
                clearcoat: 1.0,
                ..Default::default()
            },
            surface_shader: String::new(),
            shader_params: Vec::new(),
        }
    }

    #[test]
    fn thousands_of_surface_instances_share_material_rows() {
        let mut surface = SurfaceAppearanceDescription {
            part: 1,
            color: [0.74, 0.65, 0.52],
            roughness: 0.83,
            metalness: 0.17,
            channels: MaterialChannels::default(),
            variant: None,
        };
        let first = surface_appearance_slot(&surface);
        assert_ne!(first, 0);
        for part in 2..4096 {
            surface.part = part;
            assert_eq!(surface_appearance_slot(&surface), first);
        }
        surface.roughness = 0.5;
        let edited = surface_appearance_slot(&surface);
        assert_ne!(edited, first);
        let rows = variant_rows(&[], &[], &[]);
        assert_eq!(rows[first as usize - 1].overrides[0], 0.83);
        assert_eq!(rows[edited as usize - 1].overrides[0], 0.5);
    }

    #[test]
    fn animated_appearances_reuse_rows() {
        let surface = |strength: f32| SurfaceAppearanceDescription {
            part: 1,
            color: [0.31, 0.32, 0.33],
            roughness: 0.5,
            metalness: 0.0,
            channels: MaterialChannels {
                emissive_color: [0.0, 1.0, 0.0],
                emissive_strength: strength,
                ..Default::default()
            },
            variant: None,
        };
        let mut slots = VariantSlots::default();
        let kept = slots.slot(VariantKey::Clock);
        for frame in 0..(MATERIAL_VARIANT_ROWS as u32 * 4) {
            let now = surface_key(&surface(100.0 + frame as f32));
            let slot = slots.slot(now.clone());
            assert_ne!(slot, 0, "frame {frame} still gets a row of its own");
            slots.release_surfaces(&std::iter::once(now.clone()).collect());
            assert_eq!(
                slots.keys[slot as usize - 1],
                now,
                "the live row holds its appearance"
            );
        }
        assert!(slots.keys.len() <= 3, "rows are reused, not piled up");
        assert_eq!(
            slots.slot(VariantKey::Clock),
            kept,
            "other rows are left alone"
        );
    }

    #[test]
    fn surface_appearance_runs_part_variant() {
        let mut scripted = variant("TestNightSide", 0);
        scripted.surface_shader = "fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {\n    var out = base;\n    out.emission = 0.25;\n    return out;\n}\n".to_owned();
        let surface = |variant: Option<(String, u8)>| SurfaceAppearanceDescription {
            part: 7,
            color: [1.0; 3],
            roughness: 0.6,
            metalness: 0.0,
            channels: MaterialChannels::default(),
            variant,
        };
        let plain = surface_appearance_slot(&surface(None));
        let with_script = surface_appearance_slot(&surface(Some(("TestNightSide".to_owned(), 0))));
        assert_ne!(
            plain, with_script,
            "the variant is part of the row's identity"
        );
        let rows = variant_rows(&[], &[scripted], &[]);
        assert_eq!(rows[plain as usize - 1].flags & FLAG_SCRIPT, 0);
        let row = rows[with_script as usize - 1];
        assert_ne!(
            row.flags & FLAG_SCRIPT,
            0,
            "the appearance's row runs the script"
        );
        assert_eq!(
            row.overrides[0], 0.6,
            "and keeps the appearance's own surface"
        );
    }

    #[test]
    fn variant_slot_resolution() {
        let packs = MaterialPacks::empty();
        let table = build_material_table(&packs, true);
        let paint = installed_variant_slot("TestPaint", 1);
        assert_ne!(paint, 0);
        assert_eq!(installed_variant_slot("TestPaint", 1), paint, "stable");
        let other = installed_variant_slot("TestPaint", 0);
        assert_ne!(other, paint, "a part of another material gets its own slot");
        assert_eq!(installed_variant_slot("", 1), 0);

        let mut rows = MaterialRows::new(&table);
        let variants = vec![variant("TestPaint", 0), variant("TestPaint", 1)];
        rows.variants = variant_rows(&rows.table, &variants, &[]);
        let row = rows.row(with_variant(packed_material(1, 0), paint));
        assert_ne!(row.flags & FLAG_VARIANT, 0);
        assert_eq!(row.tint[3], 1.0, "the variant for GlossyPlastic answered");
        assert_eq!(row.coat[0], 1.0);
        assert_eq!(row.overrides[1], 0.9);

        let missing = installed_variant_slot("Nobody", 9);
        let unresolved = unresolved(&variants);
        assert!(unresolved.contains(&"Nobody".to_owned()));
        assert!(!unresolved.contains(&"TestPaint".to_owned()));
        rows.variants = variant_rows(&rows.table, &variants, &[]);
        let row = rows.row(with_variant(packed_material(9, 0), missing));
        assert_eq!(row.flags & FLAG_VARIANT, 0);
        assert_eq!(row.tint[3], 9.0, "material 9's own row");
    }

    #[test]
    fn variant_slot_packing() {
        let packed = with_variant(packed_material(9, 3), 77);
        assert_eq!(packed & 0xff, 9);
        assert_eq!((packed >> 8) & 0xff, 3);
        assert_eq!(packed >> 16, 77);
    }
}
