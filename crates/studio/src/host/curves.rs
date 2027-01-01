use anyhow::{Result, anyhow};
use asterune_game_core::instance::InstanceId;
use asterune_game_core::{HostFailure, Payload};
use asterune_geometry::{Curve, CurveKind};
use asterune_luau_contract::{AstraType, Domain, operation};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::document::StudioDocument;
use crate::host::StudioHost;

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CurveDescription {
    pub id: u64,
    /// `CatmullRom` or `Bezier`.
    pub kind: String,
    pub closed: bool,
    pub length: f64,
    pub points: Vec<PointDescription>,
}

#[derive(Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PointDescription {
    /// In the Object's space.
    pub position: Vec<f64>,
    pub handle_in: Vec<f64>,
    pub handle_out: Vec<f64>,
    pub roll: f64,
    pub scale: f64,
    pub data: f64,
}

#[derive(Deserialize, AstraType)]
struct Of {
    id: u64,
}

fn vector(value: Vec3) -> Vec<f64> {
    value.to_array().map(f64::from).to_vec()
}

pub(crate) fn describe(document: &StudioDocument, id: InstanceId) -> Option<CurveDescription> {
    let curve = document.curve(id)?;
    let length = f64::from(curve.table().length());
    Some(CurveDescription {
        id,
        kind: kind_name(curve.kind).to_owned(),
        closed: curve.closed,
        length,
        points: curve
            .points
            .iter()
            .map(|point| PointDescription {
                position: vector(point.position),
                handle_in: vector(point.handle_in),
                handle_out: vector(point.handle_out),
                roll: f64::from(point.roll),
                scale: f64::from(point.scale),
                data: f64::from(point.data),
            })
            .collect(),
    })
}

fn kind_name(kind: CurveKind) -> &'static str {
    match kind {
        CurveKind::CatmullRom => "CatmullRom",
        CurveKind::Bezier => "Bezier",
    }
}

pub(crate) static CURVES: Domain<StudioHost, HostFailure> = Domain {
    name: "Curves",
    doc: "Reads control points in object space. Use `curve.*` document commands to edit them.",
    source: "crates/studio/src/host/curves.rs",
    codes: &["malformed"],
    operations: &[
        operation!("curves.describe" => "describe", "A Curve's kind, ends, length and points; nothing for an Object without one.", Of => Option<CurveDescription>,
            |host: &StudioHost, request: Of| Ok::<_, HostFailure>(describe(host.project.borrow().document(), request.id)), HostFailure::malformed),
    ],
    events: &[],
};

fn target(document: &StudioDocument, payload: &Value) -> Result<InstanceId> {
    let id = payload
        .uint("id")
        .or_else(|| document.primary())
        .ok_or_else(|| anyhow!("select a Curve first"))?;
    document
        .curve(id)
        .map(|_| id)
        .ok_or_else(|| anyhow!("{id} has no Curve"))
}

fn index(payload: &Value, curve: &Curve) -> Result<usize> {
    let index = payload
        .uint("index")
        .ok_or_else(|| anyhow!("expects a point index"))? as usize;
    (index < curve.points.len())
        .then_some(index)
        .ok_or_else(|| anyhow!("Curve point {index} does not exist"))
}

fn vec3(payload: &Value, name: &str) -> Result<Vec3> {
    let values = payload
        .get(name)
        .and_then(Value::as_array)
        .filter(|values| values.len() == 3)
        .ok_or_else(|| anyhow!("expects {name} as three numbers"))?;
    let axes: Vec<f32> = values
        .iter()
        .map(|value| value.as_f64().map(|axis| axis as f32))
        .collect::<Option<_>>()
        .ok_or_else(|| anyhow!("expects {name} as three numbers"))?;
    let value = Vec3::new(axes[0], axes[1], axes[2]);
    value
        .is_finite()
        .then_some(value)
        .ok_or_else(|| anyhow!("{name} must be finite"))
}

pub(super) fn command(
    document: &mut StudioDocument,
    action: &str,
    payload: &Value,
) -> Result<Value> {
    let id = target(document, payload)?;
    match action {
        "addPoint" => {
            let added = document.edit_curve(id, "Add curve point", |curve| {
                let after = payload
                    .uint("after")
                    .map(|after| after as usize)
                    .unwrap_or(curve.points.len().saturating_sub(1));
                if curve.points.len() >= asterune_game_core::instance::object::Curve::MAX_POINTS {
                    return Err(anyhow!(
                        "A curve supports up to {} points",
                        asterune_game_core::instance::object::Curve::MAX_POINTS
                    ));
                }
                Ok(match curve.split(after) {
                    Some(index) => index,
                    None => curve.extend(),
                })
            })?;
            Ok(json!(added))
        }
        "removePoint" => document.edit_curve(id, "Delete curve point", |curve| {
            let at = index(payload, curve)?;
            curve
                .remove(at)
                .then_some(Value::Null)
                .ok_or_else(|| anyhow!("A curve needs at least two points"))
        }),
        "movePoint" => {
            let mut position = vec3(payload, "position")?;
            if payload.boolean("world").unwrap_or(false) {
                let frame = document
                    .arena()
                    .world_pose(id)
                    .ok_or_else(|| anyhow!("{id} has no world transform"))?;
                position = frame.rotation.inverse() * (position - frame.position);
            }
            document.edit_curve(id, "Move curve point", |curve| {
                let at = index(payload, curve)?;
                let point = &mut curve.points[at];
                let mirrored = !payload.boolean("broken").unwrap_or(false);
                match payload.text("part").unwrap_or("point") {
                    "point" => point.position = position,
                    "in" => {
                        point.handle_in = position - point.position;
                        if mirrored {
                            point.handle_out =
                                -point.handle_in.normalize_or_zero() * point.handle_out.length();
                        }
                    }
                    "out" => {
                        point.handle_out = position - point.position;
                        if mirrored {
                            point.handle_in =
                                -point.handle_out.normalize_or_zero() * point.handle_in.length();
                        }
                    }
                    other => return Err(anyhow!("no point part {other:?}")),
                }
                Ok(Value::Null)
            })
        }
        "setPoint" => document.edit_curve(id, "Set curve point", |curve| {
            let at = index(payload, curve)?;
            let point = &mut curve.points[at];
            for (name, field) in [
                ("roll", &mut point.roll),
                ("scale", &mut point.scale),
                ("data", &mut point.data),
            ] {
                if let Some(value) = payload.number(name) {
                    if !value.is_finite() {
                        return Err(anyhow!("{name} must be finite"));
                    }
                    *field = value as f32;
                }
            }
            point.scale = point.scale.max(0.0);
            Ok(Value::Null)
        }),
        "setClosed" => {
            let closed = payload
                .boolean("closed")
                .ok_or_else(|| anyhow!("expects closed"))?;
            let label = if closed { "Close curve" } else { "Open curve" };
            document.edit_curve(id, label, |curve| {
                curve.closed = closed;
                Ok(Value::Null)
            })
        }
        "setType" => {
            let kind = match payload.text("type") {
                Some("CatmullRom") => CurveKind::CatmullRom,
                Some("Bezier") => CurveKind::Bezier,
                other => return Err(anyhow!("no curve type {other:?}")),
            };
            document.edit_curve(id, format!("Curve type {}", kind_name(kind)), |curve| {
                let flat = curve
                    .points
                    .iter()
                    .all(|point| point.handle_in == Vec3::ZERO && point.handle_out == Vec3::ZERO);
                curve.kind = kind;
                if kind == CurveKind::Bezier && flat {
                    curve.smooth_handles();
                }
                Ok(Value::Null)
            })
        }
        "smooth" => document.edit_curve(id, "Smooth curve handles", |curve| {
            curve.smooth_handles();
            Ok(Value::Null)
        }),
        "sweep" => {
            let profile = payload.text("profile").unwrap_or("Road");
            let made = document.sweep_curve(id, profile)?;
            Ok(json!(made))
        }
        "scatter" => {
            let template = payload
                .uint("template")
                .ok_or_else(|| anyhow!("scatter needs a template"))?;
            let spacing = payload.number("spacing").unwrap_or(4.0) as f32;
            let made = document.scatter_along_curve(id, template, spacing)?;
            Ok(json!(made))
        }
        "water" => {
            let width = payload.number("width").unwrap_or(8.0) as f32;
            let depth = payload.number("depth").unwrap_or(2.0) as f32;
            Ok(json!(document.water_along_curve(id, width, depth)?))
        }
        "terrain" => {
            use asterune_game_core::instance::object::CurveTerrain;
            let name = payload.text("mode").unwrap_or("Flatten");
            let mode = CurveTerrain::MODES
                .iter()
                .position(|known| *known == name)
                .ok_or_else(|| anyhow!("no terrain mode {name:?}"))?;
            let material = match payload.text("material") {
                Some(name) => {
                    asterune_game_core::instance::terrain::TerrainMaterial::from_name(name)
                        .ok_or_else(|| anyhow!("no terrain material {name:?}"))?;
                    asterune_game_core::enums::MATERIALS
                        .iter()
                        .position(|(known, _)| *known == name)
                        .ok_or_else(|| anyhow!("no material {name:?}"))? as u8
                }
                None => CurveTerrain::default().material,
            };
            let width = payload.number("width").unwrap_or(6.0) as f32;
            let depth = payload.number("depth").unwrap_or(2.0) as f32;
            let made = document.terrain_along_curve(id, mode as u8, width, depth, material)?;
            Ok(json!(made))
        }
        other => Err(anyhow!("unknown curve command {other:?}")),
    }
}
