use anyhow::Result;

use asterune_game_core::Payload;
use asterune_game_core::instance::{ClassId, InstanceId};

use serde_json::{Value, json};

use crate::document::StudioDocument;
use crate::host::{StudioHost, animation, unknown_method};
use crate::i18n::tr;

mod commands;
mod preview;
mod queries;
mod request;
mod session;

#[cfg(test)]
pub(super) use preview::place;
pub(super) use preview::{adjust, pose, refresh_paths, rest};
pub(super) use queries::{sequence_of, state};
pub(super) use session::{Binding, Session};

fn is_class(document: &StudioDocument, id: InstanceId, class: ClassId) -> bool {
    document
        .arena()
        .get(id)
        .is_some_and(|node| node.class == class)
}

impl StudioHost {
    pub(in crate::host) fn synchronize_animation_sessions(&self) {
        let project = self.project.borrow();
        self.animation.settle(project.document());
        self.animgraph
            .borrow_mut()
            .sync_document(project.document());
    }

    pub(in crate::host) fn animation_invoke(
        &self,
        method: &str,
        payload: &Value,
    ) -> Result<Value, String> {
        match method {
            "animation.state" => {
                let project = self.project.borrow();
                Ok(animation::state(project.document(), &self.animation))
            }
            "animation.bind" => {
                let project = self.project.borrow();
                let mut binding = self.animation.binding();
                if let Some(sequence) = payload.uint("sequence") {
                    binding.sequence = match sequence {
                        0 => None,
                        id => Some(
                            animation::sequence_of(project.document(), id)
                                .ok_or_else(|| tr!("animation.labels.expected_animation"))?,
                        ),
                    };
                }
                if let Some(rig) = payload.uint("rig") {
                    binding.rig = match rig {
                        0 => None,
                        id => {
                            if project.document().arena().get(id).is_none() {
                                return Err(tr!("animation.errors.rig_not_found_place"));
                            }
                            Some(id)
                        }
                    };
                }
                if self.animation.posed() {
                    let rest = animation::rest(project.document(), &self.animation);
                    self.push_transforms(rest);
                    self.animation.set_posed(false);
                }
                self.animation.set_binding(binding);
                Ok(animation::state(project.document(), &self.animation))
            }
            "animation.pose" => {
                if self.graph_previewing() {
                    return Ok(json!({ "posed": 0 }));
                }
                let project = self.project.borrow();
                let time = payload
                    .get("time")
                    .map(|_| payload.require().float("time"))
                    .transpose()?;
                let transforms = match time {
                    Some(time) => animation::pose(project.document(), &self.animation, time),
                    None => animation::rest(project.document(), &self.animation),
                };
                let posed = !transforms.is_empty();
                let count = transforms.len();
                self.push_transforms(transforms);
                self.animation.set_posed(posed && time.is_some());
                Ok(json!({ "posed": count }))
            }
            "animation.sequenceOf" => {
                let project = self.project.borrow();
                let found = payload
                    .uint("id")
                    .and_then(|id| animation::sequence_of(project.document(), id));
                Ok(json!(found))
            }
            "animation.command" => {
                if self.project.borrow().is_pending() {
                    return Err(tr!("common.labels.place_loading_progress"));
                }
                let name = payload
                    .text("name")
                    .ok_or_else(|| "animation.command expects a name".to_owned())?
                    .to_owned();
                let answer = request::Request::parse(&name, payload).and_then(|request| {
                    let mut project = self.project.borrow_mut();
                    commands::apply(project.document_mut(), &self.animation, request.command)
                        .map(|value| (value, request.preview_at))
                });
                match answer {
                    Ok((value, preview_at)) => {
                        self.announce_document();
                        if let Some(time) = preview_at {
                            let project = self.project.borrow();
                            let transforms =
                                animation::pose(project.document(), &self.animation, time);
                            let posed = !transforms.is_empty();
                            self.push_transforms(transforms);
                            self.animation.set_posed(posed);
                        }
                        Ok(value)
                    }
                    Err(error) => {
                        let message = tr!(
                            "animation.messages.command_failed_problem",
                            command = name,
                            problem = format!("{error:#}")
                        );
                        self.push(json!({
                            "kind": "output",
                            "text": message.clone(),
                            "severity": "error",
                        }));
                        Err(message)
                    }
                }
            }
            other => Err(unknown_method(other)),
        }
    }
}
