use super::capability::{Capability, Contexts};
use super::classes_table::CLASSES;
use super::containment::{ChildRule, ParentRule};
use super::family::Family;
use super::version::ApiVersion;
use crate::instance::ClassId;
use crate::reflection::registry::BuildNameHasher;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplicationLevel {
    Never,
    Standard,
    PlayerReplicate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClassKind {
    Abstract,
    Creatable,
    Singleton,
    Service,
}

impl ClassKind {
    pub const fn is_service(self) -> bool {
        matches!(self, Self::Service)
    }

    pub const fn is_creatable(self) -> bool {
        matches!(self, Self::Creatable)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClassKey {
    Concrete(ClassId),
    Name(&'static str),
}

impl ClassKey {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Concrete(id) => id.name(),
            Self::Name(name) => name,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ClassSpec {
    pub key: ClassKey,
    pub superclass: Option<&'static str>,
    pub kind: ClassKind,
    pub contexts: Contexts,
    pub capability: Capability,
    pub replication: ReplicationLevel,
    pub since: ApiVersion,
    pub planned: bool,
    pub parents: Option<ParentRule>,
    pub attached: Option<bool>,
    pub children: Option<ChildRule>,
    pub family: Option<Family>,
    pub home: Option<&'static str>,
}

impl ClassSpec {
    pub const fn name(&self) -> &'static str {
        self.key.name()
    }

    pub const fn id(&self) -> Option<ClassId> {
        match self.key {
            ClassKey::Concrete(id) => Some(id),
            ClassKey::Name(_) => None,
        }
    }

    pub const fn is_service(&self) -> bool {
        self.kind.is_service()
    }

    pub const fn is_creatable(&self) -> bool {
        self.kind.is_creatable()
    }
}

const fn spec(key: ClassKey, superclass: Option<&'static str>, kind: ClassKind) -> ClassSpec {
    ClassSpec {
        key,
        superclass,
        kind,
        contexts: Contexts::EVERYWHERE,
        capability: Capability::None,
        replication: match kind {
            ClassKind::Service => ReplicationLevel::Never,
            _ => ReplicationLevel::Standard,
        },
        since: ApiVersion::V1,
        planned: false,
        parents: None,
        attached: None,
        children: None,
        family: None,
        home: None,
    }
}

pub(super) const fn abstract_class(name: &'static str, superclass: &'static str) -> ClassSpec {
    spec(ClassKey::Name(name), Some(superclass), ClassKind::Abstract)
}

pub(super) const fn root_class() -> ClassSpec {
    spec(ClassKey::Name("Instance"), None, ClassKind::Abstract)
}

#[allow(dead_code)]
pub(super) const fn planned_class(
    name: &'static str,
    superclass: &'static str,
    kind: ClassKind,
) -> ClassSpec {
    let mut spec = spec(ClassKey::Name(name), Some(superclass), kind);
    spec.since = ApiVersion::V2;
    spec.planned = true;
    spec
}

pub(super) const fn class(id: ClassId, superclass: &'static str) -> ClassSpec {
    spec(
        ClassKey::Concrete(id),
        Some(superclass),
        ClassKind::Creatable,
    )
}

pub(super) const fn singleton(id: ClassId, superclass: &'static str) -> ClassSpec {
    spec(
        ClassKey::Concrete(id),
        Some(superclass),
        ClassKind::Singleton,
    )
}

pub(super) const fn service(id: ClassId, superclass: &'static str) -> ClassSpec {
    spec(ClassKey::Concrete(id), Some(superclass), ClassKind::Service)
}

impl ClassSpec {
    pub(super) const fn in_contexts(mut self, contexts: Contexts) -> Self {
        self.contexts = contexts;
        self
    }

    pub(super) const fn needs(mut self, capability: Capability) -> Self {
        self.capability = capability;
        self
    }

    pub(super) const fn player_replicated(mut self) -> Self {
        self.replication = ReplicationLevel::PlayerReplicate;
        self
    }

    pub(super) const fn under(mut self, classes: &'static [&'static str]) -> Self {
        self.parents = Some(ParentRule::Under(classes));
        self.attached = Some(false);
        self
    }

    pub(super) const fn attached_to(mut self, classes: &'static [&'static str]) -> Self {
        self.parents = Some(ParentRule::Under(classes));
        self.attached = Some(true);
        self
    }

    pub(super) const fn ubiquitous(mut self) -> Self {
        self.parents = Some(ParentRule::Anywhere);
        self
    }

    pub(super) const fn unparentable(mut self) -> Self {
        self.parents = Some(ParentRule::Unparentable);
        self
    }

    pub(super) const fn accepts(mut self, classes: &'static [&'static str]) -> Self {
        self.children = Some(ChildRule::Only(classes));
        self
    }

    pub(super) const fn stores(mut self) -> Self {
        self.children = Some(ChildRule::Storage);
        self
    }

    pub(super) const fn holds_things(mut self) -> Self {
        self.children = Some(ChildRule::Any);
        self
    }

    pub(super) const fn leaf(mut self) -> Self {
        self.children = Some(ChildRule::Nothing);
        self
    }

    pub(super) const fn in_family(mut self, family: Family) -> Self {
        self.family = Some(family);
        self
    }

    pub(super) const fn lives_in(mut self, home: &'static str) -> Self {
        self.home = Some(home);
        self
    }
}

static BY_NAME: std::sync::LazyLock<
    std::collections::HashMap<&'static str, usize, BuildNameHasher>,
> = std::sync::LazyLock::new(|| {
    CLASSES
        .iter()
        .enumerate()
        .map(|(index, spec)| (spec.name(), index))
        .collect()
});

static BY_ID: std::sync::LazyLock<Vec<usize>> = std::sync::LazyLock::new(|| {
    let mut table = vec![usize::MAX; ClassId::ALL.len()];
    for (index, spec) in CLASSES.iter().enumerate() {
        if let Some(id) = spec.id() {
            table[id as usize] = index;
        }
    }
    table
});

pub fn classes() -> impl Iterator<Item = &'static ClassSpec> {
    CLASSES.iter()
}

pub fn class_by_name(name: &str) -> Option<&'static ClassSpec> {
    BY_NAME.get(name).map(|index| &CLASSES[*index])
}

pub fn class_by_id(id: ClassId) -> &'static ClassSpec {
    let index = BY_ID[id as usize];
    assert!(
        index != usize::MAX,
        "{} has no row in the API schema",
        id.name()
    );
    &CLASSES[index]
}

pub fn superclass_of(name: &str) -> Option<&'static str> {
    class_by_name(name)?.superclass
}

pub fn ancestry(name: &str) -> impl Iterator<Item = &'static str> {
    let mut current = class_by_name(name).map(|spec| spec.name());
    std::iter::from_fn(move || {
        let name = current?;
        current = superclass_of(name);
        Some(name)
    })
}

pub fn is_a(name: &str, ancestor: &str) -> bool {
    ancestry(name).any(|step| step == ancestor)
}
