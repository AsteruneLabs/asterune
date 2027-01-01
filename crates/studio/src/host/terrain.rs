use std::path::PathBuf;

use asterune_game_core::Payload;
use asterune_game_core::instance::InstanceId;
use asterune_game_core::instance::terrain::region::TerrainRegion;
use asterune_game_core::instance::terrain::sculpt::{Brush, BrushShape, FlattenMode, SculptOp};
use asterune_game_core::instance::terrain::shapes::Shape;
use asterune_game_core::instance::terrain::{Palette, TerrainField, TerrainMaterial};
use asterune_game_core::terrain::generate::{Biome, GenerateOptions};
use asterune_game_core::terrain::heightmap::{Colormap, Heightmap, ImportOptions};
use asterune_game_core::terrain::{edit, generate, heightmap, query, sculpt};
use glam::{Quat, Vec2, Vec3};
use serde_json::{Value, json};

use super::StudioHost;
use crate::dialog::{Answer, Dialog};
use crate::document::terrain::PreparedTerrainEdit;
use crate::i18n::tr;
use crate::tasks::{Commit, Spec, State, TaskContext};

pub(super) const GENERATE: &str = "Generate terrain";

pub(super) struct ChosenImage {
    pub(super) path: PathBuf,
    pub(super) width: u32,
    pub(super) height: u32,
}

pub(super) struct PendingImage {
    slot: String,
    chooser: Dialog<PathBuf>,
}

#[derive(Default)]
pub(super) struct MapJob {
    pending: Option<crate::tasks::TaskId>,
    result: Option<Value>,
    published: Vec<String>,
}

struct DrawnMap {
    value: Value,
    pixels: Option<(String, u32, u32, Vec<u8>)>,
}

impl MapJob {
    fn publish(&mut self, map: DrawnMap) -> Value {
        if let Some((id, width, height, rgba)) = map.pixels {
            asterune_engine::publish_generated_image(&id, width, height, rgba);
            self.published.retain(|old| old != &id);
            self.published.push(id);
            if self.published.len() > 2 {
                asterune_engine::retire_generated_image(&self.published.remove(0));
            }
        }
        self.result = Some(map.value.clone());
        map.value
    }
}

impl Drop for MapJob {
    fn drop(&mut self) {
        for id in &self.published {
            asterune_engine::retire_generated_image(id);
        }
    }
}

fn material(
    palette: &Palette,
    payload: &Value,
    name: &str,
) -> Result<Option<TerrainMaterial>, String> {
    match payload.text(name) {
        None => Ok(None),
        Some(text) => palette
            .find(text)
            .filter(|material| *material != TerrainMaterial::AIR)
            .map(Some)
            .ok_or_else(|| tr!("terrain.errors.text_not_terrain_material", text = text)),
    }
}

fn region(payload: &Value) -> Result<(Vec3, Vec3), String> {
    let min = payload
        .vec3("min")
        .ok_or_else(|| tr!("terrain.labels.region_minimum_corner_required"))?;
    let max = payload
        .vec3("max")
        .ok_or_else(|| tr!("terrain.labels.region_maximum_corner_required"))?;
    let (low, high) = (min.min(max), min.max(max));
    let size = high - low;
    if size.min_element() <= 0.0 {
        return Err(tr!("terrain.labels.region_empty"));
    }
    if size.x.max(size.z) > 16_384.0 || size.y > 4096.0 {
        return Err(tr!(
            "terrain.messages.region_exceeds_limits_side_metres_per_side",
            side = 16_384,
            tall = 4_096
        ));
    }
    Ok((low, high))
}

fn block((low, high): (Vec3, Vec3)) -> Shape {
    Shape::Block {
        position: (low + high) * 0.5,
        rotation: Quat::IDENTITY,
        size: high - low,
    }
}

fn color(rgb: [f32; 3]) -> Value {
    json!(rgb)
}

pub(super) fn swatch(palette: &Palette, material: TerrainMaterial) -> [f32; 3] {
    let (base, tint) = (palette.base(material), palette.color(material));
    let Some(look) = base.swatch_color() else {
        return tint;
    };
    let usual = base.default_color();
    std::array::from_fn(|at| (look[at] * tint[at] / usual[at].max(0.01)).min(1.0))
}

fn swatches(palette: &Palette) -> Value {
    Value::Array(
        TerrainMaterial::NATURAL
            .iter()
            .copied()
            .chain(palette.layers().map(|(layer, _)| layer))
            .map(|material| {
                json!({
                    "name": palette.name(material),
                    "base": palette.base(material).name(),
                    "label": material_label(palette, material),
                    "swatch": color(swatch(palette, material)),
                    "color": color(palette.color(material)),
                })
            })
            .collect(),
    )
}

fn stroke_op(palette: &Palette, payload: &Value, center: Vec3) -> Result<SculptOp, String> {
    let op = payload
        .text("op")
        .ok_or_else(|| tr!("terrain.labels.stroke_operation_required"))?;
    Ok(match op {
        "Add" => SculptOp::Add,
        "Subtract" => SculptOp::Subtract,
        "Grow" => SculptOp::Grow,
        "Erode" => SculptOp::Erode,
        "Smooth" => SculptOp::Smooth,
        "Paint" => SculptOp::Paint,
        "Flatten" => SculptOp::Flatten {
            point: payload.vec3("planePoint").unwrap_or(center),
            normal: payload.vec3("planeNormal").unwrap_or(Vec3::Y),
            mode: payload
                .text("flattenMode")
                .and_then(FlattenMode::from_name)
                .unwrap_or_default(),
        },
        "Replace" => SculptOp::Replace {
            from: material(palette, payload, "from")?
                .ok_or_else(|| tr!("terrain.actions.select_source_material_replace"))?,
        },
        other => {
            return Err(tr!(
                "terrain.errors.unknown_terrain_brush_other",
                other = other
            ));
        }
    })
}

fn brush(palette: &Palette, payload: &Value) -> Result<Brush, String> {
    let center = payload
        .vec3("center")
        .ok_or_else(|| tr!("terrain.labels.stroke_centre_required"))?;
    let radius = payload
        .float("radius")
        .ok_or_else(|| tr!("terrain.labels.stroke_radius_required"))?
        .clamp(0.5, 512.0);
    Ok(Brush {
        shape: payload
            .text("shape")
            .and_then(BrushShape::from_name)
            .unwrap_or_default(),
        center,
        radius,
        half_height: payload
            .float("halfHeight")
            .unwrap_or(radius)
            .clamp(0.5, 512.0),
        rotation: glam::Quat::from_rotation_y(payload.float("yaw").unwrap_or(0.0)),
        strength: payload.float("strength").unwrap_or(0.5).clamp(0.0, 1.0),
        falloff: payload.float("falloff").unwrap_or(0.3).clamp(0.0, 1.0),
        material: material(palette, payload, "material")?.unwrap_or(TerrainMaterial::GRASS),
        auto_material: payload.flag("autoMaterial"),
        within: None,
    })
}

fn biomes(payload: &Value) -> Result<Vec<Biome>, String> {
    let Some(list) = payload.array("biomes") else {
        return Ok(GenerateOptions::default().biomes);
    };
    let mut out = Vec::new();
    for entry in list {
        let name = entry
            .as_str()
            .ok_or_else(|| tr!("terrain.errors.biome_name_must_string"))?;
        out.push(
            Biome::from_name(name)
                .ok_or_else(|| tr!("terrain.errors.name_not_biome", name = name))?,
        );
    }
    if out.is_empty() {
        return Err(tr!("terrain.actions.choose_least_one_biome"));
    }
    Ok(out)
}

fn summary(field: &TerrainField) -> Value {
    let extents = query::extents(field)
        .map(|(min, max)| json!({ "min": min.to_array(), "max": max.to_array() }));
    json!({
        "tiles": field.tile_count(),
        "bytes": field.bytes(),
        "extents": extents,
        "stamp": stamp(field),
    })
}

fn stamp(field: &TerrainField) -> String {
    format!("{}:{}", field.generation(), field.revision())
}

const MAP_LIGHT: Vec3 = Vec3::new(-0.55, 0.75, -0.38);

fn contour_step(relief: f32) -> f32 {
    let want = relief / 10.0;
    [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0]
        .into_iter()
        .find(|step| *step >= want)
        .unwrap_or(64.0)
}

fn map(field: &TerrainField, most: usize, source_stamp: &str) -> DrawnMap {
    let Some((min, max)) = field.bounds() else {
        return DrawnMap {
            value: json!({ "empty": true, "stamp": source_stamp, "size": most }),
            pixels: None,
        };
    };
    let span = Vec2::new(max.x - min.x, max.z - min.z).max(Vec2::ONE);
    let pixel = (span.max_element() / most.max(8) as f32).max(0.5);
    let cols = (span.x / pixel).ceil() as usize;
    let rows = (span.y / pixel).ceil() as usize;
    let corner = Vec2::new(min.x, min.z);
    let ground = query::overview(field, corner + pixel * 0.5, pixel, cols, rows);
    let (low, high) = ground.iter().flatten().fold(
        (f32::INFINITY, f32::NEG_INFINITY),
        |(low, high), (at, _)| (low.min(*at), high.max(*at)),
    );
    let relief = (high - low).max(1.0);
    let contour = contour_step(relief);
    let light = MAP_LIGHT.normalize();
    let height_at = |col: usize, row: usize, fallback: f32| {
        ground[row * cols + col].map_or(fallback, |(height, _)| height)
    };
    let band = |height: f32| (height / contour).floor();
    let palette = field.palette();
    let mut surface = [0usize; 256];
    let mut rgba = vec![0u8; cols * rows * 4];
    for (at, found) in ground.iter().enumerate() {
        let Some((height, material)) = *found else {
            continue;
        };
        let (row, col) = (at / cols, at % cols);
        surface[usize::from(material.index())] += 1;
        let left = height_at(col.saturating_sub(1), row, height);
        let right = height_at((col + 1).min(cols - 1), row, height);
        let up = height_at(col, row.saturating_sub(1), height);
        let down = height_at(col, (row + 1).min(rows - 1), height);
        let run = 2.0 * pixel;
        let normal = Vec3::new((left - right) / run, 1.0, (up - down) / run).normalize();
        let lit = normal.dot(light).max(0.0);
        let raised = (height - low) / relief;
        let mut shade = (0.42 + 0.62 * lit) * (0.82 + 0.3 * raised);
        if band(right) > band(height) || band(down) > band(height) {
            shade *= 0.8;
        }
        let rgb = Vec3::from(swatch(palette, material)) * shade;
        let [r, g, b] = (rgb.clamp(Vec3::ZERO, Vec3::ONE) * 255.0).to_array();
        rgba[at * 4..at * 4 + 4].copy_from_slice(&[r as u8, g as u8, b as u8, 255]);
    }
    let id = format!(
        "{}terrain-map/{}-{most}",
        asterune_engine::GENERATED_SCHEME,
        source_stamp.replace(':', "-")
    );
    let covered = surface.iter().sum::<usize>().max(1) as f32;
    let mut shares: Vec<(TerrainMaterial, usize)> = (0..=u8::MAX)
        .filter_map(TerrainMaterial::from_index)
        .map(|kind| (kind, surface[usize::from(kind.index())]))
        .filter(|(_, count)| *count > 0)
        .collect();
    shares.sort_by_key(|share| std::cmp::Reverse(share.1));
    let value = json!({
        "size": most,
        "stamp": source_stamp,
        "image": id,
        "cols": cols,
        "rows": rows,
        "pixel": pixel,
        "min": corner.to_array(),
        "max": (corner + Vec2::new(cols as f32, rows as f32) * pixel).to_array(),
        "low": if low.is_finite() { low } else { min.y },
        "high": if high.is_finite() { high } else { max.y },
        "contour": contour,
        "surface": shares.iter().map(|(kind, count)| json!({
            "name": palette.name(*kind),
            "label": material_label(palette, *kind),
            "share": *count as f32 / covered,
        })).collect::<Vec<_>>(),
    });
    DrawnMap {
        value,
        pixels: Some((id, cols as u32, rows as u32, rgba)),
    }
}

impl StudioHost {
    pub(super) fn terrain_palette(&self) -> std::sync::Arc<Palette> {
        self.project
            .borrow()
            .document()
            .terrain()
            .map(|terrain| std::sync::Arc::clone(terrain.field.palette()))
            .unwrap_or_default()
    }

    pub(super) fn terrain_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "terrain.state" => Ok(self.terrain_state()),
            "terrain.job" => Ok(self.terrain_job(payload)),
            "terrain.map" => self.terrain_map(payload),
            "terrain.arm" => {
                self.terrain.armed.set(payload.flag("armed"));
                Ok(Value::Null)
            }
            "terrain.beginStroke" => {
                let label = payload.text("label").unwrap_or("Sculpt terrain");
                self.project
                    .borrow_mut()
                    .document_mut()
                    .begin_terrain_stroke(label)
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                Ok(Value::Null)
            }
            "terrain.stroke" => {
                let palette = self.terrain_palette();
                let brush = brush(&palette, payload)?;
                let op = stroke_op(&palette, payload, brush.center)?;
                let changed = self
                    .project
                    .borrow_mut()
                    .document_mut()
                    .terrain_stroke(|field| sculpt::sculpt(field, op, &brush).tiles)
                    .map_err(|error| format!("{error:#}"))?;
                Ok(json!({ "changed": changed }))
            }
            "terrain.endStroke" => {
                let changed = self
                    .project
                    .borrow_mut()
                    .document_mut()
                    .end_terrain_stroke()
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                if changed > 0 {
                    self.announce_selection();
                }
                Ok(json!({ "tiles": changed }))
            }
            "terrain.generate" => self.terrain_generate(payload),
            "terrain.importHeightmap" => self.terrain_import(payload),
            "terrain.chooseImage" => {
                let slot = payload.text("slot").unwrap_or("heightmap").to_owned();
                let chooser = super::import::choose_file(
                    tr!("terrain.actions.choose_image"),
                    vec![(
                        tr!("terrain.labels.images"),
                        vec!["png".to_owned(), "jpg".to_owned(), "jpeg".to_owned()],
                    )],
                    self.model_import.directory.borrow().as_deref(),
                );
                *self.terrain.chooser.borrow_mut() = Some(PendingImage { slot, chooser });
                Ok(Value::Null)
            }
            "terrain.chosenImage" => Ok(self.poll_terrain_chooser(payload)),
            "terrain.region" => self.terrain_region(payload),
            "terrain.pick" => {
                let point = payload
                    .vec3("point")
                    .ok_or_else(|| tr!("terrain.labels.selection_point_required"))?;
                let project = self.project.borrow();
                let Some(terrain) = project.document().terrain() else {
                    return Ok(Value::Null);
                };
                let sample = query::sample(&terrain.field, point);
                Ok(if sample.distance < 1.0 {
                    json!({ "material": terrain.field.palette().name(sample.material) })
                } else {
                    Value::Null
                })
            }
            "terrain.clear" => {
                self.project
                    .borrow_mut()
                    .document_mut()
                    .clear_landscape()
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                self.announce_document_state();
                Ok(Value::Null)
            }
            other => self.terrain_feature(other, payload),
        }
    }

    fn start_terrain_job(
        &self,
        label: &str,
        title: String,
        retry: (&str, &Value),
        edit: impl FnOnce(&mut TerrainField, &TaskContext) -> Result<(), String> + Send + 'static,
    ) -> Result<Value, String> {
        {
            let project = self.project.borrow();
            let document = project.document();
            if document.terrain_stroke_active() {
                return Err(tr!("terrain.labels.finish_terrain_stroke_first"));
            }
            if document
                .terrain_id()
                .is_some_and(|id| document.is_locked(id))
            {
                return Err(tr!("terrain.labels.terrain_locked"));
            }
            if document.terrain().is_none() {
                return Err(tr!("terrain.labels.place_no_terrain"));
            }
        }
        let label = label.to_owned();
        let spec = self
            .task("terrain.edit", title)
            .icon("terrain")
            .claim("terrain")
            .retry(retry.0, &{
                let mut again = retry.1.clone();
                again["background"] = json!(true);
                again
            });
        let id = self.run_document_task(
            spec,
            move |host: &StudioHost| {
                let project = host.project.borrow();
                let document = project.document();
                if document.terrain_stroke_active() {
                    return Err(tr!("terrain.labels.finish_terrain_stroke_first").into());
                }
                if document
                    .terrain_id()
                    .is_some_and(|id| document.is_locked(id))
                {
                    return Err(tr!("terrain.labels.terrain_locked").into());
                }
                let snapshot = document
                    .terrain()
                    .ok_or_else(|| tr!("terrain.labels.place_no_terrain"))?
                    .field
                    .clone();
                Ok(move |ctx: &TaskContext| {
                    let editing = ctx.part(0.0, 0.85);
                    let prepared =
                        PreparedTerrainEdit::build(snapshot, |field| edit(field, &editing))?;
                    ctx.checkpoint()?;
                    ctx.progress(1.0);
                    Ok(prepared)
                })
            },
            move |host: &StudioHost, prepared: PreparedTerrainEdit| {
                let changed = prepared.changed() > 0;
                host.project
                    .borrow_mut()
                    .document_mut()
                    .commit_terrain_edit(label, prepared)
                    .map_err(|error| format!("{error:#}"))?;
                host.announce_selection();
                Ok(Commit::said(if changed {
                    tr!("terrain.messages.terrain_changed")
                } else {
                    tr!("terrain.messages.terrain_already_so")
                }))
            },
        );
        self.terrain.last_job.set(Some(id));
        Ok(json!({ "pending": true, "task": id }))
    }

    fn terrain_job(&self, payload: &Value) -> Value {
        let Some(id) = payload.uint("task").or(self.terrain.last_job.get()) else {
            return json!({ "state": "idle" });
        };
        let Some(record) = self.tasks.borrow().record(id) else {
            return json!({ "state": "failed", "error": tr!("tasks.errors.no_such_task") });
        };
        match record.state {
            State::Done => json!({ "state": "complete", "message": record.message }),
            State::Failed => json!({ "state": "failed", "error": record.error }),
            State::Cancelled => json!({ "state": "cancelled" }),
            _ => json!({ "state": "running", "progress": record.fraction }),
        }
    }

    fn terrain_map(&self, payload: &Value) -> Result<Value, String> {
        let project = self.project.borrow();
        let Some(terrain) = project.document().terrain() else {
            return Ok(json!({ "empty": true }));
        };
        let source_stamp = stamp(&terrain.field);
        let since = payload.text("since");
        if since == Some(source_stamp.as_str()) {
            return Ok(json!({ "unchanged": true }));
        }
        let most = payload
            .uint("size")
            .map_or(256, |size| size.clamp(8, 512) as usize);
        let mut job = self.terrain.map.borrow_mut();
        if let Some(result) = &job.result
            && result.text("stamp") == Some(source_stamp.as_str())
            && result.uint("size") == Some(most as u64)
        {
            return Ok(result.clone());
        }
        if !payload.flag("background") {
            return Ok(job.publish(map(&terrain.field, most, &source_stamp)));
        }
        if job
            .pending
            .is_none_or(|id| !self.tasks.borrow().is_live(id))
        {
            let snapshot = terrain.field.clone();
            let id = self.tasks.borrow_mut().run(
                Spec::new("terrain.map", tr!("tasks.titles.terrain_map")).quiet(),
                move |_: &StudioHost| {
                    Ok(move |_: &TaskContext| Ok(map(&snapshot, most, &source_stamp)))
                },
                |host: &StudioHost, drawn: DrawnMap| {
                    host.terrain.map.borrow_mut().publish(drawn);
                    Ok(Commit::done())
                },
            );
            job.pending = Some(id);
        }
        Ok(json!({ "unchanged": true }))
    }

    fn terrain_state(&self) -> Value {
        let project = self.project.borrow();
        let document = project.document();
        let terrain = document.terrain();
        json!({
            "exists": terrain.is_some(),
            "id": document.terrain_id(),
            "locked": document.terrain_id().is_some_and(|id| document.is_locked(id)),
            "palette": terrain.map_or_else(
                || swatches(&Palette::default()),
                |terrain| swatches(terrain.field.palette()),
            ),
            "ground": terrain.map(|terrain| summary(&terrain.field)),
            "clipboard": self.terrain.clipboard.borrow().as_ref().map(|region| json!({
                "size": region.span().to_array(),
            })),
            "biomes": Biome::ALL.iter().map(|biome| biome.name()).collect::<Vec<_>>(),
            "images": {
                "heightmap": self.terrain_image_json("heightmap"),
                "colormap": self.terrain_image_json("colormap"),
            },
        })
    }

    fn terrain_image_json(&self, slot: &str) -> Value {
        match self.terrain.images.borrow().get(slot) {
            Some(image) => json!({
                "path": image.path.to_string_lossy(),
                "name": image.path.file_name().map(|name| name.to_string_lossy().into_owned()),
                "width": image.width,
                "height": image.height,
            }),
            None => Value::Null,
        }
    }

    fn poll_terrain_chooser(&self, payload: &Value) -> Value {
        if let Some(clear) = payload.text("clear") {
            self.terrain.images.borrow_mut().remove(clear);
            return json!({ "state": "cleared" });
        }
        let mut slot = self.terrain.chooser.borrow_mut();
        let Some(pending) = slot.as_mut() else {
            return json!({ "state": "idle" });
        };
        let path = match pending.chooser.poll() {
            Answer::Waiting => return json!({ "state": "choosing", "slot": pending.slot }),
            Answer::Cancelled => {
                *slot = None;
                return json!({ "state": "idle" });
            }
            Answer::Chosen(path) => path,
        };
        let name = pending.slot.clone();
        *slot = None;
        drop(slot);
        if let Some(directory) = path.parent() {
            *self.model_import.directory.borrow_mut() = Some(directory.to_path_buf());
        }
        let size = heightmap::measure(&path).map_err(|problem| {
            tr!(
                "terrain.errors.unable_read_path_problem",
                path = path.display().to_string(),
                problem = problem
            )
        });
        match size {
            Ok((width, height)) => {
                self.terrain.images.borrow_mut().insert(
                    name.clone(),
                    ChosenImage {
                        path,
                        width,
                        height,
                    },
                );
                json!({ "state": "chosen", "slot": name, "image": self.terrain_image_json(&name) })
            }
            Err(error) => json!({ "state": "failed", "slot": name, "error": self.refuse(&error) }),
        }
    }

    fn terrain_generate(&self, payload: &Value) -> Result<Value, String> {
        let (low, high) = region(payload)?;
        let options = GenerateOptions {
            min: low,
            max: high,
            seed: payload.uint("seed").map_or(1, |seed| seed as u32),
            biomes: biomes(payload)?,
            biome_size: payload
                .float("biomeSize")
                .unwrap_or(384.0)
                .clamp(32.0, 8192.0),
            amplitude: payload.float("amplitude").unwrap_or(1.0),
            caves: payload.flag("caves"),
            erosion: payload.float("erosion").unwrap_or(0.7).clamp(0.0, 1.0),
            sea_level: payload.float("seaLevel").unwrap_or(0.3),
        };
        if payload.flag("background") {
            return self.start_terrain_job(
                GENERATE,
                tr!("tasks.titles.generate_terrain"),
                ("terrain.generate", payload),
                move |field, ctx| {
                    let mut report = |fraction| {
                        ctx.progress(fraction);
                        !ctx.cancelled()
                    };
                    generate::generate_with(field, &options, &mut report);
                    Ok(())
                },
            );
        }
        let started = asterune_platform::time::Instant::now();
        let changed = self
            .project
            .borrow_mut()
            .document_mut()
            .terrain_edit(GENERATE, |field| {
                Ok(generate::generate(field, &options).tiles)
            })
            .map_err(|error| self.refuse(&format!("{error:#}")))?;
        self.announce_selection();
        self.push(json!({
            "kind": "output",
            "text": tr!(
                "terrain.messages.generated_terrain_seconds",
                seconds = started.elapsed().as_secs_f64()
            ),
        }));
        Ok(json!({
            "changed": changed,
            "note": (changed == 0).then_some("terrain region is unchanged"),
        }))
    }

    fn terrain_import(&self, payload: &Value) -> Result<Value, String> {
        let (low, high) = region(payload)?;
        let path = |slot: &str| {
            self.terrain
                .images
                .borrow()
                .get(slot)
                .map(|image| image.path.clone())
        };
        let heights =
            path("heightmap").ok_or_else(|| tr!("terrain.actions.choose_heightmap_first"))?;
        let colors = path("colormap");
        let options = ImportOptions {
            min: low,
            max: high,
            material: material(&self.terrain_palette(), payload, "material")?
                .unwrap_or(TerrainMaterial::GRASS),
        };
        let import =
            move |field: &mut TerrainField, ctx: Option<&TaskContext>| -> Result<usize, String> {
                let read = |path: &PathBuf| {
                    asterune_platform::fs::read(path).map_err(|error| {
                        tr!(
                            "terrain.errors.unable_read_path_problem",
                            path = path.display().to_string(),
                            problem = error.to_string()
                        )
                    })
                };
                let stage = |text: String, fraction: f32| {
                    if let Some(ctx) = ctx {
                        ctx.stage(text);
                        ctx.progress(fraction);
                    }
                };
                stage(tr!("tasks.stages.reading_images"), 0.0);
                let heights = Heightmap::decode(&read(&heights)?)?;
                let colors = colors
                    .map(|path| Colormap::decode(&read(&path)?))
                    .transpose()?;
                stage(tr!("tasks.stages.shaping_terrain"), 0.3);
                Ok(heightmap::import(field, &heights, colors.as_ref(), &options).tiles)
            };
        if payload.flag("background") {
            return self.start_terrain_job(
                "Import heightmap",
                tr!("tasks.titles.import_heightmap"),
                ("terrain.importHeightmap", payload),
                move |field, ctx| import(field, Some(ctx)).map(|_| ()),
            );
        }
        let changed = self
            .project
            .borrow_mut()
            .document_mut()
            .terrain_edit("Import heightmap", |field| {
                import(field, None).map_err(anyhow::Error::msg)
            })
            .map_err(|error| self.refuse(&format!("{error:#}")))?;
        self.announce_selection();
        Ok(json!({ "changed": changed }))
    }

    fn terrain_region(&self, payload: &Value) -> Result<Value, String> {
        let action = payload
            .text("action")
            .ok_or_else(|| tr!("terrain.labels.region_action_required_label"))?;
        if action == "paste" {
            return self.terrain_paste(payload);
        }
        let bounds = region(payload)?;
        let (min, max) = bounds;
        let lift = |project: &crate::StudioProject| {
            project
                .document()
                .terrain()
                .map(|terrain| edit::copy(&terrain.field, min, max))
                .ok_or_else(|| tr!("terrain.labels.place_no_terrain"))
        };
        if action == "copy" {
            let copied = lift(&self.project.borrow())?;
            let size = copied.span().to_array();
            *self.terrain.clipboard.borrow_mut() = Some(copied);
            return Ok(json!({ "size": size }));
        }
        let label = match action {
            "fill" => "Fill region",
            "clear" => "Clear region",
            "replace" => "Replace material",
            "smooth" => "Smooth region",
            "cut" => "Cut region",
            "rotate" | "mirror" => "Transform region",
            other => {
                return Err(tr!(
                    "terrain.errors.unknown_region_action_other",
                    other = other
                ));
            }
        };
        let palette = self.terrain_palette();
        let fill = material(&palette, payload, "material")?.unwrap_or(TerrainMaterial::GRASS);
        let from = material(&palette, payload, "from")?;
        let turns = payload.int("turns").unwrap_or(1) as i32;
        let axis = match payload.text("axis") {
            Some("Y") => 1,
            Some("Z") => 2,
            _ => 0,
        };
        if action == "cut" {
            let project = self.project.borrow();
            if project
                .document()
                .terrain_id()
                .is_some_and(|id| project.document().is_locked(id))
            {
                return Err(tr!("terrain.labels.terrain_locked"));
            }
            *self.terrain.clipboard.borrow_mut() = Some(lift(&project)?);
        }
        let action = action.to_owned();
        let action_name = action.clone();
        let edit = move |field: &mut TerrainField| -> usize {
            match action.as_str() {
                "fill" => edit::fill(field, &block(bounds), Some(fill)).tiles,
                "clear" | "cut" => edit::fill(field, &block(bounds), None).tiles,
                "replace" => (1..=u8::MAX)
                    .filter_map(TerrainMaterial::from_index)
                    .filter(|known| from.is_none_or(|from| from == *known))
                    .map(|from| edit::replace_material(field, min, max, from, fill).tiles)
                    .sum(),
                "smooth" => {
                    let brush = Brush {
                        shape: BrushShape::Cube,
                        center: (min + max) * 0.5,
                        radius: ((max - min) * 0.5).max_element(),
                        strength: 0.8,
                        falloff: 0.0,
                        within: Some(bounds),
                        ..Brush::default()
                    };
                    (0..2)
                        .map(|_| sculpt::sculpt(field, SculptOp::Smooth, &brush).tiles)
                        .sum()
                }
                "rotate" | "mirror" => {
                    let copied = edit::copy(field, min, max);
                    let turned = if action == "rotate" {
                        copied.rotated(turns)
                    } else {
                        copied.mirrored(axis)
                    };
                    let cleared = edit::fill(field, &block(bounds), None).tiles;
                    let corner = (min + max - turned.span()) * 0.5;
                    cleared + edit::paste(field, &turned, corner.with_y(min.y), false).tiles
                }
                _ => 0,
            }
        };
        if payload.flag("background") {
            let title = tr!("tasks.titles.terrain_region", action = action_name.as_str());
            return self.start_terrain_job(
                label,
                title,
                ("terrain.region", payload),
                move |field, _| {
                    edit(field);
                    Ok(())
                },
            );
        }
        let changed = self
            .project
            .borrow_mut()
            .document_mut()
            .terrain_edit(label, |field| Ok(edit(field)))
            .map_err(|error| self.refuse(&format!("{error:#}")))?;
        self.announce_selection();
        Ok(json!({ "changed": changed }))
    }

    fn terrain_paste(&self, payload: &Value) -> Result<Value, String> {
        let corner = payload
            .vec3("corner")
            .ok_or_else(|| tr!("terrain.actions.paste_corner_required"))?;
        let Some(copied) = self.terrain.clipboard.borrow().clone() else {
            return Err(self.refuse(&tr!("terrain.labels.no_copied_terrain_paste")));
        };
        let empty = payload.flag("pasteEmpty");
        let changed = self
            .project
            .borrow_mut()
            .document_mut()
            .terrain_edit("Paste terrain", |field| {
                Ok(edit::paste(field, &copied, corner, empty).tiles)
            })
            .map_err(|error| self.refuse(&format!("{error:#}")))?;
        self.announce_selection();
        Ok(json!({ "changed": changed }))
    }

    pub(super) fn terrain_for_agent(&self, args: &Value) -> Result<Value, String> {
        let action = args.text("action").unwrap_or("state");
        let answer = match action {
            "state" => {
                let mut state = self.terrain_state();
                let palette = self.terrain_palette();
                state["materials"] = json!(
                    TerrainMaterial::NATURAL
                        .iter()
                        .copied()
                        .chain(palette.layers().map(|(layer, _)| layer))
                        .map(|material| palette.name(material))
                        .collect::<Vec<_>>()
                );
                if let Some(palette) = state.as_object_mut() {
                    palette.remove("palette");
                    palette.remove("images");
                }
                state
            }
            "generate" => self.terrain_generate(args)?,
            "clear" => self.terrain_invoke("terrain.clear", args)?,
            "features" => self.terrain_invoke("terrain.features", args)?,
            "water" => {
                let kind = args.text("water").unwrap_or("lay");
                let command = format!("water.{kind}");
                let answer = self.command(&command, args)?;
                json!({ "made": answer, "features": self.terrain_invoke("terrain.features", args)? })
            }
            "materials" => {
                if let Some(layer) = args.get("layer") {
                    self.terrain_invoke("terrain.setLayer", layer)?;
                }
                if let Some(name) = args.text("removeLayer") {
                    self.terrain_invoke("terrain.removeLayer", &json!({ "name": name }))?;
                }
                if args.get("rules").is_some() {
                    self.terrain_invoke("terrain.setRules", args)?;
                }
                self.terrain_invoke("terrain.materials", args)?
            }
            "region" => {
                let mut payload = args.clone();
                payload["action"] = args
                    .get("region")
                    .cloned()
                    .ok_or_else(|| tr!("terrain.labels.region_action_required"))?;
                self.terrain_region(&payload)?
            }
            "sculpt" => {
                let points = args
                    .array("points")
                    .filter(|points| !points.is_empty())
                    .ok_or_else(|| tr!("terrain.labels.sculpt_brush_points_required"))?;
                let op = args
                    .text("op")
                    .ok_or_else(|| tr!("terrain.labels.sculpt_operation_required"))?;
                let label = format!("{op} terrain");
                self.terrain_invoke("terrain.beginStroke", &json!({ "label": label }))?;
                let mut changed = 0;
                let mut outcome = Ok(());
                for point in points {
                    let mut stamp = args.clone();
                    stamp["center"] = point.clone();
                    if stamp.get("planePoint").is_none() {
                        stamp["planePoint"] = points[0].clone();
                    }
                    match self.terrain_invoke("terrain.stroke", &stamp) {
                        Ok(answer) => changed += answer.uint("changed").unwrap_or(0),
                        Err(error) => {
                            outcome = Err(error);
                            break;
                        }
                    }
                }
                self.terrain_invoke("terrain.endStroke", &Value::Null)?;
                outcome?;
                json!({ "changed": changed })
            }
            other => {
                return Err(tr!(
                    "terrain.errors.unknown_terrain_action_other",
                    other = other
                ));
            }
        };
        self.push(json!({ "kind": "output", "text": format!("MCP: terrain {action}") }));
        Ok(answer)
    }

    pub(super) fn terrain_delta(&self) -> Option<asterune_game_core::DocumentTerrain> {
        let project = self.project.borrow();
        let field = &project.document().terrain()?.field;
        let stamp = (field.generation(), field.revision());
        let (generation, revision) = self.terrain.stamp.replace(Some(stamp)).unwrap_or((0, 0));
        if (generation, revision) == stamp {
            return None;
        }
        let changes = field.changes_since(generation, revision);
        (!changes.is_empty()).then(|| asterune_game_core::DocumentTerrain {
            field: field.clone(),
            changes,
        })
    }

    pub(super) fn terrain_sent_whole(&self) {
        let project = self.project.borrow();
        let field = project.document().terrain().map(|terrain| &terrain.field);
        self.terrain
            .stamp
            .set(field.map(|field| (field.generation(), field.revision())));
    }
}

pub(super) fn material_label(palette: &Palette, material: TerrainMaterial) -> String {
    match material {
        TerrainMaterial::AIR => tr!("terrain.materials.air"),
        TerrainMaterial::GRASS => tr!("terrain.materials.grass"),
        TerrainMaterial::MOSS => tr!("terrain.materials.moss"),
        TerrainMaterial::FOLIAGE => tr!("terrain.materials.foliage"),
        TerrainMaterial::GROUND => tr!("terrain.materials.ground"),
        TerrainMaterial::MUD => tr!("terrain.materials.mud"),
        TerrainMaterial::SAND => tr!("terrain.materials.sand"),
        TerrainMaterial::GRAVEL => tr!("terrain.materials.gravel"),
        TerrainMaterial::SANDSTONE => tr!("terrain.materials.sandstone"),
        TerrainMaterial::ROCK => tr!("terrain.materials.rock"),
        TerrainMaterial::SLATE => tr!("terrain.materials.slate"),
        TerrainMaterial::BASALT => tr!("terrain.materials.basalt"),
        TerrainMaterial::LIMESTONE => tr!("terrain.materials.limestone"),
        TerrainMaterial::SNOW => tr!("terrain.materials.snow"),
        TerrainMaterial::ICE => tr!("terrain.materials.ice"),
        TerrainMaterial::LAVA => tr!("terrain.materials.lava"),
        TerrainMaterial::ASPHALT => tr!("terrain.materials.asphalt"),
        TerrainMaterial::PAVERS => tr!("terrain.materials.pavers"),
        TerrainMaterial::CONCRETE => tr!("terrain.materials.concrete"),
        TerrainMaterial::COBBLESTONE => tr!("terrain.materials.cobblestone"),
        TerrainMaterial::BRICK => tr!("terrain.materials.brick"),
        TerrainMaterial::WOOD_PLANKS => tr!("terrain.materials.wood_planks"),
        other => palette.name(other).to_owned(),
    }
}

pub(in crate::host) struct TerrainState {
    pub(super) last_job: std::cell::Cell<Option<crate::tasks::TaskId>>,
    pub(super) map: std::cell::RefCell<MapJob>,
    pub(super) armed: std::cell::Cell<bool>,
    pub(super) stamp: std::cell::Cell<Option<(u64, u64)>>,
    pub(super) clipboard: std::cell::RefCell<Option<TerrainRegion>>,
    pub(super) chooser: std::cell::RefCell<Option<PendingImage>>,
    pub(super) images: std::cell::RefCell<std::collections::HashMap<String, ChosenImage>>,
    pub(super) spills: std::cell::RefCell<std::collections::HashMap<InstanceId, (LakeAsked, bool)>>,
}

pub(super) type LakeAsked = ((u64, u64), [u32; 3], u32);

impl Default for TerrainState {
    fn default() -> Self {
        Self {
            last_job: std::cell::Cell::new(None),
            map: std::cell::RefCell::new(MapJob::default()),
            armed: std::cell::Cell::new(false),
            stamp: std::cell::Cell::new(None),
            clipboard: std::cell::RefCell::new(None),
            chooser: std::cell::RefCell::new(None),
            images: std::cell::RefCell::new(std::collections::HashMap::new()),
            spills: std::cell::RefCell::default(),
        }
    }
}
