use anyhow::{Result, anyhow};

use asterune_game_core::Payload;
use asterune_game_core::animation::RigLayout;
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};

use serde_json::{Value, json};

use self::clips::{add_clip, create_graph};
use self::edits::apply;

use crate::host::{StudioHost, unknown_method};
use crate::i18n::tr;

mod clips;
mod edits;
mod preview;
mod queries;
pub(crate) mod request;
mod session;

pub(super) use preview::{placed, with_controls};
pub(super) use queries::{Joint, RigSummary, joints, rigs};
pub(super) use session::GraphSession;

fn is_class(arena: &InstanceArena, id: InstanceId, class: ClassId) -> bool {
    arena.get(id).is_some_and(|node| node.class == class)
}

impl StudioHost {
    pub(in crate::host) fn animgraph_invoke(
        &self,
        method: &str,
        payload: &Value,
    ) -> Result<Value, String> {
        let answer = match method {
            "animgraph.state" => Ok(self.graph_model()),
            "animgraph.open" => {
                let id = payload.uint("id").filter(|id| *id != 0);
                let valid = {
                    let project = self.project.borrow();
                    id.is_none_or(|id| {
                        is_class(project.document().arena(), id, ClassId::AnimationGraph)
                    })
                };
                if !valid {
                    return Err(tr!("animgraph.labels.expected_animation_graph"));
                }
                if self.animgraph.borrow().open != id {
                    self.stop_preview();
                }
                self.animgraph.borrow_mut().open = id;
                Ok(self.graph_model())
            }
            "animgraph.create" => {
                let request = request::NewGraph::parse(payload);
                let made = {
                    let mut project = self.project.borrow_mut();
                    create_graph(project.document_mut(), request)
                };
                made.map(|id| {
                    self.announce_document();
                    self.animgraph.borrow_mut().open = Some(id);
                    self.graph_model()
                })
            }
            "animgraph.addClip" => {
                let graph = self.animgraph.borrow().open;
                let answer = request::AddClip::parse(payload).and_then(|request| {
                    let mut project = self.project.borrow_mut();
                    graph
                        .ok_or_else(|| anyhow!("{}", tr!("animgraph.labels.no_graph_open")))
                        .and_then(|graph| add_clip(project.document_mut(), graph, request))
                });
                answer.inspect(|_| self.announce_document())
            }
            "animgraph.preview" => {
                request::PreviewCommand::parse(payload).and_then(|command| self.preview(command))
            }
            "animgraph.blendField" => self.blend_field(payload),
            other => return Err(unknown_method(other)),
        };
        answer.map_err(|error| self.graph_failure(error))
    }

    pub(in crate::host) fn animgraph_edit(&self, edit: request::Edit) -> Result<Value, String> {
        let open = self.animgraph.borrow().open;
        let result = (|| -> Result<Value> {
            let open = open.ok_or_else(|| anyhow!("{}", tr!("animgraph.labels.no_graph_open")))?;
            let (mut graph, rig) = {
                let project = self.project.borrow();
                let document = project.document();
                let graph = document
                    .graph(open)
                    .ok_or_else(|| anyhow!("{}", tr!("animgraph.labels.graph_no_longer_exists")))?;
                let rig = self
                    .animgraph
                    .borrow()
                    .preview
                    .as_ref()
                    .map(|preview| preview.rig)
                    .or_else(|| self.default_rig(document.arena()))
                    .map(|rig| RigLayout::from_arena(document.arena(), rig));
                ((*graph).clone(), rig)
            };
            let (label, coalesce, answer) = apply(&mut graph, edit, rig.as_ref())?;
            self.project
                .borrow_mut()
                .document_mut()
                .set_graph(open, graph, &label, coalesce)?;
            Ok(answer)
        })();
        result
            .inspect(|_| self.announce_document())
            .map_err(|error| self.graph_failure(error))
    }

    fn graph_failure(&self, error: anyhow::Error) -> String {
        let message = format!("{error:#}");
        self.push(json!({ "kind": "output", "text": message.clone(), "severity": "error", "source": "Animation" }));
        message
    }
}
