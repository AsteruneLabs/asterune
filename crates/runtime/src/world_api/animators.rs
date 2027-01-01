use super::{AnimationTarget, GraphId, TrackId, WorldError};
use crate::animation::player::{AnimationEvent, AnimationEventKind, AnimationSource};
use crate::instance::InstanceId;
use crate::world::World;

fn target(
    world: &World,
    id: InstanceId,
    class: &'static str,
) -> Result<AnimationTarget, WorldError> {
    crate::animation::player::animation_target_of(world, id).ok_or(WorldError::Refused {
        operation: "animate",
        reason: format!("needs the {class} to be on or inside a rigged Object"),
    })
}

fn load_error(
    operation: &'static str,
    what: &str,
) -> impl Fn(crate::animation::player::AnimationError) -> WorldError {
    let what = what.to_owned();
    move |_| WorldError::Refused {
        operation,
        reason: format!("expects {what}"),
    }
}

fn playing_tracks(world: &World, target: AnimationTarget) -> Vec<TrackId> {
    world
        .animations()
        .active_tracks()
        .filter(|(_, track)| track.is_playing() && track.target() == target)
        .map(|(id, _)| id)
        .collect()
}

fn playing_graphs(world: &World, target: AnimationTarget) -> Vec<GraphId> {
    world
        .animations()
        .active_graphs()
        .filter(|(_, graph)| graph.is_playing() && graph.target() == target)
        .map(|(id, _)| id)
        .collect()
}

pub fn played_track(event: &AnimationEvent) -> Option<TrackId> {
    match (&event.kind, event.source) {
        (AnimationEventKind::Played, AnimationSource::Track(id)) => Some(id),
        _ => None,
    }
}

impl World {
    #[doc(hidden)]
    pub fn playing_tracks_on(&self, target: AnimationTarget) -> Vec<TrackId> {
        playing_tracks(self, target)
    }

    #[doc(hidden)]
    pub fn playing_graphs_on(&self, target: AnimationTarget) -> Vec<GraphId> {
        playing_graphs(self, target)
    }

    #[doc(hidden)]
    pub fn track_target(&self, id: TrackId) -> Option<AnimationTarget> {
        self.animations().track(id).map(|track| track.target())
    }

    #[doc(hidden)]
    pub fn animator_target(&self, id: InstanceId) -> Option<AnimationTarget> {
        target(self, id, "animator").ok()
    }
}

impl super::ComponentMut<'_, crate::instance::object::Animator> {
    fn animation_target(&mut self) -> Result<AnimationTarget, WorldError> {
        let id = self.id();
        target(self.world_mut(), id, "Animator")
    }

    pub fn load_animation(
        &mut self,
        animation: crate::world_api::Handle<crate::world_api::Animation>,
    ) -> Result<TrackId, WorldError> {
        let target = self.animation_target()?;
        self.world_mut()
            .load_track(target, animation.id())
            .map_err(load_error("LoadAnimation", "Animation"))
    }

    pub fn load_graph(
        &mut self,
        graph: crate::world_api::Handle<crate::world_api::AnimationGraph>,
    ) -> Result<GraphId, WorldError> {
        let target = self.animation_target()?;
        self.world_mut()
            .load_graph(target, graph.id())
            .map_err(load_error("LoadGraph", "an AnimationGraph"))
    }

    pub fn get_playing_animation_tracks(&mut self) -> Result<Vec<TrackId>, WorldError> {
        let target = self.animation_target()?;
        Ok(playing_tracks(self.world_mut(), target))
    }
}
