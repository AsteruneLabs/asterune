use std::collections::BTreeMap;
use std::sync::Mutex;

use serde_json::{Value, json};

use crate::instance::InstanceId;
use crate::instance::ecs::FieldValue;
use crate::reflection::{EnumValue, TransformValue, UDimValue, Variant};

pub const STEP_SECONDS: f32 = 1.0 / 60.0;

pub const SPEED_RANGE: (f32, f32) = (0.05, 4.0);

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Pause,
    Resume,
    Step {
        frames: u32,
    },
    Speed(f32),
    Snapshot,
    Live {
        rate: f32,
    },
    Set {
        id: InstanceId,
        values: Vec<(String, Variant)>,
    },
    SetComponent {
        id: InstanceId,
        component: String,
        field: String,
        value: FieldValue,
    },
    SetAttribute {
        id: InstanceId,
        name: String,
        value: Option<Variant>,
    },
    SetTags {
        id: InstanceId,
        tags: Vec<String>,
    },
    UnloadScene {
        handle: u32,
    },
    ReloadScene {
        handle: u32,
    },
    Watch {
        id: Option<InstanceId>,
    },
    Solo {
        id: Option<InstanceId>,
    },
    ScrubCamera {
        time: Option<f64>,
    },
}

static QUEUE: Mutex<Vec<Command>> = Mutex::new(Vec::new());

fn queue() -> std::sync::MutexGuard<'static, Vec<Command>> {
    QUEUE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn receive(record: &str) -> bool {
    if !record.starts_with("{\"inspect\"") {
        return false;
    }
    match serde_json::from_str::<Value>(record) {
        Ok(value) => match parse(&value["inspect"]) {
            Ok(command) => queue().push(command),
            Err(error) => tracing::warn!("Inspector control rejected: {error}"),
        },
        Err(error) => tracing::warn!("Unreadable inspector control line: {error}"),
    }
    true
}

pub fn send(command: Command) {
    queue().push(command);
}

pub fn take_commands() -> Vec<Command> {
    std::mem::take(&mut *queue())
}

pub fn parse(value: &Value) -> Result<Command, String> {
    let op = value["op"]
        .as_str()
        .ok_or("an inspector command needs an op")?;
    let number = |name: &str| value[name].as_f64();
    Ok(match op {
        "pause" => Command::Pause,
        "resume" => Command::Resume,
        "step" => Command::Step {
            frames: number("frames").unwrap_or(1.0).clamp(1.0, 600.0) as u32,
        },
        "speed" => {
            let speed = number("value").ok_or("speed takes a value")? as f32;
            if !speed.is_finite() {
                return Err("speed must be a number".to_owned());
            }
            Command::Speed(speed.clamp(SPEED_RANGE.0, SPEED_RANGE.1))
        }
        "watch" => Command::Watch {
            id: value["id"].as_u64(),
        },
        "solo" => Command::Solo {
            id: value["id"].as_u64(),
        },
        "scrubCamera" => Command::ScrubCamera {
            time: number("time").filter(|time| time.is_finite()),
        },
        "snapshot" => Command::Snapshot,
        "live" => Command::Live {
            rate: number("rate").unwrap_or(0.0).clamp(0.0, 30.0) as f32,
        },
        "set" => {
            let id = value["id"].as_u64().ok_or("set takes an id")?;
            let values = value["values"]
                .as_object()
                .ok_or("set takes values")?
                .iter()
                .map(|(name, value)| {
                    variant_from_json(value)
                        .map(|variant| (name.clone(), variant))
                        .ok_or_else(|| format!("{name}: not a value"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            Command::Set { id, values }
        }
        "component" => Command::SetComponent {
            id: value["id"].as_u64().ok_or("component takes an id")?,
            component: value["component"]
                .as_str()
                .ok_or("component takes a component")?
                .to_owned(),
            field: value["field"]
                .as_str()
                .ok_or("component takes a field")?
                .to_owned(),
            value: serde_json::from_value(value["value"].clone())
                .map_err(|error| format!("component value: {error}"))?,
        },
        "attribute" => Command::SetAttribute {
            id: value["id"].as_u64().ok_or("attribute takes an id")?,
            name: value["name"]
                .as_str()
                .ok_or("attribute takes a name")?
                .to_owned(),
            value: match &value["value"] {
                Value::Null => None,
                typed => Some(variant_from_json(typed).ok_or("attribute value: not a value")?),
            },
        },
        "tags" => Command::SetTags {
            id: value["id"].as_u64().ok_or("tags takes an id")?,
            tags: value["tags"]
                .as_array()
                .ok_or("tags takes tags")?
                .iter()
                .map(|tag| tag.as_str().map(str::to_owned).ok_or("a tag is text"))
                .collect::<Result<_, _>>()?,
        },
        "unloadScene" => Command::UnloadScene {
            handle: value["handle"]
                .as_u64()
                .ok_or("unloadScene takes a handle")? as u32,
        },
        "reloadScene" => Command::ReloadScene {
            handle: value["handle"]
                .as_u64()
                .ok_or("reloadScene takes a handle")? as u32,
        },
        other => return Err(format!("{other} is not an inspector command")),
    })
}

pub fn command_json(command: &Command) -> Value {
    match command {
        Command::Pause => json!({ "op": "pause" }),
        Command::Resume => json!({ "op": "resume" }),
        Command::Step { frames } => json!({ "op": "step", "frames": frames }),
        Command::Speed(speed) => json!({ "op": "speed", "value": speed }),
        Command::Snapshot => json!({ "op": "snapshot" }),
        Command::Live { rate } => json!({ "op": "live", "rate": rate }),
        Command::Set { id, values } => json!({
            "op": "set",
            "id": id,
            "values": values
                .iter()
                .map(|(name, value)| (name.clone(), variant_to_json(value)))
                .collect::<serde_json::Map<_, _>>(),
        }),
        Command::SetComponent {
            id,
            component,
            field,
            value,
        } => json!({
            "op": "component",
            "id": id,
            "component": component,
            "field": field,
            "value": value,
        }),
        Command::SetAttribute { id, name, value } => json!({
            "op": "attribute",
            "id": id,
            "name": name,
            "value": value.as_ref().map(variant_to_json),
        }),
        Command::SetTags { id, tags } => json!({ "op": "tags", "id": id, "tags": tags }),
        Command::UnloadScene { handle } => json!({ "op": "unloadScene", "handle": handle }),
        Command::ReloadScene { handle } => json!({ "op": "reloadScene", "handle": handle }),
        Command::Watch { id } => json!({ "op": "watch", "id": id }),
        Command::Solo { id } => json!({ "op": "solo", "id": id }),
        Command::ScrubCamera { time } => json!({ "op": "scrubCamera", "time": time }),
    }
}

pub fn scenes_json(world: &crate::world::World) -> Value {
    let arena = world.instances();
    Value::Array(
        world
            .loaded_scenes()
            .iter()
            .map(|scene| {
                json!({
                    "handle": scene.handle.get(),
                    "key": scene.key,
                    "main": scene.main,
                    "state": format!("{:?}", scene.state),
                    "players": scene.options.players.as_ref().map(|players| players.iter().collect::<Vec<_>>()),
                    "instances": match scene.root {
                        Some(root) if root == world.world_root_id() => world
                            .flat_main_content(&[])
                            .into_iter()
                            .map(|id| arena.descendants(id).len() + 1)
                            .sum(),
                        Some(root) => arena.descendants(root).len() + 1,
                        None => 0,
                    },
                    "loadSeconds": scene.load_seconds,
                    "error": scene.error,
                })
            })
            .collect(),
    )
}

pub fn report(record: Value) {
    if let Some(prefix) = crate::log_pipe::log_pipe() {
        asterune_log::pipe_line(prefix, json!({ "inspect": record }));
    }
}

pub fn variant_to_json(value: &Variant) -> Value {
    let (tag, body) = match value {
        Variant::Nil => ("Nil", Value::Null),
        Variant::Bool(value) => ("Bool", json!(value)),
        Variant::Int(value) => ("Int", json!(value)),
        Variant::Float(value) => (
            "Float",
            if value.is_finite() {
                json!(value)
            } else if value.is_nan() {
                json!("nan")
            } else if *value > 0.0 {
                json!("inf")
            } else {
                json!("-inf")
            },
        ),
        Variant::String(value) => ("String", json!(value)),
        Variant::Vector2(value) => ("Vector2", json!(value)),
        Variant::Vector3(value) => ("Vector3", json!(value)),
        Variant::Color(value) => ("Color", json!(value)),
        Variant::Transform(frame) => (
            "Transform",
            json!({ "p": frame.position, "r": frame.rotation }),
        ),
        Variant::UDim(value) => ("UDim", json!([value.scale, value.offset])),
        Variant::UDim2([x, y]) => ("UDim2", json!([x.scale, x.offset, y.scale, y.offset])),
        Variant::Rect(value) => ("Rect", json!(value)),
        Variant::Ray { origin, direction } => ("Ray", json!({ "o": origin, "d": direction })),
        Variant::Enum(value) => ("Enum", json!({ "e": value.enum_name, "v": value.value })),
        Variant::ContentId(value) => ("ContentId", json!(value)),
        Variant::PhysicalProperties(value) => (
            "PhysicalProperties",
            json!([
                value.density,
                value.friction,
                value.elasticity,
                value.friction_weight,
                value.elasticity_weight
            ]),
        ),
        Variant::NumberRange(value) => ("NumberRange", json!(value)),
        Variant::NumberSequence(keys) => (
            "NumberSequence",
            Value::Array(keys.iter().map(|(t, v, e)| json!([t, v, e])).collect()),
        ),
        Variant::ColorSequence(keys) => (
            "ColorSequence",
            Value::Array(keys.iter().map(|(t, c)| json!([t, c])).collect()),
        ),
        Variant::Array(items) => (
            "Array",
            Value::Array(items.iter().map(variant_to_json).collect()),
        ),
        Variant::Map(entries) => (
            "Map",
            Value::Object(
                entries
                    .iter()
                    .map(|(key, value)| (key.clone(), variant_to_json(value)))
                    .collect(),
            ),
        ),
        Variant::Instance(id) => ("Instance", json!(id)),
    };
    json!({ "t": tag, "v": body })
}

fn floats<const N: usize>(value: &Value) -> Option<[f32; N]> {
    let items = value.as_array()?;
    if items.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (slot, item) in out.iter_mut().zip(items) {
        *slot = item.as_f64()? as f32;
    }
    Some(out)
}

fn static_enum_name(name: &str) -> Option<&'static str> {
    crate::enums::enum_types()
        .map(|(enum_name, _)| enum_name)
        .find(|enum_name| *enum_name == name)
}

pub fn variant_from_json(value: &Value) -> Option<Variant> {
    let body = &value["v"];
    Some(match value["t"].as_str()? {
        "Nil" => Variant::Nil,
        "Bool" => Variant::Bool(body.as_bool()?),
        "Int" => Variant::Int(body.as_i64()?),
        "Float" => Variant::Float(match body {
            Value::String(text) => match text.as_str() {
                "inf" => f64::INFINITY,
                "-inf" => f64::NEG_INFINITY,
                "nan" => f64::NAN,
                _ => return None,
            },
            other => other.as_f64()?,
        }),
        "String" => Variant::String(body.as_str()?.to_owned()),
        "Vector2" => Variant::Vector2(floats(body)?),
        "Vector3" => Variant::Vector3(floats(body)?),
        "Color" => Variant::Color(floats(body)?),
        "Transform" => Variant::Transform(TransformValue {
            position: floats(&body["p"])?,
            rotation: floats(&body["r"])?,
        }),
        "UDim" => {
            let [scale, offset] = floats::<2>(body)?;
            Variant::UDim(UDimValue {
                scale,
                offset: offset as i32,
            })
        }
        "UDim2" => {
            let [xs, xo, ys, yo] = floats::<4>(body)?;
            Variant::UDim2([
                UDimValue {
                    scale: xs,
                    offset: xo as i32,
                },
                UDimValue {
                    scale: ys,
                    offset: yo as i32,
                },
            ])
        }
        "Rect" => Variant::Rect(floats(body)?),
        "Ray" => Variant::Ray {
            origin: floats(&body["o"])?,
            direction: floats(&body["d"])?,
        },
        "Enum" => Variant::Enum(EnumValue {
            enum_name: static_enum_name(body["e"].as_str()?)?,
            value: u32::try_from(body["v"].as_u64()?).ok()?,
        }),
        "ContentId" => Variant::ContentId(body.as_str()?.to_owned()),
        "PhysicalProperties" => {
            let [
                density,
                friction,
                elasticity,
                friction_weight,
                elasticity_weight,
            ] = floats::<5>(body)?;
            Variant::PhysicalProperties(crate::PhysicalProperties::custom(
                density,
                friction,
                elasticity,
                friction_weight,
                elasticity_weight,
            ))
        }
        "NumberRange" => Variant::NumberRange(floats(body)?),
        "NumberSequence" => Variant::NumberSequence(
            body.as_array()?
                .iter()
                .map(|key| floats::<3>(key).map(|[t, v, e]| (t, v, e)))
                .collect::<Option<_>>()?,
        ),
        "ColorSequence" => Variant::ColorSequence(
            body.as_array()?
                .iter()
                .map(|key| Some((key[0].as_f64()? as f32, floats(&key[1])?)))
                .collect::<Option<_>>()?,
        ),
        "Array" => Variant::Array(
            body.as_array()?
                .iter()
                .map(variant_from_json)
                .collect::<Option<_>>()?,
        ),
        "Map" => Variant::Map(
            body.as_object()?
                .iter()
                .map(|(key, value)| Some((key.clone(), variant_from_json(value)?)))
                .collect::<Option<BTreeMap<_, _>>>()?,
        ),
        "Instance" => Variant::Instance(match body {
            Value::Null => None,
            other => Some(other.as_u64()?),
        }),
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct LiveSnapshot {
    pub frame: u64,
    pub clock: f64,
    pub ids: Vec<InstanceId>,
    pub astx: Vec<u8>,
}

const LIVE_MAGIC: &[u8; 8] = b"ASTLIVE1";

pub struct PendingSnapshot {
    frame: u64,
    clock: f64,
    arena: crate::instance::InstanceArena,
    excluded: Vec<InstanceId>,
}

impl PendingSnapshot {
    pub fn finish(self) -> Result<LiveSnapshot, String> {
        let (ids, astx) = crate::restore::capture_arena(&self.arena, &self.excluded)
            .map_err(|error| error.to_string())?;
        Ok(LiveSnapshot {
            frame: self.frame,
            clock: self.clock,
            ids,
            astx,
        })
    }
}

impl LiveSnapshot {
    pub fn of(world: &crate::world::World, frame: u64) -> Result<Self, String> {
        Self::begin(world, frame).finish()
    }

    pub fn begin(world: &crate::world::World, frame: u64) -> PendingSnapshot {
        PendingSnapshot {
            frame,
            clock: world.clock(),
            arena: world.instances().share(),
            excluded: world.engine_interface(),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(32 + self.ids.len() * 8 + self.astx.len());
        bytes.extend_from_slice(LIVE_MAGIC);
        bytes.extend_from_slice(&self.frame.to_le_bytes());
        bytes.extend_from_slice(&self.clock.to_le_bytes());
        bytes.extend_from_slice(&(self.ids.len() as u64).to_le_bytes());
        for id in &self.ids {
            bytes.extend_from_slice(&id.to_le_bytes());
        }
        bytes.extend_from_slice(&self.astx);
        bytes
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let word = |at: usize| -> Result<[u8; 8], String> {
            bytes
                .get(at..at + 8)
                .and_then(|slice| slice.try_into().ok())
                .ok_or_else(|| "a live snapshot ended early".to_owned())
        };
        if bytes.get(..8) != Some(LIVE_MAGIC.as_slice()) {
            return Err("not a live snapshot".to_owned());
        }
        let frame = u64::from_le_bytes(word(8)?);
        let clock = f64::from_le_bytes(word(16)?);
        let count = usize::try_from(u64::from_le_bytes(word(24)?))
            .map_err(|_| "a live snapshot too large".to_owned())?;
        let start = 32usize;
        let end = count
            .checked_mul(8)
            .and_then(|length| length.checked_add(start))
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| "a live snapshot ended early".to_owned())?;
        let ids = (0..count)
            .map(|index| word(start + index * 8).map(u64::from_le_bytes))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            frame,
            clock,
            ids,
            astx: bytes[end..].to_vec(),
        })
    }

    pub fn arena(&self) -> Result<crate::instance::InstanceArena, String> {
        crate::serialize::load_astx_numbered(&self.astx, &self.ids)
            .map_err(|error| error.to_string())
    }

    pub fn write_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        let partial = path.with_extension("partial");
        asterune_platform::fs::write(&partial, self.to_bytes())?;
        asterune_platform::fs::rename(&partial, path)
    }
}

const _: () = {
    const fn sendable<T: Send>() {}
    sendable::<PendingSnapshot>();
};

#[cfg(test)]
mod tests;
