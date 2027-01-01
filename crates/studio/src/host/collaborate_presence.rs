use asterune_collaborate_protocol::DocKey;
use asterune_collaborate_protocol::presence::{Caret, Gizmo, Pointer, Pose, PresenceField};
use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use glam::{Affine3A, Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};

use super::StudioHost;

/// The editor camera, as the view says it.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct CameraPose {
    pub eye: Vec<f32>,
    pub forward: Vec<f32>,
    pub up: Vec<f32>,
    #[serde(rename = "fieldOfView")]
    pub field_of_view: f32,
}

/// Hit position, surface normal and instance under the pointer. Terrain hits omit the instance.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct PointerAt {
    pub point: Vec<f32>,
    pub normal: Vec<f32>,
    pub id: Option<u64>,
}

/// A caret in a script or code file the editor shows: UTF-8 bytes from 0.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct CaretAt {
    pub script: u64,
    pub anchor: u64,
    pub head: u64,
}

/// What this person shows; a missing camera or pointer is hidden (off
/// the view, or kept private).
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Present {
    pub camera: Option<CameraPose>,
    pub pointer: Option<PointerAt>,
    pub tool: Option<String>,
    pub subject: Option<String>,
    pub caret: Option<CaretAt>,
    pub away: bool,
    pub bubble: Option<String>,
    pub activity: Option<String>,
    pub follow: Option<u64>,
    pub spotlight: bool,
}

/// Another person's camera: where, which way (a quaternion x, y, z, w), how
/// wide.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct PersonCamera {
    pub position: Vec<f32>,
    pub rotation: Vec<f32>,
    #[serde(rename = "fieldOfView")]
    pub field_of_view: f32,
}

/// An Object another person is dragging, where it is now (a 3×4 column
/// matrix).
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct Dragged {
    pub id: u64,
    pub transform: Vec<f32>,
}

/// Another person, as this window shows them.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct Person {
    /// Their participant id (what `follow` names).
    pub id: u64,
    pub account: u64,
    pub name: String,
    pub initials: String,
    /// 0–255 each.
    pub colour: Vec<u8>,
    /// Their scene's key, when they said.
    pub scene: Option<String>,
    /// In this window's scene: the rest of their presence is here.
    pub here: bool,
    pub camera: Option<PersonCamera>,
    pub pointer: Option<PointerAt>,
    /// This window's instances they have selected (and how many in all).
    pub selection: Vec<u64>,
    #[serde(rename = "selectionTotal")]
    pub selection_total: u64,
    pub tool: Option<String>,
    pub subject: Option<String>,
    pub dragging: Vec<Dragged>,
    /// Their caret, in a script or code file this window can open.
    pub caret: Option<CaretAt>,
    pub follow: Option<u64>,
    pub spotlight: bool,
    pub away: bool,
    pub activity: Option<String>,
    pub bubble: Option<String>,
    /// Seconds since their presence last changed.
    pub idle: f32,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct People {
    /// This person's participant id (none while not connected).
    pub me: Option<u64>,
    pub people: Vec<Person>,
}

pub(crate) static COLLABORATE_PRESENCE: Domain<StudioHost, HostFailure> = Domain {
    name: "CollaboratePresence",
    doc: "Shares camera, pointer, tool and caret positions with other editors.",
    source: "crates/studio/src/host/collaborate_presence.rs",
    codes: &["malformed"],
    operations: &[
        operation!("collaboratePresence.present" => "present", "Broadcasts presence changes up to 20 times per second during live collaboration.", Present => Nothing,
            |host: &StudioHost, request: Present| { host.collaborate_present(request); Ok::<_, HostFailure>(Nothing) }, HostFailure::malformed),
        operation!("collaboratePresence.people" => "people", "Everyone else in the project, in this window's ids.", () => People,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.collaborate_people()), HostFailure::malformed),
    ],
    events: &[Event {
        wire: "collaboratePresenceChanged",
        client: "onChanged",
        doc: "Someone's presence changed: ask with `people`.",
        payload: shape_of::<Nothing>,
    }],
};

fn vec3(values: &[f32]) -> Vec3 {
    Vec3::new(
        values.first().copied().unwrap_or_default(),
        values.get(1).copied().unwrap_or_default(),
        values.get(2).copied().unwrap_or_default(),
    )
}

fn triple(values: &[f32]) -> [f32; 3] {
    vec3(values).to_array()
}

pub(crate) fn camera_rotation(forward: Vec3, up: Vec3) -> Quat {
    let back = -forward.normalize_or(Vec3::NEG_Z);
    let right = up.cross(back).normalize_or(Vec3::X);
    let up = back.cross(right);
    Quat::from_mat3(&Mat3::from_cols(right, up, back)).normalize()
}

impl StudioHost {
    pub(super) fn collaborate_own_presence(&self) -> Vec<PresenceField> {
        let (scene, selection, dragging) = {
            let project = self.project.borrow();
            let document = project.document();
            let selection: Vec<_> = document
                .selection()
                .filter_map(|id| document.collaborate_record_of(id))
                .collect();
            let dragging = document.preview().is_some().then(|| {
                let arena = document.arena();
                let mut ids = Vec::new();
                let mut transforms = Vec::new();
                for id in document
                    .selection()
                    .take(asterune_collaborate_protocol::presence::SELECTION_CAP)
                {
                    if let (Some(record), Some(pose)) =
                        (document.collaborate_record_of(id), arena.world_pose(id))
                    {
                        ids.push(record);
                        let matrix =
                            Affine3A::from_rotation_translation(pose.rotation, pose.position);
                        transforms.push(matrix.to_cols_array());
                    }
                }
                Gizmo { ids, transforms }
            });
            (project.scene_key().map(str::to_owned), selection, dragging)
        };
        vec![
            PresenceField::Scene(scene),
            PresenceField::selection(&selection),
            PresenceField::Gizmo(dragging.filter(|gizmo| !gizmo.ids.is_empty())),
        ]
    }

    pub(super) fn collaborate_present(&self, request: Present) {
        let mut fields = self.collaborate_own_presence();
        fields.push(PresenceField::Camera(request.camera.map(|camera| Pose {
            position: triple(&camera.eye),
            rotation: camera_rotation(vec3(&camera.forward), vec3(&camera.up)).to_array(),
            fov: camera.field_of_view,
        })));
        let over = |id: Option<u64>| {
            let id = id?;
            self.project.borrow().document().collaborate_record_of(id)
        };
        fields.push(PresenceField::Pointer(request.pointer.map(|pointer| {
            Pointer {
                point: triple(&pointer.point),
                normal: triple(&pointer.normal),
                over: over(pointer.id),
            }
        })));
        fields.push(PresenceField::Tool(request.tool));
        fields.push(PresenceField::Subject(request.subject));
        fields.push(PresenceField::Follow(request.follow));
        fields.push(PresenceField::Spotlight(request.spotlight));
        fields.push(PresenceField::Away(request.away));
        fields.push(PresenceField::Activity(request.activity));
        fields.push(PresenceField::Bubble(request.bubble));
        let caret_key = request.caret.as_ref().and_then(|caret| {
            self.collaborate_script_key(caret.script)
                .map(|key| (key, caret.clone()))
        });
        let mut collaborate = self.collaborate.borrow_mut();
        let Some(live) = collaborate.live.as_mut().filter(|live| live.joined) else {
            return;
        };
        let caret = caret_key.and_then(|(doc, caret)| {
            let text = live.text(&doc);
            let at = |byte: u64| {
                u32::try_from(byte)
                    .ok()
                    .and_then(|byte| text.anchor(byte, false))
            };
            Some(Caret {
                anchor: at(caret.anchor)?,
                head: at(caret.head)?,
                doc,
            })
        });
        fields.push(PresenceField::Caret(caret));
        live.outbound.want(&fields);
        live.send_presence();
    }

    pub(super) fn collaborate_people(&self) -> People {
        let collaborate = self.collaborate.borrow();
        let Some(live) = collaborate.live.as_ref() else {
            return People {
                me: None,
                people: Vec::new(),
            };
        };
        let me = live.me().map(|me| me.id);
        let project = self.project.borrow();
        let document = project.document();
        let here = project.scene_key().map(str::to_owned);
        let root = project.root().to_path_buf();
        let mut people = Vec::new();
        for participant in live.participants() {
            if Some(participant.id) == me
                || people
                    .iter()
                    .any(|person: &Person| person.id == participant.id)
            {
                continue;
            }
            let (presence, changed) = match live.others.get(participant.id) {
                Some((presence, changed)) => (presence.clone(), changed.elapsed().as_secs_f32()),
                None => Default::default(),
            };
            let same = presence.scene().map(str::to_owned) == here;
            let mut person = Person {
                id: participant.id,
                account: participant.author.account,
                name: participant.name.clone(),
                initials: participant.initials(),
                colour: participant.rgb().to_vec(),
                scene: presence.scene().map(str::to_owned),
                here: same,
                camera: None,
                pointer: None,
                selection: Vec::new(),
                selection_total: 0,
                tool: None,
                subject: None,
                dragging: Vec::new(),
                caret: None,
                follow: None,
                spotlight: false,
                away: false,
                activity: None,
                bubble: None,
                idle: changed,
            };
            for field in &presence.fields {
                match field {
                    PresenceField::Tool(tool) => person.tool.clone_from(tool),
                    PresenceField::Follow(follow) => person.follow = *follow,
                    PresenceField::Spotlight(on) => person.spotlight = *on,
                    PresenceField::Away(away) => person.away = *away,
                    PresenceField::Activity(activity) => person.activity.clone_from(activity),
                    _ if !same => {}
                    PresenceField::Camera(Some(pose)) => {
                        person.camera = Some(PersonCamera {
                            position: pose.position.to_vec(),
                            rotation: pose.rotation.to_vec(),
                            field_of_view: pose.fov,
                        });
                    }
                    PresenceField::Pointer(Some(pointer)) => {
                        person.pointer = Some(PointerAt {
                            point: pointer.point.to_vec(),
                            normal: pointer.normal.to_vec(),
                            id: pointer
                                .over
                                .and_then(|record| document.collaborate_instance_of(record)),
                        });
                    }
                    PresenceField::Selection { ids, total } => {
                        person.selection = ids
                            .iter()
                            .filter_map(|record| document.collaborate_instance_of(*record))
                            .collect();
                        person.selection_total = u64::from(*total);
                    }
                    PresenceField::Subject(subject) => person.subject.clone_from(subject),
                    PresenceField::Gizmo(Some(gizmo)) => {
                        person.dragging = gizmo
                            .ids
                            .iter()
                            .zip(&gizmo.transforms)
                            .filter_map(|(record, transform)| {
                                Some(Dragged {
                                    id: document.collaborate_instance_of(*record)?,
                                    transform: transform.to_vec(),
                                })
                            })
                            .collect();
                    }
                    PresenceField::Bubble(bubble) => person.bubble.clone_from(bubble),
                    _ => {}
                }
            }
            if let Some(PresenceField::Caret(Some(caret))) = presence.get(7) {
                let script = match &caret.doc {
                    DocKey::Script(record) => document.collaborate_instance_of(*record),
                    DocKey::File(path) => self
                        .code
                        .borrow_mut()
                        .files
                        .as_mut()
                        .and_then(|files| files.locate(&root.join(path))),
                };
                let text = live.view().text(&caret.doc);
                if let (Some(script), Some(text)) = (script, text)
                    && let (Some(anchor), Some(head)) =
                        (text.resolve(&caret.anchor), text.resolve(&caret.head))
                {
                    person.caret = Some(CaretAt {
                        script,
                        anchor: u64::from(anchor),
                        head: u64::from(head),
                    });
                }
            }
            people.push(person);
        }
        People { me, people }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_looks_down_forward() {
        let forward = Vec3::new(1.0, -1.0, 0.0).normalize();
        let rotation = camera_rotation(forward, Vec3::Y);
        assert!((rotation * Vec3::NEG_Z).distance(forward) < 1e-5);
        assert!((rotation * Vec3::Y).dot(Vec3::Y) > 0.0, "upright");
        let ahead = camera_rotation(Vec3::NEG_Z, Vec3::Y);
        assert!(ahead.angle_between(Quat::IDENTITY) < 1e-5);
    }
}
