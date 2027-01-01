use std::collections::HashMap;

use crate::instance::{InstanceComponent, InstanceId};
use crate::world::model::World;
use crate::world::player_notices::PlayerNoticeKind;
use crate::world::{Aabb, collision_bounds_of};

pub(crate) enum AnimationSenders {
    Client(Option<InstanceId>),
    Server(std::collections::HashSet<InstanceId>),
    Alone,
}

impl AnimationSenders {
    pub(crate) fn sends(&self, target: InstanceId) -> bool {
        match self {
            Self::Client(controlled) => *controlled == Some(target),
            Self::Server(controlled) => !controlled.contains(&target),
            Self::Alone => false,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct ControlSeen {
    controlled: HashMap<i64, Option<InstanceId>>,
    pending: HashMap<i64, (Option<InstanceId>, Option<InstanceId>)>,
    viewed: HashMap<i64, Option<InstanceId>>,
    contexts: Vec<String>,
}

impl World {
    fn player_component(&self, player: i64) -> Option<&crate::instance::PlayerComponent> {
        let id = self.data_model.player_instance(player)?;
        match &self.node(id)?.component {
            InstanceComponent::Player(component) => Some(component),
            _ => None,
        }
    }

    fn edit_player_component(
        &mut self,
        player: i64,
        name: &'static str,
        edit: impl FnOnce(&mut crate::instance::PlayerComponent),
    ) {
        let Some(id) = self.data_model.player_instance(player) else {
            return;
        };
        if let Some(InstanceComponent::Player(component)) =
            self.node_mut(id).map(|node| &mut node.component)
        {
            edit(component);
            self.instances_mut().notify_changed(id, name);
            self.interest_changed();
        }
    }

    pub fn controlled_by(&self, player: i64) -> Option<InstanceId> {
        self.player_component(player)?
            .controlled
            .filter(|id| self.node(*id).is_some())
    }

    pub fn viewed_by(&self, player: i64) -> Option<InstanceId> {
        self.player_component(player)?
            .viewed
            .filter(|id| self.node(*id).is_some())
    }

    pub fn sends_animation(&self, target: InstanceId) -> bool {
        self.animation_senders().sends(target)
    }

    pub(crate) fn animation_senders(&self) -> AnimationSenders {
        if self.networked {
            AnimationSenders::Client(
                self.local_player
                    .and_then(|player| self.controlled_by(player)),
            )
        } else if self.serving {
            AnimationSenders::Server(
                self.data_model
                    .player_instances()
                    .filter_map(|(player, _)| self.controlled_by(player))
                    .collect(),
            )
        } else {
            AnimationSenders::Alone
        }
    }

    pub(crate) fn sends_any_animation(&self) -> bool {
        self.networked || self.serving
    }

    pub fn animated_elsewhere(&self, target: InstanceId) -> bool {
        if self.networked {
            let mine = self
                .local_player
                .is_some_and(|player| self.controlled_by(player) == Some(target));
            !mine && (self.controller_of(target).is_some() || self.animations.follows(target))
        } else if self.serving {
            self.controller_of(target).is_some()
        } else {
            false
        }
    }

    pub fn controller_of(&self, object: InstanceId) -> Option<i64> {
        self.data_model
            .player_instances()
            .map(|(player, _)| player)
            .find(|player| self.controlled_by(*player) == Some(object))
    }

    pub fn control(&mut self, player: i64, object: Option<InstanceId>) -> Result<(), String> {
        if self.networked {
            return Err("control is the server's to change".into());
        }
        if self.data_model.player_instance(player).is_none() {
            return Err("the player has left".into());
        }
        if let Some(object) = object {
            let Some(node) = self.node(object) else {
                return Err("that Object is gone".into());
            };
            if !matches!(node.component, InstanceComponent::Object(_)) {
                return Err("a player controls an Object".into());
            }
            if let Some(other) = self.controller_of(object).filter(|other| *other != player) {
                let name = self
                    .data_model
                    .player_instance(other)
                    .and_then(|id| self.node(id))
                    .map_or_else(|| other.to_string(), |node| node.name.clone());
                return Err(format!("{name} controls it"));
            }
        }
        let before = self.controlled_by(player);
        if before == object {
            return Ok(());
        }
        if let Some(before) = before {
            if let Some(component) = self
                .movement_in(before)
                .and_then(|id| self.controller_mut(id))
            {
                component.input.direction = glam::Vec3::ZERO;
                component.input.jump = false;
            }
            if self.is_predicted_movement(before) {
                self.set_predicted_movement(before, false);
            } else {
                self.set_network_ownership_auto(before);
            }
        }
        if let Some(object) = object {
            if self.serving && self.controller(object).is_some() {
                self.set_network_owner(object, None);
                self.set_predicted_movement(object, true);
            } else {
                self.set_network_owner(object, Some(player));
            }
        }
        self.edit_player_component(player, "Controlled", |component| {
            component.controlled = object
        });
        Ok(())
    }

    pub fn view(&mut self, player: i64, object: Option<InstanceId>) -> Result<(), String> {
        if self.networked {
            return Err("viewing is the server's to change".into());
        }
        if object.is_some_and(|object| self.node(object).is_none()) {
            return Err("that instance is gone".into());
        }
        self.edit_player_component(player, "Viewed", |component| component.viewed = object);
        Ok(())
    }

    pub fn set_focus(&mut self, player: i64, focus: Option<InstanceId>) {
        self.edit_player_component(player, "Focus", |component| component.focus = focus);
    }

    pub fn focus_of(&self, player: i64) -> Option<InstanceId> {
        let component = self.player_component(player)?;
        component
            .focus
            .filter(|id| self.node(*id).is_some())
            .or_else(|| self.viewed_by(player))
            .or_else(|| self.controlled_by(player))
    }

    pub fn player_body(&self, player: i64) -> Option<InstanceId> {
        self.controlled_by(player)
            .filter(|id| self.world_object(*id).is_some())
    }

    pub fn player_body_position(&self, player: i64) -> Option<glam::Vec3> {
        self.object_position(self.player_body(player)?)
    }

    pub(crate) fn player_body_bounds(&self, player: i64) -> Option<Aabb> {
        let body = self.player_body(player)?;
        if let Some(moved) = self.movement_box(body) {
            return Some(moved.bounds);
        }
        let pose = self.world_pose(body)?;
        Some(collision_bounds_of(pose, self.object(body)?.size()))
    }

    pub fn player_bodies(&self) -> Vec<(i64, InstanceId)> {
        let mut bodies: Vec<(i64, InstanceId)> = self
            .data_model
            .player_instances()
            .filter_map(|(player, _)| Some((player, self.player_body(player)?)))
            .collect();
        bodies.sort_unstable_by_key(|(player, _)| *player);
        bodies
    }

    pub fn player_of_body(&self, id: InstanceId) -> Option<i64> {
        self.player_bodies()
            .into_iter()
            .find(|(_, body)| *body == id || self.instances().is_descendant_of(id, *body))
            .map(|(player, _)| player)
    }

    pub fn body_child(&self, player: i64, name: &str) -> Option<InstanceId> {
        let body = self.player_body(player)?;
        self.instances().find_first_child(body, name, false)
    }

    pub fn apply_replicated_control(
        &mut self,
        player: i64,
        controlled: Option<InstanceId>,
        viewed: Option<InstanceId>,
    ) {
        if controlled
            .into_iter()
            .chain(viewed)
            .any(|id| self.node(id).is_none())
        {
            self.control_seen
                .pending
                .insert(player, (controlled, viewed));
        } else {
            self.control_seen.pending.remove(&player);
        }
        let controlled = controlled.filter(|id| self.node(*id).is_some());
        let viewed = viewed.filter(|id| self.node(*id).is_some());
        if self
            .player_component(player)
            .is_some_and(|c| c.controlled != controlled)
        {
            self.edit_player_component(player, "Controlled", |component| {
                component.controlled = controlled
            });
        }
        if self
            .player_component(player)
            .is_some_and(|c| c.viewed != viewed)
        {
            self.edit_player_component(player, "Viewed", |component| component.viewed = viewed);
        }
    }

    pub fn settle_control(&mut self) {
        for (player, (controlled, viewed)) in std::mem::take(&mut self.control_seen.pending) {
            if self.player_component(player).is_some() {
                self.apply_replicated_control(player, controlled, viewed);
            }
        }
        let players: Vec<(i64, Option<InstanceId>, Option<InstanceId>)> = self
            .data_model
            .player_instances()
            .filter_map(|(player, id)| match &self.node(id)?.component {
                InstanceComponent::Player(component) => {
                    Some((player, component.controlled, component.viewed))
                }
                _ => None,
            })
            .collect();
        for (player, controlled, viewed) in players {
            let controlled_now = controlled.filter(|id| self.node(*id).is_some());
            if controlled_now != controlled {
                self.edit_player_component(player, "Controlled", |component| {
                    component.controlled = None
                });
            }
            let viewed_now = viewed.filter(|id| self.node(*id).is_some());
            if viewed_now != viewed {
                self.edit_player_component(player, "Viewed", |component| component.viewed = None);
            }
            if self
                .control_seen
                .controlled
                .get(&player)
                .copied()
                .unwrap_or_default()
                != controlled_now
            {
                self.control_seen.controlled.insert(player, controlled_now);
                self.note_player(
                    player,
                    PlayerNoticeKind::ControlChanged {
                        object: controlled_now,
                    },
                );
                if Some(player) == self.local_player_id() {
                    let intent = self.control_intent;
                    if let Some(component) = self
                        .controlled_movement()
                        .and_then(|id| self.controller_mut(id))
                    {
                        component.input.direction = intent.direction;
                        component.input.camera_relative = intent.camera_relative;
                        component.input.jump = intent.jump;
                    }
                }
            }
            if self
                .control_seen
                .viewed
                .get(&player)
                .copied()
                .unwrap_or_default()
                != viewed_now
            {
                self.control_seen.viewed.insert(player, viewed_now);
                self.note_player(player, PlayerNoticeKind::ViewChanged { object: viewed_now });
            }
        }
        let wanted: Vec<String> = self
            .local_player_id()
            .and_then(|player| self.controlled_by(player))
            .and_then(|object| self.node(object))
            .and_then(|node| match &node.component {
                InstanceComponent::Object(object) => {
                    object.controllable().map(|c| c.contexts.clone())
                }
                _ => None,
            })
            .unwrap_or_default();
        if wanted != self.control_seen.contexts {
            for gone in std::mem::take(&mut self.control_seen.contexts) {
                self.remove_input_context(&gone);
            }
            for name in &wanted {
                self.add_input_context(name);
            }
            self.control_seen.contexts = wanted;
        }
    }
}
