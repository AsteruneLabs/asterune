use std::cell::RefCell;

use asterune_game_core::instance::{InstanceArena, InstanceId};
use asterune_game_core::reflection::Variant;
use asterune_game_core::{Payload, reflection};
use asterune_luau_contract::AstraType;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{StudioHost, unknown_method};
use crate::i18n::tr;

const MOST_CHOICES: usize = 24;

#[derive(Default)]
pub(super) struct ReferenceState {
    pub(super) pick: RefCell<Option<ReferencePick>>,
    pub(super) problems: RefCell<Option<(String, Vec<Value>)>>,
    index: RefCell<(
        u64,
        asterune_studio_services::reference_check::ReferenceIndex,
    )>,
    parked: RefCell<
        Vec<(
            u64,
            asterune_studio_services::reference_check::ReferenceIndex,
        )>,
    >,
}

const PARKED_INDEXES: usize = 4;

impl ReferenceState {
    pub(super) fn index_of(
        &self,
        document: &crate::StudioDocument,
    ) -> std::cell::RefMut<'_, asterune_studio_services::reference_check::ReferenceIndex> {
        let token = document.load_token();
        let mut index = self.index.borrow_mut();
        if index.0 != token {
            let mut parked = self.parked.borrow_mut();
            let found = parked
                .iter()
                .position(|(held, _)| *held == token)
                .map(|at| parked.remove(at))
                .unwrap_or_default();
            let left = std::mem::replace(&mut *index, (token, found.1));
            parked.push(left);
            if parked.len() > PARKED_INDEXES {
                parked.remove(0);
            }
        }
        std::cell::RefMut::map(index, |(_, index)| index)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ReferencePick {
    pub(super) owner: InstanceId,
    pub(super) property: String,
    pub(super) class: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Resolved {
    One(InstanceId),
    Many(Vec<InstanceId>),
    Nothing,
}

pub(super) fn resolve(arena: &InstanceArena, pick: &ReferencePick, picked: InstanceId) -> Resolved {
    let fits = |id: InstanceId| {
        id != pick.owner
            && arena.get(id).is_some_and(|node| {
                pick.class.is_none_or(|class| node.class.is_a(class))
                    && node
                        .parent
                        .and_then(|parent| arena.get(parent))
                        .is_some_and(|parent| parent.parent.is_some())
            })
    };
    if fits(picked) {
        let points: Vec<InstanceId> = arena
            .children(picked)
            .into_iter()
            .filter(|id| {
                fits(*id)
                    && arena
                        .object(*id)
                        .is_some_and(|object| object.geometry.is_none())
            })
            .take(MOST_CHOICES - 1)
            .collect();
        if !points.is_empty() {
            return Resolved::Many(std::iter::once(picked).chain(points).collect());
        }
    }
    let mut at = Some(picked);
    while let Some(id) = at {
        if fits(id) {
            return Resolved::One(id);
        }
        at = arena.get(id).and_then(|node| node.parent);
    }
    let inside: Vec<InstanceId> = arena
        .descendants(picked)
        .into_iter()
        .filter(|id| fits(*id))
        .take(MOST_CHOICES)
        .collect();
    match inside.as_slice() {
        [] => Resolved::Nothing,
        [one] => Resolved::One(*one),
        _ => Resolved::Many(inside),
    }
}

impl StudioHost {
    pub(super) fn references_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "references.beginPick" => {
                let owner = payload
                    .uint("id")
                    .ok_or_else(|| "references.beginPick expects an id".to_owned())?;
                let property = payload
                    .text("name")
                    .ok_or_else(|| "references.beginPick expects a property name".to_owned())?;
                let project = self.project.borrow();
                let document = project.document();
                if let Some(attribute) = property.strip_prefix('@') {
                    let held = document.arena().attribute(owner, attribute);
                    if !matches!(held, Some(Variant::Instance(_))) {
                        return Err(tr!(
                            "properties.references.pick_not_reference",
                            property = property
                        ));
                    }
                    *self.references.pick.borrow_mut() = Some(ReferencePick {
                        owner,
                        property: property.to_owned(),
                        class: None,
                    });
                    return Ok(json!({ "id": owner, "name": property, "class": "Instance" }));
                }
                let slot = reflection::slots(document.arena(), owner)
                    .into_iter()
                    .find(|slot| slot.name == property)
                    .filter(|slot| matches!(slot.value, Variant::Instance(_)) && slot.writable())
                    .ok_or_else(|| {
                        tr!(
                            "properties.references.pick_not_reference",
                            property = property
                        )
                    })?;
                let class = super::references::reference_class(document, owner, slot.name);
                *self.references.pick.borrow_mut() = Some(ReferencePick {
                    owner,
                    property: slot.name.to_owned(),
                    class,
                });
                Ok(json!({
                    "id": owner,
                    "name": slot.name,
                    "class": class.unwrap_or("Instance"),
                }))
            }
            "references.cancelPick" => {
                Ok(json!(self.references.pick.borrow_mut().take().is_some()))
            }
            "references.pickState" => Ok(match self.references.pick.borrow().as_ref() {
                Some(pick) => json!({
                    "id": pick.owner,
                    "name": pick.property,
                    "class": pick.class.unwrap_or("Instance"),
                }),
                None => Value::Null,
            }),
            "references.pick" => {
                let id = payload
                    .uint("id")
                    .ok_or_else(|| "references.pick expects an id".to_owned())?;
                let exact = payload.flag("exact");
                Ok(
                    serde_json::to_value(self.pick_reference(id, exact, payload))
                        .unwrap_or(Value::Null),
                )
            }
            other => Err(unknown_method(other)),
        }
    }

    pub(super) fn picking_reference(&self) -> bool {
        self.references.pick.borrow().is_some()
    }

    pub(super) fn pick_reference(&self, picked: InstanceId, exact: bool, at: &Value) -> PickState {
        let Some(pick) = self.references.pick.borrow().clone() else {
            return PickState::Idle;
        };
        let resolved = {
            let project = self.project.borrow();
            let arena = project.document().arena();
            if arena.get(pick.owner).is_none() {
                None
            } else {
                let resolved = if exact {
                    match resolve(arena, &pick, picked) {
                        Resolved::One(id) if id == picked => Resolved::One(id),
                        _ => Resolved::Nothing,
                    }
                } else {
                    resolve(arena, &pick, picked)
                };
                let describe = |id: InstanceId| {
                    arena.get(id).map(|node| PickTarget {
                        id,
                        name: node.name.clone(),
                        class: node.class.name().to_owned(),
                    })
                };
                Some(match resolved {
                    Resolved::One(id) => Ok(describe(id)),
                    Resolved::Many(ids) => Err(PickState::Choose {
                        candidates: ids.into_iter().filter_map(describe).collect(),
                        x: at["x"].as_f64(),
                        y: at["y"].as_f64(),
                    }),
                    Resolved::Nothing => Err(PickState::Miss {
                        class: pick.class.unwrap_or("Instance").to_owned(),
                    }),
                })
            }
        };
        let state = match resolved {
            None => {
                self.references.pick.borrow_mut().take();
                PickState::Gone
            }
            Some(Err(state)) => state,
            Some(Ok(target)) => {
                let id = target.as_ref().map(|target| target.id);
                let written = {
                    let mut project = self.project.borrow_mut();
                    match pick.property.strip_prefix('@') {
                        Some(attribute) => project.document_mut().set_attribute(
                            pick.owner,
                            attribute,
                            Variant::Instance(id),
                        ),
                        None => super::properties::set(
                            project.document_mut(),
                            pick.owner,
                            &pick.property,
                            &json!({ "id": id }),
                        ),
                    }
                };
                match written {
                    Ok(()) => {
                        self.references.pick.borrow_mut().take();
                        self.announce_document();
                        PickState::Done {
                            target,
                            name: pick.property.clone(),
                        }
                    }
                    Err(error) => PickState::Refused {
                        error: format!("{error:#}"),
                    },
                }
            }
        };
        let mut event = serde_json::to_value(&state).unwrap_or(Value::Null);
        event["kind"] = json!("referencePick");
        self.push(event);
        state
    }
}

/// Candidate target for the active reference picker.
#[derive(Clone, Serialize, Deserialize, AstraType)]
pub(super) struct PickTarget {
    pub id: InstanceId,
    pub name: String,
    pub class: String,
}

/// Result returned by the selection click and the `referencePick` event.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(super) enum PickState {
    Idle,
    Gone,
    Choose {
        candidates: Vec<PickTarget>,
        x: Option<f64>,
        y: Option<f64>,
    },
    Miss {
        class: String,
    },
    Done {
        target: Option<PickTarget>,
        name: String,
    },
    Refused {
        error: String,
    },
}
