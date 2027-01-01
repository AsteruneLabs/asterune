use serde::{Deserialize, Serialize};

use crate::Author;
use crate::model::{DocKey, RecordId};
use crate::perm::Role;

pub const PALETTE: [[u8; 3]; 12] = [
    [0xE5, 0x48, 0x4D],
    [0xF3, 0x62, 0x08],
    [0xB9, 0x87, 0x00],
    [0x30, 0xA3, 0x6B],
    [0x11, 0xA0, 0x90],
    [0x00, 0x90, 0xFF],
    [0x3E, 0x63, 0xDD],
    [0x8E, 0x4E, 0xC6],
    [0xD6, 0x40, 0x9F],
    [0x8D, 0x6E, 0x63],
    [0x5B, 0x8C, 0x2A],
    [0x6E, 0x79, 0xD6],
];

pub fn colour(index: u8, tint: f32) -> [u8; 3] {
    let base = PALETTE[usize::from(index) % PALETTE.len()];
    base.map(|channel| {
        let channel = f32::from(channel);
        (channel + (255.0 - channel) * tint.clamp(0.0, 1.0)).round() as u8
    })
}

pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let letters: String = match words.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(2).collect(),
        [first, .., last] => first.chars().take(1).chain(last.chars().take(1)).collect(),
    };
    letters.to_uppercase()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    pub id: u64,
    pub author: Author,
    pub name: String,
    pub colour: u8,
    pub role: Role,
    pub with: Option<u64>,
}

impl Participant {
    pub fn initials(&self) -> String {
        initials(&self.name)
    }

    pub fn rgb(&self) -> [u8; 3] {
        colour(self.colour, if self.with.is_some() { 0.35 } else { 0.0 })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub fov: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pointer {
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub over: Option<RecordId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gizmo {
    pub ids: Vec<RecordId>,
    pub transforms: Vec<[f32; 12]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caret {
    pub doc: DocKey,
    pub anchor: Vec<u8>,
    pub head: Vec<u8>,
}

pub const SELECTION_CAP: usize = 256;
pub const TEXT_CAP: usize = 512;
pub const ANCHOR_CAP: usize = 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PresenceField {
    Scene(Option<String>),
    Camera(Option<Pose>),
    Pointer(Option<Pointer>),
    Selection { ids: Vec<RecordId>, total: u32 },
    Tool(Option<String>),
    Subject(Option<String>),
    Gizmo(Option<Gizmo>),
    Caret(Option<Caret>),
    Follow(Option<u64>),
    Spotlight(bool),
    Away(bool),
    Activity(Option<String>),
    Bubble(Option<String>),
}

impl PresenceField {
    pub fn slot(&self) -> u8 {
        match self {
            PresenceField::Scene(_) => 0,
            PresenceField::Camera(_) => 1,
            PresenceField::Pointer(_) => 2,
            PresenceField::Selection { .. } => 3,
            PresenceField::Tool(_) => 4,
            PresenceField::Subject(_) => 5,
            PresenceField::Gizmo(_) => 6,
            PresenceField::Caret(_) => 7,
            PresenceField::Follow(_) => 8,
            PresenceField::Spotlight(_) => 9,
            PresenceField::Away(_) => 10,
            PresenceField::Activity(_) => 11,
            PresenceField::Bubble(_) => 12,
        }
    }

    pub fn is_global(&self) -> bool {
        matches!(
            self,
            PresenceField::Scene(_)
                | PresenceField::Tool(_)
                | PresenceField::Away(_)
                | PresenceField::Spotlight(_)
                | PresenceField::Follow(_)
                | PresenceField::Activity(_)
        )
    }

    pub fn clamped(self) -> Self {
        fn text(text: Option<String>) -> Option<String> {
            text.map(|mut text| {
                if text.len() > TEXT_CAP {
                    let mut end = TEXT_CAP;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.truncate(end);
                }
                text
            })
        }
        match self {
            PresenceField::Scene(scene) => PresenceField::Scene(text(scene)),
            PresenceField::Tool(tool) => PresenceField::Tool(text(tool)),
            PresenceField::Subject(subject) => PresenceField::Subject(text(subject)),
            PresenceField::Activity(activity) => PresenceField::Activity(text(activity)),
            PresenceField::Bubble(bubble) => PresenceField::Bubble(text(bubble)),
            PresenceField::Selection { mut ids, total } => {
                ids.truncate(SELECTION_CAP);
                PresenceField::Selection {
                    total: total.max(ids.len() as u32),
                    ids,
                }
            }
            PresenceField::Gizmo(Some(mut gizmo)) => {
                let len = gizmo
                    .ids
                    .len()
                    .min(gizmo.transforms.len())
                    .min(SELECTION_CAP);
                gizmo.ids.truncate(len);
                gizmo.transforms.truncate(len);
                PresenceField::Gizmo(Some(gizmo))
            }
            PresenceField::Caret(Some(caret)) => {
                let fits = caret.anchor.len() <= ANCHOR_CAP
                    && caret.head.len() <= ANCHOR_CAP
                    && match &caret.doc {
                        DocKey::File(path) => path.len() <= TEXT_CAP,
                        DocKey::Script(_) => true,
                    };
                PresenceField::Caret(fits.then_some(caret))
            }
            other => other,
        }
    }

    pub fn selection(ids: &[RecordId]) -> Self {
        PresenceField::Selection {
            ids: ids.iter().copied().take(SELECTION_CAP).collect(),
            total: ids.len() as u32,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Presence {
    pub fields: Vec<PresenceField>,
}

impl Presence {
    pub fn sanitize(delta: Vec<PresenceField>) -> Vec<PresenceField> {
        let mut latest = Presence::default();
        latest.merge(&delta);
        latest
            .fields
            .into_iter()
            .map(PresenceField::clamped)
            .collect()
    }

    pub fn merge(&mut self, delta: &[PresenceField]) {
        for field in delta {
            match self
                .fields
                .iter_mut()
                .find(|have| have.slot() == field.slot())
            {
                Some(have) => *have = field.clone(),
                None => self.fields.push(field.clone()),
            }
        }
        self.fields.sort_by_key(PresenceField::slot);
    }

    pub fn scene(&self) -> Option<&str> {
        self.fields.iter().find_map(|field| match field {
            PresenceField::Scene(scene) => scene.as_deref(),
            _ => None,
        })
    }

    pub fn get(&self, slot: u8) -> Option<&PresenceField> {
        self.fields.iter().find(|field| field.slot() == slot)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reaction {
    pub emoji: String,
    pub at: Option<[f32; 3]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: u64,
    pub author: Author,
    pub name: String,
    pub time_ms: u64,
    pub text: String,
    pub links: Vec<String>,
    pub mentions: Vec<u64>,
    pub reply_to: Option<u64>,
    pub reactions: Vec<Reacted>,
    pub edited: bool,
    pub deleted: bool,
}

pub const EMOJI_CAP: usize = 64;

pub fn toggle_reaction(reactions: &mut Vec<Reacted>, emoji: &str, account: u64) {
    match reactions
        .iter_mut()
        .find(|reaction| reaction.emoji == emoji)
    {
        Some(reaction) => {
            if let Some(at) = reaction.accounts.iter().position(|a| *a == account) {
                reaction.accounts.remove(at);
            } else {
                reaction.accounts.push(account);
            }
        }
        None => reactions.push(Reacted {
            emoji: emoji.to_owned(),
            accounts: vec![account],
        }),
    }
    reactions.retain(|reaction| !reaction.accounts.is_empty());
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Anchor {
    Instance {
        id: RecordId,
        offset: Option<[f32; 3]>,
    },
    Point {
        scene: String,
        at: [f32; 3],
    },
    Text {
        doc: DocKey,
        start: Vec<u8>,
        end: Vec<u8>,
    },
    Asset(String),
    Setting {
        doc: String,
        path: Vec<String>,
    },
    Version(u64),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reacted {
    pub emoji: String,
    pub accounts: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub id: u64,
    pub author: Author,
    pub name: String,
    pub time_ms: u64,
    pub text: String,
    pub mentions: Vec<u64>,
    pub reactions: Vec<Reacted>,
    pub edited: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub id: u64,
    pub anchor: Anchor,
    pub resolved: bool,
    pub orphaned: bool,
    pub comments: Vec<Comment>,
}

impl Thread {
    pub fn starter(&self) -> Option<&Comment> {
        self.comments.first()
    }

    pub fn participants(&self) -> Vec<u64> {
        let mut out: Vec<u64> = self
            .comments
            .iter()
            .map(|comment| comment.author.account)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CommentAction {
    Start {
        anchor: Anchor,
        text: String,
        mentions: Vec<u64>,
    },
    Reply {
        thread: u64,
        text: String,
        mentions: Vec<u64>,
    },
    Edit {
        thread: u64,
        comment: u64,
        text: String,
    },
    Delete {
        thread: u64,
        comment: u64,
    },
    Resolve {
        thread: u64,
        resolved: bool,
    },
    React {
        thread: u64,
        comment: u64,
        emoji: String,
    },
    Reanchor {
        thread: u64,
        anchor: Anchor,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxItem {
    pub id: u64,
    pub time_ms: u64,
    pub kind: InboxKind,
    pub subject: String,
    pub text: String,
    pub read: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InboxKind {
    Mention,
    Reply,
    CollaborateTest,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(rgb: [u8; 3]) -> f64 {
        let channel = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2])
    }

    fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn palette_reads_on_light_and_dark() {
        let (light, dark) = ([0xFA, 0xFA, 0xFA], [0x1E, 0x1E, 0x22]);
        for (index, rgb) in PALETTE.iter().enumerate() {
            let worst = contrast(*rgb, light).min(contrast(*rgb, dark));
            assert!(worst >= 3.0, "colour {index} {rgb:?} contrast {worst:.2}");
        }
    }

    #[test]
    fn initials_of_names() {
        assert_eq!(initials("Ana Lopez"), "AL");
        assert_eq!(initials("mia"), "MI");
        assert_eq!(initials("Claude (with Ana)"), "CA");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn merge_keeps_latest_per_field() {
        let mut presence = Presence::default();
        presence.merge(&[
            PresenceField::Tool(Some("move".into())),
            PresenceField::Away(false),
        ]);
        presence.merge(&[PresenceField::Tool(Some("scale".into()))]);
        assert_eq!(presence.fields.len(), 2);
        assert_eq!(
            presence.get(4),
            Some(&PresenceField::Tool(Some("scale".into())))
        );
    }

    #[test]
    fn presence_clamps_outgoing_payloads() {
        let long = "é".repeat(TEXT_CAP);
        let PresenceField::Bubble(Some(bubble)) = PresenceField::Bubble(Some(long)).clamped()
        else {
            panic!()
        };
        assert_eq!(bubble.len(), TEXT_CAP);
        let gizmo = PresenceField::Gizmo(Some(Gizmo {
            ids: (0..10_000).collect(),
            transforms: vec![[0.0; 12]; 9_000],
        }))
        .clamped();
        let PresenceField::Gizmo(Some(gizmo)) = gizmo else {
            panic!()
        };
        assert_eq!((gizmo.ids.len(), gizmo.transforms.len()), (256, 256));
        let uneven = PresenceField::Gizmo(Some(Gizmo {
            ids: vec![1, 2, 3],
            transforms: vec![[0.0; 12]; 2],
        }))
        .clamped();
        let PresenceField::Gizmo(Some(uneven)) = uneven else {
            panic!()
        };
        assert_eq!(uneven.ids, vec![1, 2]);
        let caret = PresenceField::Caret(Some(Caret {
            doc: DocKey::Script(1),
            anchor: vec![0; ANCHOR_CAP + 1],
            head: vec![],
        }));
        assert_eq!(caret.clamped(), PresenceField::Caret(None));
        let selection = PresenceField::Selection {
            ids: (0..300).collect(),
            total: 0,
        }
        .clamped();
        assert_eq!(
            selection,
            PresenceField::Selection {
                ids: (0..256).collect(),
                total: 256
            }
        );
    }

    #[test]
    fn toggle_reaction_adds_then_removes() {
        let mut reactions = Vec::new();
        toggle_reaction(&mut reactions, "👍", 1);
        toggle_reaction(&mut reactions, "👍", 2);
        toggle_reaction(&mut reactions, "🎉", 1);
        assert_eq!(reactions[0].accounts, vec![1, 2]);
        toggle_reaction(&mut reactions, "👍", 1);
        toggle_reaction(&mut reactions, "🎉", 1);
        assert_eq!(
            reactions,
            vec![Reacted {
                emoji: "👍".into(),
                accounts: vec![2]
            }]
        );
    }

    #[test]
    fn selection_caps_ids_and_keeps_count() {
        let ids: Vec<u64> = (0..1000).collect();
        let PresenceField::Selection { ids, total } = PresenceField::selection(&ids) else {
            panic!()
        };
        assert_eq!(ids.len(), SELECTION_CAP);
        assert_eq!(total, 1000);
    }
}
