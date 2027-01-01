use anyhow::anyhow;
use asterune_game_core::Payload;
use asterune_game_core::enums::{TERRAIN_STAMP_SHAPES, material_name};
use asterune_game_core::instance::object::{CurveTerrain, TerrainStamp, WaterForm};
use asterune_game_core::instance::terrain::tiles::HEIGHT_LIMIT;
use asterune_game_core::instance::terrain::{MaterialRule, Palette, PaletteEntry, TerrainMaterial};
use asterune_game_core::instance::{InstanceComponent, InstanceId};
use asterune_game_core::terrain::compose::HeightSampler;
use asterune_game_core::terrain::edit::replace_material;
use asterune_game_core::terrain::generate::{self, TraceOptions, TracedRiver};
use asterune_game_core::terrain::query;
use asterune_game_core::world::ground::without_beds;
use glam::{Vec2, Vec3, Vec3Swizzles};
use serde_json::{Value, json};

use super::{StudioHost, terrain::material_label, unknown_method};
use crate::document::StudioDocument;
use crate::i18n::tr;

const SUNK: f32 = 0.25;

fn vector(value: &Value) -> Option<Vec3> {
    let axes = value.as_array().filter(|axes| axes.len() == 3)?;
    let axis = |at: usize| axes[at].as_f64().map(|axis| axis as f32);
    let point = Vec3::new(axis(0)?, axis(1)?, axis(2)?);
    point.is_finite().then_some(point)
}

#[derive(Debug)]
pub(super) struct Refusal(String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

impl std::error::Error for Refusal {}

fn refusal(words: String) -> anyhow::Error {
    Refusal(words).into()
}

pub(super) fn command(
    document: &mut StudioDocument,
    action: &str,
    payload: &Value,
) -> anyhow::Result<Value> {
    let made = match action {
        "river" => {
            let points: Vec<Vec3> = payload
                .array("points")
                .into_iter()
                .flatten()
                .filter_map(vector)
                .map(|point| point - Vec3::Y * SUNK)
                .collect();
            if points.len() < 2 {
                return Err(refusal(tr!("terrain.messages.river_needs_two_points")));
            }
            let width = payload.float("width").unwrap_or(8.0).clamp(0.5, 400.0);
            document.add_river(&TracedRiver {
                widths: vec![width; points.len()],
                points,
            })?
        }
        "lake" => {
            let at = payload
                .vec3("point")
                .ok_or_else(|| anyhow!(tr!("terrain.labels.selection_point_required")))?;
            let field = document.terrain().map(|terrain| &terrain.field);
            let lake = field
                .and_then(|field| generate::lake_at(field, at))
                .ok_or_else(|| {
                    let open = field.is_some_and(|field| generate::open_hollow(field, at));
                    refusal(if open {
                        tr!("terrain.messages.hollow_open_here")
                    } else {
                        tr!("terrain.messages.no_hollow_here")
                    })
                })?;
            document.add_lake(&lake)?
        }
        "sea" => match document.sea() {
            Some((there, _)) => there,
            None => document.add_sea(payload.float("level").unwrap_or(0.0))?,
        },
        "stamp" => {
            let at = payload
                .vec3("point")
                .ok_or_else(|| anyhow!(tr!("terrain.labels.selection_point_required")))?;
            let land = document.terrain().is_some_and(|terrain| {
                !HeightSampler::new(&terrain.field)
                    .height_at(at.x, at.z)
                    .is_nan()
            });
            if !land {
                return Err(refusal(tr!("terrain.messages.stamp_needs_landscape")));
            }
            let name = payload.text("shape").unwrap_or_default();
            let (label, shape) = TERRAIN_STAMP_SHAPES
                .iter()
                .find(|(known, _)| *known == name)
                .ok_or_else(|| anyhow!("Unknown terrain stamp shape: {name:?}"))?;
            let plain = TerrainStamp::default();
            let stamp = TerrainStamp {
                shape: *shape as u8,
                image: payload.text("image").unwrap_or_default().to_owned(),
                size: payload
                    .vec3("size")
                    .filter(|size| size.cmpgt(Vec3::ZERO).all())
                    .unwrap_or(plain.size),
                seed: payload.uint("seed").map_or(plain.seed, |seed| seed as u32),
                ..plain
            };
            let label = if *label == "Image" {
                "TerrainStamp"
            } else {
                label
            };
            document.add_stamp(label, at, stamp)?
        }
        "lay" => return lay(document, payload),
        other => return Err(anyhow!("unknown water command {other:?}")),
    };
    document.set_selection([made]);
    Ok(json!(made))
}

fn lay(document: &mut StudioDocument, payload: &Value) -> anyhow::Result<Value> {
    let plain = TraceOptions::default();
    let sea = document.sea().map(|(_, level)| level);
    let asked = payload.float("seaLevel");
    let Some(field) = document.terrain().map(|terrain| terrain.field.clone()) else {
        return Err(refusal(tr!("terrain.labels.place_no_terrain")));
    };
    let Some((low, high)) = query::extents(&field) else {
        return Err(refusal(tr!("terrain.labels.place_no_terrain")));
    };
    let min = payload.vec3("min").unwrap_or(low).max(low);
    let max = payload.vec3("max").unwrap_or(high).min(high);
    let options = TraceOptions {
        sea: sea.or(asked).unwrap_or(plain.sea),
        most: payload
            .uint("rivers")
            .map_or(plain.most, |most| most.min(64) as usize),
        least_land: payload
            .float("leastLand")
            .unwrap_or(plain.least_land)
            .max(100.0),
    };
    let corner = |at: Vec3| at.xz().as_ivec2();
    let traced = generate::trace(&field, corner(min), corner(max), &options);
    let sea = asked.filter(|level| low.y < *level);
    let over = match (payload.vec3("min"), payload.vec3("max")) {
        (Some(min), Some(max)) => (min.xz() - 1.0, max.xz() + 1.0),
        _ => (Vec2::NEG_INFINITY, Vec2::INFINITY),
    };
    let steps = document.steps_recorded();
    document.lay_water(&traced, over, sea)?;
    if payload.flag("join") && document.steps_recorded() > steps {
        document.join_last_to(super::terrain::GENERATE);
    }
    Ok(json!(traced.rivers.len() + traced.lakes.len()))
}

impl StudioHost {
    pub(super) fn terrain_feature(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "terrain.features" => Ok(self.terrain_features()),
            "terrain.hollow" => {
                let at = payload
                    .vec3("point")
                    .ok_or_else(|| tr!("terrain.labels.selection_point_required"))?;
                let project = self.project.borrow();
                let field = project.document().terrain().map(|terrain| &terrain.field);
                let lake = field.and_then(|field| Some((field, generate::lake_at(field, at)?)));
                Ok(match lake {
                    Some((field, lake)) => json!({
                        "shore": generate::shore(field, &lake),
                        "depth": lake.depth,
                        "across": (lake.area / std::f32::consts::PI).sqrt() * 2.0,
                        "open": false,
                    }),
                    None => json!({
                        "shore": null, "depth": 0.0, "across": 0.0,
                        "open": field.is_some_and(|field| generate::open_hollow(field, at)),
                    }),
                })
            }
            "terrain.materials" => Ok(self.terrain_materials()),
            "terrain.setRules" => {
                let palette = self.terrain_palette();
                let rules = payload
                    .array("rules")
                    .into_iter()
                    .flatten()
                    .map(|rule| read_rule(&palette, rule))
                    .collect::<Result<Vec<_>, String>>()?;
                self.edit_palette("Edit terrain rules", |palette| palette.rules = rules)
            }
            "terrain.setLayer" => {
                let palette = self.terrain_palette();
                let layer = read_layer(&palette, payload)?;
                if let Some(name) = &layer.variant
                    && !self.layer_variants().iter().any(|(known, _)| known == name)
                {
                    return Err(tr!("terrain.messages.no_variant_named", name = name));
                }
                let mut edited = Palette::clone(&palette);
                if let Some(was) = payload
                    .text("was")
                    .filter(|was| Some(*was) != layer.name.as_deref())
                {
                    let known = layer_named(&palette, was)?;
                    if layer
                        .name
                        .as_deref()
                        .is_some_and(|name| layer_named(&palette, name).is_ok())
                    {
                        return Err(tr!("terrain.messages.layer_needs_own_name"));
                    }
                    edited.entries.insert(known.index(), layer);
                } else if edited.set_layer(layer).is_none() {
                    return Err(tr!("terrain.messages.too_many_layers"));
                }
                self.edit_palette("Edit terrain material", |palette| *palette = edited)
            }
            "terrain.removeLayer" => {
                let palette = self.terrain_palette();
                let name = payload.text("name").unwrap_or_default();
                let layer = layer_named(&palette, name)?;
                let base = palette.base(layer);
                self.edit_terrain("Remove terrain material", |field| {
                    let everywhere = (Vec3::NEG_INFINITY, Vec3::INFINITY);
                    let _ = replace_material(field, everywhere.0, everywhere.1, layer, base);
                    field.edit_palette(|palette| palette.remove_layer(layer));
                })
            }
            other => Err(unknown_method(other)),
        }
    }

    fn edit_palette(&self, label: &str, edit: impl FnOnce(&mut Palette)) -> Result<Value, String> {
        self.edit_terrain(label, |field| {
            field.edit_palette(edit);
        })
    }

    fn edit_terrain(
        &self,
        label: &str,
        edit: impl FnOnce(&mut asterune_game_core::instance::terrain::TerrainField),
    ) -> Result<Value, String> {
        self.project
            .borrow_mut()
            .document_mut()
            .terrain_edit(label, |field| {
                edit(field);
                Ok(())
            })
            .map_err(|error| self.refuse(&format!("{error:#}")))?;
        self.announce_selection();
        Ok(self.terrain_materials())
    }

    fn terrain_features(&self) -> Value {
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let field = document.terrain().map(|terrain| &terrain.field);
        let feature = |id: InstanceId, name: &str| -> Option<Value> {
            let object = arena.object(id)?;
            if let Some(water) = object.water() {
                let at = arena.world_pose(id)?.position;
                let (kind, size) = match water.form {
                    WaterForm::River => ("River", water.width),
                    WaterForm::Lake => ("Lake", at.y),
                    WaterForm::Sea => ("Sea", at.y),
                    WaterForm::Pool => return None,
                };
                let spills = water.enabled
                    && water.form == WaterForm::Lake
                    && field.is_some_and(|field| self.lake_spills(field, id, at, water.reach));
                return Some(json!({
                    "id": id, "kind": kind, "name": name, "enabled": water.enabled,
                    "size": size, "spills": spills,
                }));
            }
            if let Some(stamp) = object.terrain_stamp() {
                let kind = TERRAIN_STAMP_SHAPES[usize::from(stamp.shape).min(5)].0;
                return Some(json!({
                    "id": id, "kind": kind, "name": name, "enabled": stamp.enabled,
                    "size": stamp.size.x, "spills": false,
                }));
            }
            let shape = object.curve_terrain()?;
            Some(json!({
                "id": id, "kind": CurveTerrain::MODES[usize::from(shape.mode).min(4)],
                "name": name, "enabled": shape.enabled, "size": shape.width, "spills": false,
            }))
        };
        let found: Vec<Value> = arena
            .iter()
            .filter_map(|node| feature(node.id, &node.name))
            .collect();
        json!(found)
    }

    fn lake_spills(
        &self,
        field: &asterune_game_core::instance::terrain::TerrainField,
        id: InstanceId,
        at: Vec3,
        reach: f32,
    ) -> bool {
        let stamp = (field.generation(), field.revision());
        let asked = (stamp, at.to_array().map(f32::to_bits), reach.to_bits());
        let mut known = self.terrain.spills.borrow_mut();
        if let Some((before, spills)) = known.get(&id)
            && *before == asked
        {
            return *spills;
        }
        let spills = generate::spills(&without_beds(field), at, reach);
        known.insert(id, (asked, spills));
        spills
    }

    fn layer_variants(&self) -> Vec<(String, &'static str)> {
        let project = self.project.borrow();
        let mut variants: Vec<_> = project
            .document()
            .arena()
            .iter()
            .filter_map(|node| match &node.component {
                InstanceComponent::MaterialVariant(variant) => {
                    Some((node.name.to_string(), material_name(variant.base_material)))
                }
                _ => None,
            })
            .collect();
        variants.sort();
        variants.dedup_by(|a, b| a.0 == b.0);
        variants
    }

    fn terrain_materials(&self) -> Value {
        let palette = self.terrain_palette();
        let name = |material: TerrainMaterial| palette.name(material).to_owned();
        json!({
            "layers": palette.layers().map(|(layer, entry)| json!({
                "name": name(layer),
                "material": name(palette.base(layer)),
                "materialLabel": material_label(&palette, palette.base(layer)),
                "variant": entry.variant,
                "color": palette.color(layer),
                "tinted": entry.color.is_some(),
                "ruggedness": palette.ruggedness(layer),
            })).collect::<Vec<_>>(),
            "rules": palette.rules.iter().map(|rule| json!({
                "material": name(rule.material),
                "over": rule.over.iter().map(|material| name(*material)).collect::<Vec<_>>(),
                "slope": closed(rule.slope, SLOPES),
                "height": closed(rule.height, HEIGHTS),
                "flow": closed(rule.flow, SHARES),
                "sediment": closed(rule.sediment, SHARES),
                "softness": rule.softness,
                "breakup": rule.breakup,
            })).collect::<Vec<_>>(),
            "variants": self.layer_variants().iter().map(|(name, material)| json!({
                "name": name, "material": material,
            })).collect::<Vec<_>>(),
        })
    }
}

fn layer_named(palette: &Palette, name: &str) -> Result<TerrainMaterial, String> {
    palette
        .layers()
        .find(|(_, entry)| entry.name.as_deref() == Some(name))
        .map(|(layer, _)| layer)
        .ok_or_else(|| tr!("terrain.messages.no_layer_named", name = name))
}

fn material_named(palette: &Palette, name: &str) -> Result<TerrainMaterial, String> {
    palette
        .find(name)
        .filter(|material| *material != TerrainMaterial::AIR)
        .ok_or_else(|| tr!("terrain.errors.unknown_material_name", name = name))
}

const SLOPES: (f32, f32) = (0.0, 90.0);
const HEIGHTS: (f32, f32) = (-HEIGHT_LIMIT, HEIGHT_LIMIT);
const SHARES: (f32, f32) = (0.0, 1.0);

fn closed(range: Option<[f32; 2]>, (least, most): (f32, f32)) -> Option<[f32; 2]> {
    range.map(|ends| ends.map(|end| end.clamp(least, most)))
}

fn read_rule(palette: &Palette, rule: &Value) -> Result<MaterialRule, String> {
    let plain = MaterialRule::default();
    let range = |key: &str| {
        let ends = rule.array(key).filter(|ends| ends.len() == 2)?;
        let end = |at: usize| ends[at].as_f64().map(|end| end as f32);
        let (low, high) = (end(0)?, end(1)?);
        Some([low.min(high), low.max(high)])
    };
    let part = |key: &str, own: f32| rule.float(key).unwrap_or(own).clamp(0.0, 1.0);
    let over = rule.array("over").into_iter().flatten();
    Ok(MaterialRule {
        material: material_named(palette, rule.text("material").unwrap_or_default())?,
        over: over
            .filter_map(Value::as_str)
            .map(|name| material_named(palette, name))
            .collect::<Result<_, _>>()?,
        slope: range("slope"),
        height: range("height").map(|[low, high]| {
            let (least, most) = HEIGHTS;
            let open = |shut: bool, end: f32, open: f32| if shut { end } else { open };
            [
                open(low > least, low, f32::NEG_INFINITY),
                open(high < most, high, f32::INFINITY),
            ]
        }),
        flow: range("flow"),
        sediment: range("sediment"),
        softness: part("softness", plain.softness),
        breakup: part("breakup", plain.breakup),
    })
}

fn read_layer(palette: &Palette, payload: &Value) -> Result<PaletteEntry, String> {
    let name = payload.text("name").unwrap_or_default().trim().to_owned();
    if name.is_empty() || TerrainMaterial::from_name(&name).is_some() {
        return Err(tr!("terrain.messages.layer_needs_own_name"));
    }
    let base = material_named(palette, payload.text("material").unwrap_or("Ground"))?;
    Ok(PaletteEntry {
        name: Some(name),
        material: Some(palette.base(base)),
        variant: payload.text("variant").map(str::to_owned),
        color: payload
            .vec3("color")
            .map(|color| color.clamp(Vec3::ZERO, Vec3::ONE).to_array()),
        ruggedness: payload.float("ruggedness"),
    })
}
