use super::{Contact, Handle, Object, SceneId, WorldRead};
pub use crate::world::{ClickEvent, ClickKind, PartTouch, PlayerEvent, PromptEvent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TriggerEvent {
    pub trigger: Handle<Object>,
    pub object: Handle<Object>,
    pub entered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchSide {
    pub part: Handle<Object>,
    pub other: Handle<Object>,
    pub contact: Contact,
    pub began: bool,
}

impl TouchSide {
    pub fn of(touch: &PartTouch, scene: SceneId) -> [TouchSide; 2] {
        let side = |contact: crate::physics::ContactGeometry| TouchSide {
            part: Handle::new(scene, contact.object0),
            other: Handle::new(scene, contact.object1),
            contact: Contact {
                collider: Handle::new(scene, contact.object0),
                other: Handle::new(scene, contact.object1),
                position: contact.position,
                normal: contact.normal,
                impulse: contact.impulse,
            },
            began: touch.began,
        };
        let contact = touch.contact;
        [
            side(contact.seen_from(contact.object0)),
            side(contact.seen_from(contact.object1)),
        ]
    }
}

impl WorldRead<'_> {
    pub fn player_events_since(&self, cursor: u64) -> (Vec<PlayerEvent>, u64) {
        let log = self.world.player_events();
        (log.since(cursor).copied().collect(), log.end())
    }

    pub fn touch_events_since(&self, cursor: u64) -> (Vec<PartTouch>, u64) {
        let log = self.world.touch_events();
        let touches = log
            .since(cursor)
            .copied()
            .filter(|touch| {
                [touch.contact.object0, touch.contact.object1]
                    .into_iter()
                    .all(|id| {
                        self.world
                            .object(id)
                            .and_then(|object| object.collider.as_ref())
                            .is_none_or(|collider| collider.can_touch)
                    })
            })
            .collect();
        (touches, log.end())
    }

    pub fn prompt_events_since(&self, cursor: u64) -> (Vec<PromptEvent>, u64) {
        let log = self.world.prompt_events();
        (log.since(cursor).copied().collect(), log.end())
    }

    pub fn break_events_since(&self, cursor: u64) -> (Vec<crate::world::BreakEvent>, u64) {
        let log = self.world.break_events();
        (log.since(cursor).copied().collect(), log.end())
    }

    pub fn trigger_events_since(&self, cursor: u64) -> (Vec<TriggerEvent>, u64) {
        let log = self.world.trigger_changes();
        let events = log
            .since(cursor)
            .map(|change| TriggerEvent {
                trigger: Handle::new(self.id(), change.trigger),
                object: Handle::new(self.id(), change.object),
                entered: change.entered,
            })
            .collect();
        (events, log.end())
    }

    pub fn click_events_since(&self, cursor: u64) -> (Vec<ClickEvent>, u64) {
        let log = self.world.click_events();
        (log.since(cursor).copied().collect(), log.end())
    }

    pub fn shown_prompts(&self) -> Vec<Handle<Object>> {
        self.world
            .shown_prompts()
            .into_iter()
            .map(|id| Handle::new(self.id(), id))
            .collect()
    }
}
