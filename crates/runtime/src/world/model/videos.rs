use crate::instance::{ClassId, ComponentClass, InstanceComponent, InstanceId};
use crate::video::VideoEvent;
use crate::world::model::{EventLog, World};

fn video_is_shown(world: &World, id: InstanceId) -> bool {
    let mut cursor = world.node(id).and_then(|node| node.parent);
    while let Some(current) = cursor {
        let Some(node) = world.node(current) else {
            return false;
        };
        if matches!(node.class, ClassId::World | ClassId::EngineUI)
            || crate::gui::is_player_ui(world.instances(), current)
        {
            return true;
        }
        cursor = node.parent;
    }
    false
}

impl World {
    pub fn step_videos(&mut self, dt: f32) -> Vec<(InstanceId, VideoEvent)> {
        let ids = self.instances().component_ids(ComponentClass::Gui);
        let mut events = Vec::new();
        for &id in ids.iter() {
            let is_video = self
                .node(id)
                .is_some_and(|node| node.class == ClassId::VideoFrame);
            if !is_video {
                continue;
            }
            let shown = self
                .node(id)
                .and_then(|node| match &node.component {
                    InstanceComponent::GuiObject(gui) => gui.video.as_deref(),
                    _ => None,
                })
                .is_some_and(|video| !video.autoplayed)
                && video_is_shown(self, id);
            let happened = self.instances_mut().edit_video(id, |video| {
                crate::video::step(video, f64::from(dt), shown, crate::video::probe)
            });
            for event in happened.unwrap_or_default() {
                let changed: &[&'static str] = match &event {
                    VideoEvent::Loaded | VideoEvent::LoadFailed(_) => {
                        &["Status", "Duration", "Resolution"]
                    }
                    VideoEvent::Played
                    | VideoEvent::Ended
                    | VideoEvent::Paused
                    | VideoEvent::Stopped => &["Playing"],
                    VideoEvent::DidLoop => &[],
                };
                for property in changed {
                    self.instances_mut().notify_changed(id, *property);
                }
                self.video_events.push((id, event.clone()));
                events.push((id, event));
            }
        }
        events
    }

    pub(crate) fn record_video_event(&mut self, id: InstanceId, event: VideoEvent) {
        self.video_events.push((id, event));
    }

    pub fn video_events(&self) -> &EventLog<(InstanceId, VideoEvent)> {
        &self.video_events
    }
}
