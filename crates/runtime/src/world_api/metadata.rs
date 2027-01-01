use super::{Class, Handle, Instance, WorldEdit, WorldError, WorldRead};
use crate::instance::InstanceEventKind;

#[derive(Clone, Debug, PartialEq)]
pub enum InstanceEvent {
    Changed {
        instance: Handle<Instance>,
        property: String,
    },
    ChildAdded {
        parent: Handle<Instance>,
        child: Handle<Instance>,
    },
    ChildRemoved {
        parent: Handle<Instance>,
        child: Handle<Instance>,
    },
    AncestryChanged {
        instance: Handle<Instance>,
        parent: Option<Handle<Instance>>,
    },
    DescendantAdded {
        ancestor: Handle<Instance>,
        descendant: Handle<Instance>,
    },
    DescendantRemoving {
        ancestor: Handle<Instance>,
        descendant: Handle<Instance>,
    },
    AttributeChanged {
        instance: Handle<Instance>,
        attribute: String,
    },
    TagAdded {
        instance: Handle<Instance>,
        tag: String,
    },
    TagRemoved {
        instance: Handle<Instance>,
        tag: String,
    },
    Destroyed {
        instance: Handle<Instance>,
    },
}

impl WorldRead<'_> {
    pub fn video_events_since(
        &self,
        cursor: u64,
    ) -> (Vec<(Handle<Instance>, crate::video::VideoEvent)>, u64) {
        let log = self.world.video_events();
        (
            log.since(cursor)
                .map(|(id, event)| (Handle::new(self.id(), *id), event.clone()))
                .collect(),
            log.end(),
        )
    }

    pub fn instance_events_end(&self) -> u64 {
        self.world.instance_events().end()
    }

    pub fn instance_events_since(&self, cursor: u64) -> (Vec<InstanceEvent>, u64) {
        let log = self.world.instance_events();
        let scene = self.id();
        let handle = |id| Handle::new(scene, id);
        let mut events = Vec::new();
        for event in log.since(cursor) {
            let instance = handle(event.target);
            match &event.kind {
                InstanceEventKind::DescendantsAdded(moved) => {
                    events.extend(moved.iter().map(|id| InstanceEvent::DescendantAdded {
                        ancestor: instance,
                        descendant: handle(*id),
                    }));
                    continue;
                }
                InstanceEventKind::DescendantsRemoving(moved) => {
                    events.extend(moved.iter().map(|id| InstanceEvent::DescendantRemoving {
                        ancestor: instance,
                        descendant: handle(*id),
                    }));
                    continue;
                }
                _ => {}
            }
            events.push(match &event.kind {
                InstanceEventKind::AncestryChanged { parent, .. } => {
                    InstanceEvent::AncestryChanged {
                        instance,
                        parent: parent.map(handle),
                    }
                }
                InstanceEventKind::Changed(property) => InstanceEvent::Changed {
                    instance,
                    property: property.to_string(),
                },
                InstanceEventKind::ChildAdded(child) => InstanceEvent::ChildAdded {
                    parent: instance,
                    child: handle(*child),
                },
                InstanceEventKind::ChildRemoved(child) => InstanceEvent::ChildRemoved {
                    parent: instance,
                    child: handle(*child),
                },
                InstanceEventKind::AttributeChanged(attribute) => InstanceEvent::AttributeChanged {
                    instance,
                    attribute: attribute.clone(),
                },
                InstanceEventKind::TagAdded(tag) => InstanceEvent::TagAdded {
                    instance,
                    tag: tag.clone(),
                },
                InstanceEventKind::TagRemoved(tag) => InstanceEvent::TagRemoved {
                    instance,
                    tag: tag.clone(),
                },
                InstanceEventKind::Destroyed => InstanceEvent::Destroyed { instance },
                _ => continue,
            });
        }
        (events, log.end())
    }
}

impl WorldEdit<'_> {
    pub fn clone_instance<T: Class>(
        &mut self,
        instance: Handle<T>,
    ) -> Result<Handle<T>, WorldError> {
        let copy = self.instance_mut(instance)?.clone_instance()?;
        Ok(Handle::new(copy.scene(), copy.id()))
    }
}
