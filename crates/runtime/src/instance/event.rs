use super::InstanceId;
use crate::instance::ecs::ComponentKey;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InstanceEventKind {
    Changed(std::borrow::Cow<'static, str>),
    AncestryChanged {
        parent: Option<InstanceId>,
        old_parent: Option<InstanceId>,
    },
    AttributeChanged(String),
    TagAdded(String),
    TagRemoved(String),
    ChildAdded(InstanceId),
    ChildRemoved(InstanceId),
    DescendantsAdded(std::sync::Arc<[InstanceId]>),
    DescendantsRemoving(std::sync::Arc<[InstanceId]>),
    Destroyed,
    OutfitChanged,
    ClumpChanged,
    SleepingChanged(bool),
    CharacterChanged(Option<InstanceId>),
    ComponentAdded(ComponentKey),
    ComponentRemoved(ComponentKey),
    ComponentChanged(ComponentKey, u8),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstanceEvent {
    pub target: InstanceId,
    pub kind: InstanceEventKind,
}
