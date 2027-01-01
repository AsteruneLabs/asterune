use std::ops::{Deref, DerefMut};

use super::params::{Access, Context, SystemParam};
use crate::world_api::WorldRead;

pub struct Local<'s, T: Default + Send + Sync + 'static> {
    value: &'s mut T,
}

impl<T: Default + Send + Sync + 'static> Deref for Local<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value
    }
}

impl<T: Default + Send + Sync + 'static> DerefMut for Local<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.value
    }
}

unsafe impl<T: Default + Send + Sync + 'static> SystemParam for Local<'_, T> {
    type Item<'c> = Local<'c, T>;
    type State = T;

    fn init() -> T {
        T::default()
    }

    fn access() -> Access {
        Access::Nothing
    }

    unsafe fn fetch<'c>(_: &'c Context<'_>, state: &'c mut T) -> Local<'c, T> {
        Local { value: state }
    }
}

pub trait WorldEvent: Clone + Send + Sync + 'static {
    fn since(scene: &WorldRead<'_>, cursor: u64) -> (Vec<Self>, u64);
}

pub struct Events<'s, T: WorldEvent> {
    events: &'s [T],
}

pub struct EventCursor<T> {
    cursor: u64,
    read: Vec<T>,
}

impl<'s, T: WorldEvent> Events<'s, T> {
    pub fn iter(&self) -> std::slice::Iter<'s, T> {
        self.events.iter()
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn as_slice(&self) -> &'s [T] {
        self.events
    }
}

impl<'s, T: WorldEvent> IntoIterator for &Events<'s, T> {
    type Item = &'s T;
    type IntoIter = std::slice::Iter<'s, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.events.iter()
    }
}

unsafe impl<T: WorldEvent> SystemParam for Events<'_, T> {
    type Item<'c> = Events<'c, T>;
    type State = EventCursor<T>;

    fn init() -> EventCursor<T> {
        EventCursor {
            cursor: 0,
            read: Vec::new(),
        }
    }

    fn access() -> Access {
        Access::Nothing
    }

    fn prepare(scene: &WorldRead<'_>, state: &mut EventCursor<T>) {
        let (read, cursor) = T::since(scene, state.cursor);
        state.read = read;
        state.cursor = cursor;
    }

    unsafe fn fetch<'c>(_: &'c Context<'_>, state: &'c mut EventCursor<T>) -> Events<'c, T> {
        Events {
            events: &state.read,
        }
    }
}

macro_rules! world_events {
    ($($event:ty => $read:ident,)*) => {
        $(
            impl WorldEvent for $event {
                fn since(scene: &WorldRead<'_>, cursor: u64) -> (Vec<Self>, u64) {
                    scene.$read(cursor)
                }
            }
        )*
    };
}

world_events! {
    crate::world_api::PlayerEvent => player_events_since,
    crate::world_api::PartTouch => touch_events_since,
    crate::world_api::PromptEvent => prompt_events_since,
    crate::world_api::ClickEvent => click_events_since,
    crate::world_api::TriggerEvent => trigger_events_since,
    crate::world::BreakEvent => break_events_since,
    crate::world_api::ChatMessage => chat_since,
    crate::world_api::Notice => notices_since,
    crate::world_api::EmoteRequest => emote_requests_since,
    crate::world_api::ExplosionHit => explosion_hits_since,
    crate::world_api::Bubble => bubbles_since,
    crate::world_api::GuiInputEvent => gui_input_since,
    crate::input::InputRecord => input_records_since,
    crate::world_api::InstanceEvent => instance_events_since,
    crate::world_api::Departure => place_departures_since,
    crate::world_api::DataStoreResult => data_store_results_since,
    crate::world_api::RemoteEventReceived => remote_events_since,
    crate::world_api::BindableFired => bindable_fires_since,
    crate::world_api::InvocationReceived => invocations_since,
    crate::world_api::InvocationResult => invocation_results_since,
    crate::world_api::HttpResult => http_results_since,
    crate::world::HttpStreamEvent => http_stream_events_since,
    crate::world::WebSocketEvent => web_socket_events_since,
    crate::world_api::SoundEvent => sound_events_since,
    crate::vr::VrEvent => vr_events_since,
    crate::world_api::AnimationEvent => animation_events_since,
    crate::world::tweens::TweenEvent => tween_events_since,
    crate::world::content::ContentPreloaded => content_events_since,
    crate::world::terrain_jobs::TerrainJobEvent => terrain_job_events_since,
    crate::world::UiEvent => ui_events_since,
    crate::world::player_notices::PlayerNotice => player_notices_since,
    crate::world::RemoteRejection => remote_rejections_since,
}

world_events! {
    crate::world::paths::PathEvent => path_events_since,
}
