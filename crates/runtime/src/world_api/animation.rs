use super::{Animation, Class, Handle, Object, WorldEdit, WorldError, WorldRead};
use crate::animation::player::{AnimationEvent, AnimationTarget, GraphId, Track, TrackId};
use crate::instance::{ClassId, InstanceComponent};
use crate::reflection::Variant;
use crate::world::{ChatMessage, EmoteRequest, Notice, World};

fn animation_error(error: crate::animation::player::AnimationError) -> WorldError {
    WorldError::Refused {
        operation: "animate",
        reason: error.to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnimationPriority {
    Idle,
    Movement,
    Action,
    Action2,
    Action3,
    Action4,
    Core,
}

impl AnimationPriority {
    pub fn value(self) -> u32 {
        match self {
            Self::Idle => 0,
            Self::Movement => 1,
            Self::Action => 2,
            Self::Action2 => 3,
            Self::Action3 => 4,
            Self::Action4 => 5,
            Self::Core => 1000,
        }
    }

    pub fn from_value(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::Idle,
            1 => Self::Movement,
            2 => Self::Action,
            3 => Self::Action2,
            4 => Self::Action3,
            5 => Self::Action4,
            1000 => Self::Core,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Movement => "Movement",
            Self::Action => "Action",
            Self::Action2 => "Action2",
            Self::Action3 => "Action3",
            Self::Action4 => "Action4",
            Self::Core => "Core",
        }
    }
}

#[derive(Clone, Copy)]
pub struct TrackRef<'w> {
    world: &'w World,
    id: TrackId,
    track: &'w Track,
}

impl<'w> TrackRef<'w> {
    #[inline]
    #[doc(hidden)]
    pub fn of(world: &'w World, id: TrackId) -> Result<Self, WorldError> {
        let track = world.animations().track(id).ok_or_else(track_gone)?;
        Ok(Self { world, id, track })
    }

    pub fn id(&self) -> TrackId {
        self.id
    }

    pub fn track(&self) -> &'w Track {
        self.track
    }

    #[inline]
    pub fn name(&self) -> String {
        self.track.name().to_owned()
    }

    #[inline]
    pub fn time_position(&self) -> f32 {
        self.track.time_position()
    }

    #[inline]
    pub fn looped(&self) -> bool {
        self.world.track_looped(self.track)
    }

    #[inline]
    pub fn priority(&self) -> AnimationPriority {
        AnimationPriority::from_value(self.world.track_priority(self.track))
            .unwrap_or(AnimationPriority::Core)
    }

    pub fn length(&self) -> f32 {
        self.world.track_length(self.track)
    }
}

#[cold]
fn track_gone() -> WorldError {
    animation_error(crate::animation::player::AnimationError::Gone)
}

pub struct TrackMut<'w> {
    world: &'w mut World,
    id: TrackId,
}

impl<'w> TrackMut<'w> {
    #[inline]
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, id: TrackId) -> Self {
        Self { world, id }
    }

    #[inline]
    fn edit(&mut self, change: impl FnOnce(&mut Track)) -> Result<(), WorldError> {
        let track = self
            .world
            .animations_mut()
            .track_mut(self.id)
            .ok_or_else(track_gone)?;
        change(track);
        Ok(())
    }

    pub fn get(&self) -> Result<TrackRef<'_>, WorldError> {
        TrackRef::of(self.world, self.id)
    }
}

#[asterune_macros::api(class = "AnimationTrack", family = "animation.track", read = TrackRef)]
impl TrackMut<'_> {
    /// What the track is called (the animation's name, until set).
    #[api(property = "Name", get = name)]
    #[inline]
    pub fn set_name(&mut self, name: String) -> Result<(), WorldError> {
        self.edit(|track| track.name = name)
    }

    /// Seconds into the animation (at least 0): where it plays from next.
    #[api(property = "TimePosition", get = time_position)]
    #[inline]
    pub fn set_time_position(&mut self, time_position: f32) -> Result<(), WorldError> {
        self.edit(|track| track.time_position = time_position.max(0.0))
    }

    /// Whether it loops, whatever the animation says.
    #[api(property = "Looped", get = looped)]
    #[inline]
    pub fn set_looped(&mut self, looped: bool) -> Result<(), WorldError> {
        self.edit(|track| track.looped_override = Some(looped))
    }

    /// How much it counts against other tracks, whatever the animation says.
    #[api(property = "Priority", get = priority, ty = "EnumItem")]
    #[inline]
    pub fn set_priority(&mut self, priority: AnimationPriority) -> Result<(), WorldError> {
        self.edit(|track| track.priority_override = Some(priority.value()))
    }
}

fn since<T: Clone>(log: &crate::world::EventLog<T>, cursor: u64) -> (Vec<T>, u64) {
    (log.since(cursor).cloned().collect(), log.end())
}

fn attribute<'w>(world: &'w World, handle: Handle<impl Class>, name: &str) -> Option<&'w Variant> {
    let id = super::handle::resolve(world, handle).ok()?;
    world.instances().attribute(id, name)
}

macro_rules! animation_reads {
    () => {
        pub fn track(&self, id: TrackId) -> Option<&Track> {
            self.world.animations().track(id)
        }

        pub fn graph_parameter(&self, id: GraphId, name: &str) -> Option<f32> {
            let runtime = self.world.animations().graph(id)?.runtime();
            runtime.kind(name)?;
            runtime.get(name)
        }

        pub fn graph_target(&self, id: GraphId) -> Option<AnimationTarget> {
            self.world
                .animations()
                .graph(id)
                .map(|graph| graph.target())
        }

        pub fn graph_state(&self, id: GraphId, layer: &str) -> Option<&str> {
            let runtime = self.world.animations().graph(id)?.runtime();
            runtime.state(runtime.layer_index(layer)?)
        }

        pub fn graph_progress(&self, id: GraphId, layer: &str) -> Option<f32> {
            let runtime = self.world.animations().graph(id)?.runtime();
            runtime.progress(runtime.layer_index(layer)?)
        }

        pub fn animated_elsewhere(&self, object: Handle<Object>) -> bool {
            self.world.sends_any_animation()
                && super::handle::resolve(self.world, object)
                    .is_ok_and(|id| self.world.animated_elsewhere(id))
        }

        pub fn animation_events_since(&self, cursor: u64) -> (Vec<AnimationEvent>, u64) {
            since(self.world.animations().events(), cursor)
        }

        pub fn chat_since(&self, cursor: u64) -> (Vec<ChatMessage>, u64) {
            since(self.world.chat_messages(), cursor)
        }

        pub fn notices_since(&self, cursor: u64) -> (Vec<Notice>, u64) {
            since(self.world.notices(), cursor)
        }

        pub fn emote_requests_since(&self, cursor: u64) -> (Vec<EmoteRequest>, u64) {
            since(self.world.emote_requests(), cursor)
        }

        pub fn object_scale(&self, object: Handle<Object>) -> Option<f32> {
            let id = super::handle::resolve(self.world, object).ok()?;
            self.world.object(id).map(|object| object.scale)
        }

        pub fn attribute_string<T: Class>(&self, handle: Handle<T>, name: &str) -> Option<&str> {
            match attribute(self.world, handle, name)? {
                Variant::String(text) => Some(text),
                _ => None,
            }
        }

        pub fn attribute_number<T: Class>(&self, handle: Handle<T>, name: &str) -> Option<f64> {
            match attribute(self.world, handle, name)? {
                Variant::Float(number) => Some(*number),
                Variant::Int(number) => Some(*number as f64),
                _ => None,
            }
        }

        pub fn attribute_bool<T: Class>(&self, handle: Handle<T>, name: &str) -> Option<bool> {
            match attribute(self.world, handle, name)? {
                Variant::Bool(value) => Some(*value),
                _ => None,
            }
        }

        pub fn animation_id(&self, animation: Handle<Animation>) -> Option<&str> {
            let id = super::handle::resolve(self.world, animation).ok()?;
            match &self.world.node(id)?.component {
                InstanceComponent::Animation(animation) => Some(&animation.animation_id),
                _ => None,
            }
        }

        pub fn class_of<T: Class>(&self, handle: Handle<T>) -> Option<ClassId> {
            let id = super::handle::resolve(self.world, handle).ok()?;
            self.world.node(id).map(|node| node.class)
        }
    };
}

impl WorldRead<'_> {
    animation_reads!();
}

impl WorldEdit<'_> {
    pub fn track_mut(&mut self, id: TrackId) -> Result<TrackMut<'_>, WorldError> {
        TrackRef::of(self.world, id)?;
        Ok(TrackMut::unchecked(self.world, id))
    }

    animation_reads!();

    pub fn create_detached<T: Class>(&mut self) -> Result<Handle<T>, WorldError> {
        let class = ClassId::from_name(T::NAME).ok_or(WorldError::Refused {
            operation: "create",
            reason: format!("{} is an abstract class", T::NAME),
        })?;
        let id = self
            .world
            .create_instance(class)
            .ok_or(WorldError::Refused {
                operation: "create",
                reason: format!("a {} cannot be created", T::NAME),
            })?;
        Ok(Handle::new(self.id(), id))
    }

    pub fn set_animation_id(
        &mut self,
        animation: Handle<Animation>,
        asset: &str,
    ) -> Result<(), WorldError> {
        let id = super::handle::resolve(self.world, animation)?;
        let Some(InstanceComponent::Animation(component)) =
            self.world.node_mut(id).map(|node| &mut node.component)
        else {
            return Err(WorldError::Gone {
                class: "Animation",
                id,
            });
        };
        component.animation_id = asset.to_owned();
        self.world.instances_mut().notify_changed(id, "AnimationId");
        Ok(())
    }

    pub fn load_track(
        &mut self,
        target: AnimationTarget,
        animation: Handle<Animation>,
    ) -> Result<TrackId, WorldError> {
        let id = super::handle::resolve(self.world, animation)?;
        self.world.load_track(target, id).map_err(animation_error)
    }

    pub fn play_track(
        &mut self,
        id: TrackId,
        fade: f32,
        weight: f32,
        speed: f32,
    ) -> Result<(), WorldError> {
        self.world
            .play_track(id, fade, weight, speed)
            .map_err(animation_error)
    }

    pub fn stop_track(&mut self, id: TrackId, fade: f32) -> Result<(), WorldError> {
        self.world.stop_track(id, fade).map_err(animation_error)
    }

    pub fn adjust_track_speed(&mut self, id: TrackId, speed: f32) -> Result<(), WorldError> {
        let track = self
            .world
            .animations_mut()
            .track_mut(id)
            .ok_or_else(|| animation_error(crate::animation::player::AnimationError::Gone))?;
        if speed.is_finite() {
            track.speed = speed;
        }
        Ok(())
    }

    pub fn adjust_track_weight(
        &mut self,
        id: TrackId,
        weight: f32,
        fade: f32,
    ) -> Result<(), WorldError> {
        self.world
            .adjust_track_weight(id, weight, fade)
            .map_err(animation_error)
    }

    pub fn load_graph(
        &mut self,
        target: AnimationTarget,
        graph: Handle<super::AnimationGraph>,
    ) -> Result<GraphId, WorldError> {
        let id = super::handle::resolve(self.world, graph)?;
        self.world.load_graph(target, id).map_err(animation_error)
    }

    fn graph_runtime(
        &mut self,
        id: GraphId,
    ) -> Result<&mut crate::animation::GraphRuntime, WorldError> {
        self.world
            .animations_mut()
            .graph_mut(id)
            .map(|graph| graph.runtime_mut())
            .ok_or_else(|| animation_error(crate::animation::player::AnimationError::Gone))
    }

    pub fn set_graph_parameter(
        &mut self,
        id: GraphId,
        name: &str,
        value: f32,
    ) -> Result<(), WorldError> {
        self.graph_runtime(id)?
            .set(name, value)
            .map_err(|reason| WorldError::Refused {
                operation: "animate",
                reason,
            })
    }

    pub fn fire_graph_trigger(&mut self, id: GraphId, name: &str) -> Result<(), WorldError> {
        self.graph_runtime(id)?
            .fire(name)
            .map_err(|reason| WorldError::Refused {
                operation: "animate",
                reason,
            })
    }

    pub fn destroy_graph(&mut self, id: GraphId) {
        self.world.destroy_graph(id);
    }

    pub fn release_track(&mut self, id: TrackId) {
        self.world.release_track(id);
    }

    pub fn destroy_track(&mut self, id: TrackId) {
        self.world.destroy_track(id);
    }

    pub fn play_emote(&mut self, player_id: i64, emote: &str) {
        self.world.request_emote(player_id, emote);
    }

    pub fn chat(&mut self, message: &str) -> Result<(), crate::world_api::WorldError> {
        self.world.request_chat(&crate::world::chat_text(message))
    }

    pub fn notify(&mut self, notice: Notice) {
        self.world.notify(notice);
    }
}
