use anyhow::{Result, anyhow};

use asterune_game_core::Payload;
use asterune_game_core::instance::InstanceId;

use serde_json::Value;

use crate::document::animation::{PoseValue, RigTemplate};
use crate::i18n::tr;

pub(super) enum Command {
    Create {
        name: String,
        parent: Option<InstanceId>,
    },
    BuildRig {
        template: RigTemplate,
        origin: glam::Vec3,
        parent: Option<InstanceId>,
    },
    Tool(ToolCommand),
    Clip(ClipCommand),
    PathToCurve,
}

pub(super) enum ToolCommand {
    Ik {
        enabled: bool,
        length: Option<usize>,
    },
    Mute {
        track: String,
        value: bool,
    },
    Lock {
        track: String,
        value: bool,
    },
    Solo {
        track: String,
    },
    ReleaseHolds,
    Paths {
        shown: bool,
    },
    Onion {
        frames: usize,
        step: Option<f32>,
    },
}

pub(super) enum ClipCommand {
    Key {
        time: f32,
        track: String,
        value: PoseValue,
    },
    Capture {
        time: f32,
        all: bool,
        track: Option<String>,
    },
    KeyMany {
        time: f32,
        keys: Vec<(String, PoseValue)>,
    },
    Rename {
        name: String,
    },
    Clear {
        time: f32,
        track: String,
    },
    RemoveTrack {
        track: String,
    },
    Mirror {
        time: Option<f32>,
    },
    AddKeyframe {
        time: f32,
        name: Option<String>,
    },
    RenameKeyframe {
        id: InstanceId,
        name: String,
    },
    AddEvent {
        time: f32,
        name: String,
        value: String,
    },
    SetEvent {
        id: InstanceId,
        name: Option<String>,
        value: Option<String>,
    },
    MoveEvents {
        moves: Vec<(InstanceId, f32)>,
    },
    RemoveEvents {
        ids: Vec<InstanceId>,
    },
    RemoveKeyframes {
        ids: Vec<InstanceId>,
    },
    DuplicateKeyframes {
        ids: Vec<InstanceId>,
        at: f32,
    },
    MoveKeyframes {
        moves: Vec<(InstanceId, f32)>,
    },
    Shift {
        from: f32,
        delta: f32,
    },
    Scale {
        factor: f32,
    },
    Reverse,
    Snap {
        fps: f32,
    },
    Easing {
        poses: Vec<InstanceId>,
        style: Option<u8>,
        direction: Option<u8>,
    },
    Weights {
        poses: Vec<InstanceId>,
        weight: Option<f32>,
        mask_weight: Option<f32>,
    },
    Loop {
        value: bool,
    },
    Priority {
        value: u32,
    },
}

impl Command {
    pub(super) fn parse(name: &str, payload: &Value) -> Result<Self> {
        let required = payload.require();
        Ok(match name {
            "create" => Self::Create {
                name: payload
                    .text("label")
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .unwrap_or("Animation")
                    .to_owned(),
                parent: payload.uint("parent"),
            },
            "buildRig" => {
                let snap = payload.float("snap").unwrap_or_default();
                let origin = triple(
                    payload
                        .get("surface")
                        .and_then(|surface| surface.get("point")),
                )
                .map(glam::Vec3::from)
                .map(|point| {
                    if snap > 0.0 {
                        (point / snap).round() * snap
                    } else {
                        point
                    }
                })
                .unwrap_or(glam::Vec3::ZERO);
                Self::BuildRig {
                    template: payload
                        .text("template")
                        .and_then(RigTemplate::from_name)
                        .unwrap_or_default(),
                    origin,
                    parent: payload.uint("parent"),
                }
            }
            "ik" => Self::Tool(ToolCommand::Ik {
                enabled: payload.flag("enabled"),
                length: payload.uint("length").map(|length| length as usize),
            }),
            "mute" => Self::Tool(ToolCommand::Mute {
                track: required.text("track")?.to_owned(),
                value: payload.flag("value"),
            }),
            "lock" => Self::Tool(ToolCommand::Lock {
                track: required.text("track")?.to_owned(),
                value: payload.flag("value"),
            }),
            "solo" => Self::Tool(ToolCommand::Solo {
                track: required.text("track")?.to_owned(),
            }),
            "releaseHolds" => Self::Tool(ToolCommand::ReleaseHolds),
            "paths" => Self::Tool(ToolCommand::Paths {
                shown: payload.flag("shown"),
            }),
            "pathToCurve" => Self::PathToCurve,
            "onion" => Self::Tool(ToolCommand::Onion {
                frames: payload.uint("frames").unwrap_or_default() as usize,
                step: payload.float("step"),
            }),
            "key" => Self::Clip(ClipCommand::Key {
                time: required.float("time")?,
                track: required.text("track")?.to_owned(),
                value: pose_value(payload)?,
            }),
            "capture" => Self::Clip(ClipCommand::Capture {
                time: required.float("time")?,
                all: payload.flag("all"),
                track: payload.text("track").map(str::to_owned),
            }),
            "keyMany" => {
                let entries = payload
                    .array("keys")
                    .ok_or_else(|| anyhow!("keyMany requires a keys array"))?;
                let keys = entries
                    .iter()
                    .map(|entry| {
                        Ok((
                            entry.require().text("track")?.to_owned(),
                            pose_value(entry)?,
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                if keys.is_empty() {
                    return Err(anyhow!(
                        "{}",
                        tr!("animation.labels.no_clipboard_content_paste")
                    ));
                }
                Self::Clip(ClipCommand::KeyMany {
                    time: required.float("time")?,
                    keys,
                })
            }
            "rename" => Self::Clip(ClipCommand::Rename {
                name: required.text("label")?.to_owned(),
            }),
            "clear" => Self::Clip(ClipCommand::Clear {
                time: required.float("time")?,
                track: required.text("track")?.to_owned(),
            }),
            "removeTrack" => Self::Clip(ClipCommand::RemoveTrack {
                track: required.text("track")?.to_owned(),
            }),
            "mirror" => Self::Clip(ClipCommand::Mirror {
                time: payload.float("time"),
            }),
            "addKeyframe" => Self::Clip(ClipCommand::AddKeyframe {
                time: required.float("time")?,
                name: payload.text("label").map(str::to_owned),
            }),
            "renameKeyframe" => Self::Clip(ClipCommand::RenameKeyframe {
                id: required.id("id")?,
                name: payload
                    .text("label")
                    .ok_or_else(|| anyhow!("renameKeyframe requires a label"))?
                    .to_owned(),
            }),
            "addEvent" => Self::Clip(ClipCommand::AddEvent {
                time: required.float("time")?,
                name: payload.text("label").unwrap_or("Event").to_owned(),
                value: payload.text("value").unwrap_or("").to_owned(),
            }),
            "setEvent" => Self::Clip(ClipCommand::SetEvent {
                id: required.id("id")?,
                name: payload.text("label").map(str::to_owned),
                value: payload.text("value").map(str::to_owned),
            }),
            "moveEvents" => Self::Clip(ClipCommand::MoveEvents {
                moves: moves(payload)?,
            }),
            "removeEvents" => Self::Clip(ClipCommand::RemoveEvents {
                ids: ids(payload, "ids")?,
            }),
            "removeKeyframes" => Self::Clip(ClipCommand::RemoveKeyframes {
                ids: ids(payload, "ids")?,
            }),
            "duplicateKeyframes" => Self::Clip(ClipCommand::DuplicateKeyframes {
                ids: ids(payload, "ids")?,
                at: required.float("to")?,
            }),
            "moveKeyframes" => Self::Clip(ClipCommand::MoveKeyframes {
                moves: moves(payload)?,
            }),
            "shift" => Self::Clip(ClipCommand::Shift {
                from: required.float("from")?,
                delta: required.float("delta")?,
            }),
            "scale" => Self::Clip(ClipCommand::Scale {
                factor: required.float("factor")?,
            }),
            "reverse" => Self::Clip(ClipCommand::Reverse),
            "snap" => Self::Clip(ClipCommand::Snap {
                fps: required.float("fps")?,
            }),
            "easing" => Self::Clip(ClipCommand::Easing {
                poses: ids(payload, "poses")?,
                style: small(payload, "style")?,
                direction: small(payload, "direction")?,
            }),
            "weights" => Self::Clip(ClipCommand::Weights {
                poses: ids(payload, "poses")?,
                weight: payload.float("weight"),
                mask_weight: payload.float("maskWeight"),
            }),
            "loop" => Self::Clip(ClipCommand::Loop {
                value: payload.flag("value"),
            }),
            "priority" => Self::Clip(ClipCommand::Priority {
                value: u32::try_from(payload.uint("value").ok_or_else(|| {
                    anyhow!("{}", tr!("animation.labels.priority_value_required"))
                })?)
                .map_err(|_| anyhow!("priority is outside the supported range"))?,
            }),
            other => {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        "animation.errors.unknown_animation_command_other",
                        other = other
                    )
                ));
            }
        })
    }
}

fn pose_value(payload: &Value) -> Result<PoseValue> {
    let position = match payload.get("position") {
        None => [0.0; 3],
        Some(value) => triple(Some(value))
            .ok_or_else(|| anyhow!("`position` must contain three finite numbers"))?,
    };
    Ok(PoseValue {
        position,
        rotation: rotation(payload)?,
    })
}

fn small(payload: &Value, key: &str) -> Result<Option<u8>> {
    match payload.uint(key) {
        None => Ok(None),
        Some(value) if value <= u64::from(u8::MAX) => Ok(Some(value as u8)),
        Some(value) => Err(anyhow!(
            "{}",
            tr!(
                "animation.errors.value_not_valid_key",
                value = value,
                key = key
            )
        )),
    }
}

fn ids(payload: &Value, key: &str) -> Result<Vec<InstanceId>> {
    let array = payload.array(key).ok_or_else(|| {
        anyhow!(
            "{}",
            tr!(
                "animation.messages.command_requires_key_with_key",
                key = key
            )
        )
    })?;
    array
        .iter()
        .map(|value| {
            value.as_u64().ok_or_else(|| {
                anyhow!(
                    "{}",
                    tr!("animation.errors.key_must_instance_ids", key = key)
                )
            })
        })
        .collect()
}

fn moves(payload: &Value) -> Result<Vec<(InstanceId, f32)>> {
    let array = payload
        .array("moves")
        .ok_or_else(|| anyhow!("moveKeyframes requires a moves array of keyframe IDs and times"))?;
    array
        .iter()
        .map(|entry| Ok((entry.require().id("id")?, entry.require().float("time")?)))
        .collect()
}

fn rotation(payload: &Value) -> Result<[f32; 4]> {
    if let Some(quat) = payload.array("rotation").filter(|array| array.len() == 4) {
        let mut out = [0.0f32; 4];
        for (slot, value) in out.iter_mut().zip(quat) {
            *slot = value
                .as_f64()
                .ok_or_else(|| anyhow!("{}", tr!("animation.errors.rotation_must_numbers")))?
                as f32;
        }
        if out.iter().all(|value| value.is_finite()) {
            return Ok(out);
        }
        return Err(anyhow!("{}", tr!("animation.errors.rotation_must_numbers")));
    }
    let euler = triple(payload.get("euler")).ok_or_else(|| {
        anyhow!(
            "{}",
            tr!("animation.messages.key_requires_rotation_three_euler_angles")
        )
    })?;
    Ok(glam::Quat::from_euler(
        glam::EulerRot::XYZ,
        euler[0].to_radians(),
        euler[1].to_radians(),
        euler[2].to_radians(),
    )
    .to_array())
}

fn triple(value: Option<&Value>) -> Option<[f32; 3]> {
    let array = value?.as_array()?;
    if array.len() != 3 {
        return None;
    }
    let mut out = [0.0f32; 3];
    for (slot, number) in out.iter_mut().zip(array) {
        *slot = number.as_f64()? as f32;
        if !slot.is_finite() {
            return None;
        }
    }
    Some(out)
}

pub(super) struct Request {
    pub command: Command,
    pub preview_at: Option<f32>,
}

impl Request {
    pub(super) fn parse(name: &str, payload: &Value) -> Result<Self> {
        Ok(Self {
            command: Command::parse(name, payload)?,
            preview_at: payload
                .get("at")
                .map(|_| payload.require().float("at"))
                .transpose()?,
        })
    }
}
