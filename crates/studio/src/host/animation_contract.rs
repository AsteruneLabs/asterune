use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Operation, Params, operation, shape_of};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{StudioHost, document_contract::read};

/// An edit, with an optional playhead at which to pose its result.
#[derive(Serialize, Deserialize, AstraType)]
struct CommandRequest {
    command: Command,
    at: Option<f32>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(
    tag = "name",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Command {
    Create {
        label: Option<String>,
        parent: Option<u64>,
    },
    BuildRig {
        template: String,
        surface: Option<Surface>,
        snap: Option<f32>,
        parent: Option<u64>,
        anchored: Option<bool>,
    },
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
    PathToCurve,
    Onion {
        frames: usize,
        step: Option<f32>,
    },
    Key {
        time: f32,
        track: String,
        position: Option<[f32; 3]>,
        rotation: Option<[f32; 4]>,
    },
    Capture {
        time: f32,
        all: Option<bool>,
        track: Option<String>,
    },
    KeyMany {
        time: f32,
        keys: Vec<PoseWrite>,
    },
    Rename {
        label: String,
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
        label: Option<String>,
    },
    RenameKeyframe {
        id: u64,
        label: String,
    },
    AddEvent {
        time: f32,
        label: Option<String>,
        value: Option<String>,
    },
    SetEvent {
        id: u64,
        label: Option<String>,
        value: Option<String>,
    },
    MoveEvents {
        moves: Vec<Move>,
    },
    RemoveEvents {
        ids: Vec<u64>,
    },
    RemoveKeyframes {
        ids: Vec<u64>,
    },
    DuplicateKeyframes {
        ids: Vec<u64>,
        to: f32,
    },
    MoveKeyframes {
        moves: Vec<Move>,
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
        poses: Vec<u64>,
        style: Option<u8>,
        direction: Option<u8>,
    },
    Weights {
        poses: Vec<u64>,
        weight: Option<f32>,
        #[serde(rename = "maskWeight")]
        mask_weight: Option<f32>,
    },
    Loop {
        value: bool,
    },
    Priority {
        value: u32,
    },
}

#[derive(Serialize, Deserialize, AstraType)]
struct Surface {
    point: [f32; 3],
}

#[derive(Serialize, Deserialize, AstraType)]
struct PoseWrite {
    track: String,
    position: Option<[f32; 3]>,
    rotation: Option<[f32; 4]>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Move {
    id: u64,
    time: f32,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Bind {
    sequence: Option<u64>,
    rig: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct At {
    time: Option<f32>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Id {
    id: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Posed {
    posed: usize,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Key {
    pose: u64,
    keyframe: u64,
    time: f32,
    weight: f32,
    mask_weight: f32,
    easing_style: u8,
    easing_style_name: String,
    easing_direction: u8,
    easing_direction_name: String,
    position: [f32; 3],
    rotation: [f32; 4],
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Track {
    name: String,
    parent: String,
    depth: usize,
    part: Option<u64>,
    in_rig: bool,
    mirror: String,
    muted: bool,
    locked: bool,
    keys: Vec<Key>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Marker {
    id: u64,
    name: String,
    time: f32,
    poses: usize,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ClipEvent {
    id: u64,
    name: String,
    value: String,
    time: f32,
    keyframe: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Template {
    name: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Tools {
    ik: bool,
    ik_length: usize,
    max_ik_length: usize,
    onion: usize,
    onion_step: f32,
    max_onion: usize,
    paths: bool,
    templates: Vec<Template>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Rig {
    id: u64,
    name: String,
    path: Option<String>,
    root: String,
    joints: usize,
    tracks: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct BoundRig {
    model: u64,
    name: Option<String>,
    root: String,
    joints: usize,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Sequence {
    id: u64,
    name: String,
    path: Option<String>,
    keyframes: usize,
    looped: bool,
    priority: u32,
    priority_name: String,
    length: f32,
    times: Vec<f32>,
    events: Vec<f32>,
    folder: String,
    owner: Option<String>,
    owner_kind: Option<OwnerKind>,
    owner_id: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct EnumEntry {
    name: String,
    value: u32,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Play {
    graph: u64,
    graph_name: String,
    layer: String,
    state: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct State {
    bound: bool,
    sequence: Option<u64>,
    name: Option<String>,
    looped: Option<bool>,
    priority: Option<u32>,
    priority_name: Option<String>,
    length: Option<f32>,
    path: Option<String>,
    adjusted: Option<bool>,
    rig: Option<BoundRig>,
    tracks: Option<Vec<Track>>,
    markers: Option<Vec<Marker>>,
    events: Option<Vec<ClipEvent>>,
    plays: Option<Vec<Play>>,
    sequences: Vec<Sequence>,
    rigs: Vec<Rig>,
    tools: Tools,
    easing_styles: Vec<EnumEntry>,
    easing_directions: Vec<EnumEntry>,
    priorities: Vec<EnumEntry>,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
enum OwnerKind {
    Graph,
    Rig,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum CommandOutcome {
    Done,
    Created {
        sequence: u64,
    },
    Built {
        model: u64,
        root: u64,
        objects: usize,
        joints: usize,
        template: String,
    },
    Event {
        id: u64,
    },
    Pose {
        pose: u64,
    },
    Keyed {
        keyed: usize,
        time: f32,
        held: Option<bool>,
    },
    Ik {
        ik: bool,
        length: usize,
    },
    Onion {
        onion: usize,
        step: f32,
    },
    Removed {
        removed: usize,
    },
    Curve {
        curve: u64,
    },
    Mirrored {
        mirrored: usize,
    },
    Duplicated {
        duplicated: usize,
    },
}

fn command(host: &StudioHost, payload: &Value) -> Result<Value, HostFailure> {
    let wire = "animation.command";
    let Some(command) = payload.get("command") else {
        return host
            .animation_invoke(wire, payload)
            .map_err(|problem| HostFailure::new("failed", problem));
    };
    let mut body = command.clone();
    if let Some(at) = payload.get("at")
        && let Some(fields) = body.as_object_mut()
    {
        fields.insert("at".to_owned(), at.clone());
    }
    let mut answer = host
        .animation_invoke(wire, &body)
        .map_err(|problem| HostFailure::new("failed", problem))?;
    if answer.is_null() {
        answer = json!({});
    }
    answer["kind"] = json!(match [
        "sequence",
        "model",
        "id",
        "pose",
        "keyed",
        "ik",
        "onion",
        "curve",
        "removed",
        "mirrored",
        "duplicated"
    ]
    .into_iter()
    .find(|key| answer.get(key).is_some())
    {
        Some("sequence") => "created",
        Some("model") => "built",
        Some("id") => "event",
        Some("pose") => "pose",
        Some("keyed") => "keyed",
        Some("ik") => "ik",
        Some("onion") => "onion",
        Some("curve") => "curve",
        Some("removed") => "removed",
        Some("mirrored") => "mirrored",
        Some("duplicated") => "duplicated",
        _ => "done",
    });
    let outcome: CommandOutcome = read(wire, answer)?;
    Ok(asterune_luau_contract::encode_reply(&outcome))
}

fn answer<T: DeserializeOwned>(
    host: &StudioHost,
    wire: &str,
    payload: &Value,
) -> Result<T, HostFailure> {
    read(
        wire,
        host.animation_invoke(wire, payload)
            .map_err(|problem| HostFailure::new("failed", problem))?,
    )
}

pub(crate) static ANIMATION: Domain<StudioHost, HostFailure> = Domain {
    name: "Animation",
    doc: "Edits animation clips and previews poses on the timeline.",
    source: "crates/studio/src/host/animation_contract.rs",
    codes: &["malformed"],
    operations: &[
        operation!("animation.state" => "state", "Reads the clip editor.", () => State,
            |host, ()| answer(host, "animation.state", &Value::Null), HostFailure::malformed),
        operation!("animation.bind" => "bind", "Binds a clip or rig. Zero clears the binding.", Bind => State,
            |host, req: Bind| answer(host, "animation.bind", &json!(req)), HostFailure::malformed),
        operation!("animation.sequenceOf" => "sequenceOf", "Finds the clip for an instance.", Id => Option<u64>,
            |host, req: Id| answer(host, "animation.sequenceOf", &json!(req)), HostFailure::malformed),
        operation!("animation.pose" => "pose", "Poses the bound rig or restores it when time is absent.", At => Posed,
            |host, req: At| answer(host, "animation.pose", &req.time.map_or(Value::Null, |time| json!({ "time": time }))), HostFailure::malformed),
        Operation {
            wire: "animation.command",
            client: "command",
            doc: "Applies a clip edit or rig tool command.",
            params: CommandRequest::params,
            reply: shape_of::<CommandOutcome>,
            call: command,
        },
    ],
    events: &[],
};
