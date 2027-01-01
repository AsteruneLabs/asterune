use super::frame_events::EventLog;
use super::prompts::PromptEvent;
use crate::input::InputEvent;
use crate::instance::InstanceId;
use crate::physics::{ContactGeometry, PartContactState};
use crate::world::model::World;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartTouch {
    pub contact: ContactGeometry,
    pub began: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickEvent {
    pub object: InstanceId,
    pub player_id: i64,
    pub kind: ClickKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickKind {
    Click,
    HoverEnter,
    HoverLeave,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerEvent {
    pub player_id: i64,
    pub joined: bool,
    pub joining: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Interactions {
    touches: EventLog<PartTouch>,
    prompts: EventLog<PromptEvent>,
    players: EventLog<PlayerEvent>,
    joined: std::collections::BTreeSet<i64>,
    clicks: EventLog<ClickEvent>,
    hovers: std::collections::BTreeMap<i64, InstanceId>,
    pub(crate) kicks: Vec<(i64, String)>,
    clock: f64,
    touch_counts: std::collections::HashMap<(u64, u64), u32>,
    pair_bodies: std::collections::HashMap<(u64, u64), (u64, u64)>,
}

impl World {
    pub fn clock(&self) -> f64 {
        self.interactions.clock
    }

    #[doc(hidden)]
    pub fn advance_clock(&mut self, dt: f32) {
        self.interactions.clock += f64::from(dt);
    }

    #[doc(hidden)]
    pub fn step_touches(&mut self) -> Vec<PartTouch> {
        let parts = self.drain_part_contact_events();
        let (owner, rigs) = {
            let scene = self.physics_scene();
            let mut rigs: std::collections::HashMap<u64, InstanceId> = Default::default();
            let owners: std::collections::HashMap<u64, u64> = parts
                .iter()
                .flat_map(|event| [event.contact.object0, event.contact.object1])
                .map(|collider| {
                    let desc = scene.collider(collider);
                    if let Some(rig) = desc.and_then(|desc| desc.rig) {
                        rigs.insert(collider, rig);
                    }
                    let body = desc.and_then(|desc| desc.body);
                    (collider, body.unwrap_or(collider))
                })
                .collect();
            (owners, rigs)
        };
        let owner_of = |collider: u64| owner.get(&collider).copied().unwrap_or(collider);
        let mut touches: Vec<PartTouch> = Vec::new();
        let counts = &mut self.interactions.touch_counts;
        let pair_bodies = &mut self.interactions.pair_bodies;
        fn counted(
            counts: &mut std::collections::HashMap<(u64, u64), u32>,
            key: (u64, u64),
            began: bool,
        ) -> bool {
            if began {
                let count = counts.entry(key).or_insert(0);
                *count += 1;
                *count == 1
            } else {
                match counts.get_mut(&key) {
                    Some(count) if *count > 1 => {
                        *count -= 1;
                        false
                    }
                    Some(_) => {
                        counts.remove(&key);
                        true
                    }
                    None => false,
                }
            }
        }
        for event in &parts {
            let began = event.state == PartContactState::Began;
            let contact = event.contact;
            if let (Some(a), Some(b)) = (rigs.get(&contact.object0), rigs.get(&contact.object1))
                && a == b
            {
                continue;
            }
            let pair = (
                contact.object0.min(contact.object1),
                contact.object0.max(contact.object1),
            );
            let bodies = if began {
                let bodies = (owner_of(pair.0), owner_of(pair.1));
                pair_bodies.insert(pair, bodies);
                bodies
            } else {
                pair_bodies
                    .remove(&pair)
                    .unwrap_or_else(|| (owner_of(pair.0), owner_of(pair.1)))
            };
            let (body0, body1) = if contact.object0 == pair.0 {
                bodies
            } else {
                (bodies.1, bodies.0)
            };
            if body0 == body1 {
                touches.push(PartTouch { contact, began });
                continue;
            }
            if (body0, body1) != (contact.object0, contact.object1) {
                touches.push(PartTouch { contact, began });
            }
            let key = (body0.min(body1), body0.max(body1));
            if counted(counts, key, began) {
                let mut whole = contact;
                (whole.object0, whole.object1) = (body0, body1);
                touches.push(PartTouch {
                    contact: whole,
                    began,
                });
            }
        }
        for touch in &touches {
            self.interactions.touches.push(*touch);
        }
        touches
    }

    pub fn touch_events(&self) -> &EventLog<PartTouch> {
        &self.interactions.touches
    }

    pub fn prompt_events(&self) -> &EventLog<PromptEvent> {
        &self.interactions.prompts
    }

    pub(crate) fn note_prompt_event(&mut self, event: PromptEvent) {
        self.interactions.prompts.push(event);
    }

    pub(crate) fn begin_frame_interactions(&mut self) {
        self.interactions.touches.begin_frame();
        self.interactions.prompts.begin_frame();
        self.interactions.clicks.begin_frame();
        self.interactions.players.begin_frame();
        self.triggers.begin_frame();
    }

    pub fn record_click(&mut self, object: InstanceId, player_id: i64) {
        self.interactions.clicks.push(ClickEvent {
            object,
            player_id,
            kind: ClickKind::Click,
        });
    }

    pub fn set_click_hover(&mut self, player_id: i64, object: Option<InstanceId>) -> bool {
        let before = self.interactions.hovers.get(&player_id).copied();
        if before == object {
            return false;
        }
        if let Some(left) = before {
            self.interactions.hovers.remove(&player_id);
            self.record_click_hover(left, player_id, false);
        }
        if let Some(entered) = object {
            self.interactions.hovers.insert(player_id, entered);
            self.record_click_hover(entered, player_id, true);
        }
        true
    }

    pub(crate) fn click_hovers(&self) -> Vec<(i64, InstanceId)> {
        let hovers = self.interactions.hovers.iter();
        hovers.map(|(player, object)| (*player, *object)).collect()
    }

    pub(crate) fn restore_click_hovers(&mut self, hovers: &[(i64, InstanceId)]) {
        self.interactions.hovers = hovers.iter().copied().collect();
    }

    fn record_click_hover(&mut self, object: InstanceId, player_id: i64, entered: bool) {
        self.interactions.clicks.push(ClickEvent {
            object,
            player_id,
            kind: if entered {
                ClickKind::HoverEnter
            } else {
                ClickKind::HoverLeave
            },
        });
    }

    pub(crate) fn request_kick(&mut self, player_id: i64, message: String) {
        self.interactions.kicks.push((player_id, message));
    }

    pub fn take_kick_requests(&mut self) -> Vec<(i64, String)> {
        std::mem::take(&mut self.interactions.kicks)
    }

    pub fn note_player_joined(&mut self, player_id: i64) {
        self.interactions.joined.insert(player_id);
        self.interactions.players.push(PlayerEvent {
            player_id,
            joined: true,
            joining: false,
        });
    }

    pub fn note_player_joining(&mut self, player_id: i64) {
        self.interactions.players.push(PlayerEvent {
            player_id,
            joined: true,
            joining: true,
        });
    }

    pub fn note_player_leaving(&mut self, player_id: i64) {
        self.interactions.joined.remove(&player_id);
        self.interactions.players.push(PlayerEvent {
            player_id,
            joined: false,
            joining: false,
        });
    }

    pub fn has_joined(&self, player_id: i64) -> bool {
        self.interactions.joined.contains(&player_id)
    }

    pub fn joined_players(&self) -> Vec<i64> {
        self.interactions.joined.iter().copied().collect()
    }

    pub fn restore_joined(&mut self, players: &[i64]) {
        self.interactions.joined = players.iter().copied().collect();
    }

    pub fn player_events(&self) -> &EventLog<PlayerEvent> {
        &self.interactions.players
    }

    pub fn click_events(&self) -> &EventLog<ClickEvent> {
        &self.interactions.clicks
    }

    pub fn prompt_key(
        &mut self,
        event: InputEvent,
        player: i64,
        now: f64,
    ) -> Vec<(InstanceId, i64, bool)> {
        if event.input_type != 8 || !matches!(event.state, 0 | 2) {
            return Vec::new();
        }
        let mut changed = Vec::new();
        for prompt in self.shown_prompts() {
            let matches_key = self
                .object(prompt)
                .and_then(|object| object.proximity_prompt())
                .is_some_and(|component| component.keyboard_key_code == event.key_code);
            if !matches_key {
                continue;
            }
            if event.state == 0 {
                if self.begin_prompt_hold(prompt, player, now) {
                    changed.push((prompt, player, true));
                }
            } else if let Some(held_by) = self.end_prompt_hold(prompt) {
                changed.push((prompt, held_by, false));
            }
        }
        changed
    }
}
