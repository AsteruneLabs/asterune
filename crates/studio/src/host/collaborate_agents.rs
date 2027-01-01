use asterune_platform::time::Instant;

use asterune_collaborate_protocol::perm::{Denied, Permissions, Rules};
use asterune_collaborate_protocol::presence::{Pointer, Pose, PresenceField};
use asterune_collaborate_protocol::{DocKey, Op, RecordId, State};
use asterune_studio_document::document::Captured;
use glam::Vec3;
use serde_json::Value;

use super::StudioHost;
use super::agents::AgentStep;
use super::collaborate_presence::camera_rotation;
use crate::collaborate::agents::agent_number;

fn captured_records(captured: &Captured) -> Vec<RecordId> {
    let mut out: Vec<RecordId> = captured
        .ops
        .iter()
        .flat_map(|op| match op {
            Op::Create { records } => records.iter().map(|record| record.id).collect(),
            Op::Set { id, .. } | Op::Delete { id } | Op::Move { id, .. } => vec![*id],
            _ => Vec::new(),
        })
        .collect();
    out.extend(captured.texts.iter().map(|(id, _)| *id));
    out
}

pub(super) fn check_captured(
    rules: &Rules,
    view: &State,
    captured: &Captured,
) -> Result<(), (Denied, Vec<RecordId>)> {
    let mut state = view.clone();
    let texts = captured.texts.iter().map(|(id, _)| Op::Text {
        doc: DocKey::Script(*id),
        update: None,
    });
    for op in captured.ops.iter().cloned().chain(texts) {
        if let Err(denied) = rules.check(&state, &op) {
            return Err((denied, captured_records(captured)));
        }
        if !matches!(op, Op::Text { .. }) {
            let _ = asterune_collaborate_protocol::op::apply(&mut state, &op);
        }
    }
    Ok(())
}

fn framing(center: Vec3, size: Vec3) -> Pose {
    let distance = (size.length() * 1.5).max(8.0);
    let back = Vec3::new(1.0, 0.8, 1.0).normalize();
    let eye = center + back * distance;
    Pose {
        position: eye.to_array(),
        rotation: camera_rotation(center - eye, Vec3::Y).to_array(),
        fov: 60.0,
    }
}

impl StudioHost {
    fn collaborate_agent(&self) -> Option<(u32, String)> {
        let collaborate = self.collaborate.borrow();
        let live = collaborate.live.as_ref()?;
        if !live.joined {
            return None;
        }
        let name = self.agent_caller()?;
        Some((agent_number(&name), name))
    }

    pub(super) fn collaborate_agent_call(
        &self,
        tool: &str,
        call: impl FnOnce() -> Result<Value, String>,
    ) -> Result<Value, String> {
        let Some((number, name)) = self.collaborate_agent() else {
            return call();
        };
        self.capture_collaborate_edits();
        let rules = {
            let mut collaborate = self.collaborate.borrow_mut();
            let live = collaborate.live.as_mut().expect("live: checked above");
            let activity = vec![PresenceField::Activity(Some(tool.to_owned()))];
            let message = live.agents.seen(number, &name, activity, Instant::now());
            live.say(message);
            live.agents.acting = Some(number);
            live.agents.rules.clone()
        };
        let answer = call();
        let refused = self.capture_collaborate_edits_held(rules.as_ref());
        if refused.is_none() {
            self.capture_json_files();
        }
        if let Some(live) = self.collaborate.borrow_mut().live.as_mut() {
            live.agents.acting = None;
        }
        match refused {
            Some(reason) => Err(format!("Collaborate: {reason}; edit reverted")),
            None => answer,
        }
    }

    pub(super) fn collaborate_agent_step(&self, step: &AgentStep) {
        let Some((number, name)) = self.collaborate_agent_named(&step.agent) else {
            return;
        };
        let mut fields = vec![PresenceField::Activity(Some(match &step.subject {
            Some(subject) => format!("{} · {subject}", step.tool),
            None => step.tool.clone(),
        }))];
        {
            let project = self.project.borrow();
            let document = project.document();
            let arena = document.arena();
            let instances: Vec<u64> = step
                .subjects
                .iter()
                .filter_map(|subject| subject.strip_prefix("instance:")?.parse().ok())
                .filter(|id| arena.get(*id).is_some())
                .collect();
            let records: Vec<RecordId> = instances
                .iter()
                .filter_map(|id| document.collaborate_record_of(*id))
                .collect();
            if !records.is_empty() {
                fields.push(PresenceField::Scene(project.scene_key().map(str::to_owned)));
                fields.push(PresenceField::selection(&records));
                let (mut low, mut high) =
                    (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
                for id in &instances {
                    let bounds = arena.object_bounds(*id).or_else(|| {
                        arena
                            .world_pose(*id)
                            .map(|pose| (pose.position, Vec3::ZERO))
                    });
                    if let Some((center, size)) = bounds {
                        low = low.min(center - size * 0.5);
                        high = high.max(center + size * 0.5);
                    }
                }
                if low.is_finite() && high.is_finite() {
                    let (center, size) = ((low + high) * 0.5, high - low);
                    fields.push(PresenceField::Pointer(Some(Pointer {
                        point: center.to_array(),
                        normal: [0.0, 1.0, 0.0],
                        over: (records.len() == 1).then(|| records[0]),
                    })));
                    fields.push(PresenceField::Camera(Some(framing(center, size))));
                }
            }
        }
        let mut collaborate = self.collaborate.borrow_mut();
        if let Some(live) = collaborate.live.as_mut() {
            let message = live.agents.seen(number, &name, fields, Instant::now());
            live.say(message);
        }
    }

    fn collaborate_agent_named(&self, name: &str) -> Option<(u32, String)> {
        let collaborate = self.collaborate.borrow();
        let live = collaborate.live.as_ref()?;
        live.joined.then(|| (agent_number(name), name.to_owned()))
    }

    pub(super) fn pump_collaborate_agents(&self) {
        if let Some(live) = self.collaborate.borrow_mut().live.as_mut() {
            for message in live.agents.idle(Instant::now()) {
                live.say(message);
            }
        }
    }

    pub(super) fn collaborate_agents_leave(&self) {
        if let Some(live) = self.collaborate.borrow_mut().live.as_mut() {
            for message in live.agents.leave_all() {
                live.say(message);
            }
        }
    }
}
