use std::collections::{BTreeMap, BTreeSet};

use glam::Vec3;

use crate::datamodel::RuntimeContext;
use crate::instance::object::{ComponentKind, ProximityPrompt};
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::model::World;
use crate::world::query::WorldQueryFilter;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PromptEvent {
    Shown {
        prompt: InstanceId,
        player: i64,
        input_type: u32,
    },
    Hidden {
        prompt: InstanceId,
    },
    HoldBegan {
        prompt: InstanceId,
        player: i64,
    },
    Triggered {
        prompt: InstanceId,
        player: i64,
    },
    HoldEnded {
        prompt: InstanceId,
        player: i64,
    },
}

const HOLD_SLACK: f32 = 1.12;

#[derive(Debug, Default)]
pub(crate) struct Prompts {
    shown: BTreeSet<InstanceId>,
    holds: BTreeMap<InstanceId, (i64, f64)>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct PromptsSnapshot {
    shown: Vec<InstanceId>,
    holds: Vec<(InstanceId, i64, f64)>,
}

impl World {
    pub fn prompt_eye(&self, player: i64) -> Option<Vec3> {
        self.player_body_position(player).or_else(|| {
            (self.local_player_id() == Some(player))
                .then(|| self.current_camera())
                .flatten()
                .and_then(|id| {
                    self.instances()
                        .component::<crate::instance::CameraComponent>(id)
                })
                .map(|camera| camera.position)
        })
    }

    pub fn step_proximity_prompts(&mut self, now: f64) -> Vec<PromptEvent> {
        let mut characters: Vec<(i64, Vec3)> = self
            .player_bodies()
            .into_iter()
            .filter_map(|(player, body)| Some((player, self.object_position(body)?)))
            .collect();
        if let Some(me) = self.local_player_id()
            && !characters.iter().any(|(player, _)| *player == me)
            && let Some(eye) = self.prompt_eye(me)
        {
            characters.push((me, eye));
        }

        let ids = self.instances().builtin_ids(ComponentKind::ProximityPrompt);
        let mut ranked: Vec<(InstanceId, i64, f32, bool)> = Vec::new();
        for &id in ids.iter() {
            let Some(prompt) = self.working_prompt(id) else {
                continue;
            };
            let Some(position) = self.object_position(id) else {
                continue;
            };
            let range = prompt.max_activation_distance.max(0.0);
            let nearest = characters
                .iter()
                .filter_map(|(player, eye)| {
                    let distance = eye.distance(position);
                    let reached = distance <= range
                        && (!prompt.requires_line_of_sight
                            || self.prompt_has_line_of_sight(*player, *eye, position, id));
                    reached.then_some((*player, distance))
                })
                .min_by(|left, right| left.1.total_cmp(&right.1));
            if let Some((player, distance)) = nearest {
                ranked.push((id, player, distance, prompt.exclusivity == 2));
            }
        }
        ranked.sort_by(|left, right| left.2.total_cmp(&right.2));
        let mut budget = self.max_prompts_visible();
        let mut visible: BTreeMap<InstanceId, i64> = BTreeMap::new();
        for (id, player, _, always) in ranked {
            if always || budget > 0 {
                if !always {
                    budget -= 1;
                }
                visible.insert(id, player);
            }
        }

        let input_type = self.input().last_input_type();
        let mut events = Vec::new();
        let hidden: Vec<InstanceId> = self
            .prompts
            .shown
            .iter()
            .copied()
            .filter(|id| !visible.contains_key(id))
            .collect();
        for id in hidden {
            self.prompts.shown.remove(&id);
            if let Some((player, _)) = self.prompts.holds.remove(&id) {
                events.push(PromptEvent::HoldEnded { prompt: id, player });
            }
            events.push(PromptEvent::Hidden { prompt: id });
        }
        for (&id, &player) in &visible {
            if self.prompts.shown.insert(id) {
                events.push(PromptEvent::Shown {
                    prompt: id,
                    player,
                    input_type,
                });
            }
        }
        for (id, (player, since)) in self.prompts.holds.clone() {
            let lasted = self
                .working_prompt(id)
                .map(|prompt| f64::from(prompt.hold_duration.max(0.0)))
                .filter(|_| self.within_prompt_reach(id, player, HOLD_SLACK));
            let event = match lasted {
                None => PromptEvent::HoldEnded { prompt: id, player },
                Some(duration) if now - since >= duration => {
                    PromptEvent::Triggered { prompt: id, player }
                }
                Some(_) => continue,
            };
            self.prompts.holds.remove(&id);
            events.push(event);
        }
        for event in &events {
            self.note_prompt_event(*event);
        }
        events
    }

    fn prompt_has_line_of_sight(
        &self,
        player: i64,
        eye: Vec3,
        target: Vec3,
        owner: InstanceId,
    ) -> bool {
        let filter = WorldQueryFilter {
            filter_descendants: std::iter::once(owner)
                .chain(self.player_body(player))
                .collect(),
            respect_can_collide: true,
            ..WorldQueryFilter::default()
        };
        let from = eye + Vec3::Y * 1.5;
        let delta = target - from;
        self.raycast(from, delta, &filter).is_none()
    }

    fn working_prompt(&self, id: InstanceId) -> Option<&ProximityPrompt> {
        self.world_object(id)?
            .proximity_prompt()
            .filter(|prompt| prompt.enabled)
    }

    fn max_prompts_visible(&self) -> usize {
        self.data_model
            .get_service(ClassId::Prompts)
            .and_then(|id| self.node(id))
            .and_then(|node| match &node.component {
                InstanceComponent::Prompts(service) => Some(if service.enabled {
                    service.max_prompts_visible
                } else {
                    0
                }),
                _ => None,
            })
            .unwrap_or(4)
    }

    pub fn begin_prompt_hold(&mut self, id: InstanceId, player: i64, now: f64) -> bool {
        if !self.prompts.shown.contains(&id)
            || self.working_prompt(id).is_none()
            || self.prompt_holder(id) == Some(player)
        {
            return false;
        }
        self.hold_prompt(id, player, now);
        if self.data_model.context() == RuntimeContext::Client {
            self.prompt_requests.push((id, true));
        }
        true
    }

    pub fn end_prompt_hold(&mut self, id: InstanceId) -> Option<i64> {
        let (player, _) = self.prompts.holds.remove(&id)?;
        if self.data_model.context() == RuntimeContext::Client {
            self.prompt_requests.push((id, false));
        }
        self.note_prompt_event(PromptEvent::HoldEnded { prompt: id, player });
        Some(player)
    }

    pub fn prompt_holder(&self, id: InstanceId) -> Option<i64> {
        self.prompt_hold(id).map(|(player, _)| player)
    }

    pub(crate) fn prompt_hold(&self, id: InstanceId) -> Option<(i64, f64)> {
        self.prompts.holds.get(&id).copied()
    }

    pub fn take_prompt_requests(&mut self) -> Vec<(InstanceId, bool)> {
        std::mem::take(&mut self.prompt_requests)
    }

    pub fn request_prompt_hold(&mut self, id: InstanceId, player: i64, now: f64) -> bool {
        if self.working_prompt(id).is_none() || !self.within_prompt_reach(id, player, HOLD_SLACK) {
            return false;
        }
        self.hold_prompt(id, player, now);
        true
    }

    fn hold_prompt(&mut self, id: InstanceId, player: i64, now: f64) {
        self.prompts.holds.insert(id, (player, now));
        self.note_prompt_event(PromptEvent::HoldBegan { prompt: id, player });
    }

    fn within_prompt_reach(&self, id: InstanceId, player: i64, slack: f32) -> bool {
        let (Some(prompt), Some(position), Some(eye)) = (
            self.working_prompt(id),
            self.object_position(id),
            self.prompt_eye(player),
        ) else {
            return false;
        };
        eye.distance(position) <= prompt.max_activation_distance.max(0.0) + slack
            && (!prompt.requires_line_of_sight
                || self.prompt_has_line_of_sight(player, eye, position, id))
    }

    pub fn shown_prompts(&self) -> Vec<InstanceId> {
        self.prompts.shown.iter().copied().collect()
    }

    pub(crate) fn capture_prompts(&self) -> PromptsSnapshot {
        PromptsSnapshot {
            shown: self.shown_prompts(),
            holds: self
                .prompts
                .holds
                .iter()
                .map(|(id, (player, since))| (*id, *player, *since))
                .collect(),
        }
    }

    pub(crate) fn restore_prompts(&mut self, snapshot: PromptsSnapshot) {
        self.prompts = Prompts {
            shown: snapshot.shown.into_iter().collect(),
            holds: snapshot
                .holds
                .into_iter()
                .map(|(id, player, since)| (id, (player, since)))
                .collect(),
        };
    }
}
