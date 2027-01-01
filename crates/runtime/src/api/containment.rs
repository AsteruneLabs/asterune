use super::class::{ClassKind, ancestry, class_by_name, is_a};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParentRule {
    Any,
    Anywhere,
    Under(&'static [&'static str]),
    Unparentable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChildRule {
    Any,
    Storage,
    Only(&'static [&'static str]),
    Nothing,
}

impl ChildRule {
    pub const fn named(self) -> &'static [&'static str] {
        match self {
            Self::Only(list) => list,
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Containment {
    Allowed,
    NotItsPlace {
        child: &'static str,
        belongs: &'static [&'static str],
    },
    NotAccepted {
        parent: &'static str,
        accepts: &'static [&'static str],
        inverted: bool,
    },
    Unparentable {
        child: &'static str,
    },
    RootHoldsServices,
    Unknown,
}

impl Containment {
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::Allowed)
    }

    pub fn reason(self) -> String {
        fn a(name: &str) -> &'static str {
            match name.as_bytes().first() {
                Some(b'A' | b'E' | b'I' | b'O') => "an",
                _ => "a",
            }
        }
        match self {
            Self::Allowed => "allowed".to_owned(),
            Self::NotItsPlace { child, belongs } => match belongs {
                [] => format!("{} {child} has nowhere it belongs", a(child)),
                [one] => format!("{} {child} belongs in {one}", a(child)),
                many => format!("{} {child} belongs under {}", a(child), join(many)),
            },
            Self::NotAccepted {
                parent,
                accepts,
                inverted,
            } => match (accepts, inverted) {
                ([], _) => format!("{parent} holds nothing"),
                (many, false) => format!("{parent} holds only {}", join(many)),
                (many, true) => format!("{parent} holds anything but {}", join(many)),
            },
            Self::Unparentable { child } => {
                format!("{} {child} is not part of the tree", a(child))
            }
            Self::RootHoldsServices => "the DataModel holds the services".to_owned(),
            Self::Unknown => "no such class in this engine".to_owned(),
        }
    }

    pub const fn tag(self) -> &'static str {
        match self {
            Self::Allowed => "Allowed",
            Self::NotItsPlace { .. } => "NotItsPlace",
            Self::NotAccepted { .. } => "NotAccepted",
            Self::Unparentable { .. } => "Unparentable",
            Self::RootHoldsServices => "RootHoldsServices",
            Self::Unknown => "Unknown",
        }
    }
}

fn join(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

pub fn parent_rule(class: &str) -> ParentRule {
    let Some(spec) = class_by_name(class) else {
        return ParentRule::Any;
    };
    if let Some(rule) = spec.parents {
        return rule;
    }
    if spec.kind.is_service() {
        return ParentRule::Under(DATA_MODEL);
    }
    inherited(class, |spec| spec.parents).unwrap_or(ParentRule::Any)
}

pub fn child_rule(class: &str) -> ChildRule {
    let Some(spec) = class_by_name(class) else {
        return ChildRule::Any;
    };
    if let Some(rule) = spec.children {
        return rule;
    }
    if spec.kind.is_service() {
        return ChildRule::Nothing;
    }
    inherited(class, |spec| spec.children).unwrap_or(ChildRule::Any)
}

fn inherited<T>(class: &str, pick: fn(&super::ClassSpec) -> Option<T>) -> Option<T> {
    ancestry(class)
        .skip(1)
        .filter_map(class_by_name)
        .find_map(pick)
}

const DATA_MODEL: &[&str] = &["DataModel"];

pub fn is_attached(class: &str) -> bool {
    let Some(spec) = class_by_name(class) else {
        return false;
    };
    if let Some(attached) = spec.attached {
        return attached;
    }
    inherited(class, |spec| spec.attached).unwrap_or(false)
}

pub fn attaches_to(child: &str, parent: &str) -> bool {
    is_attached(child)
        && matches!(parent_rule(child), ParentRule::Under(homes) if homes.iter().any(|home| super::is_a(parent, home)))
}

pub fn can_parent(child: &str, parent: &str) -> Containment {
    decide(child, parent, Keeping::Everything)
}

pub fn must_parent(child: &str, parent: &str) -> Containment {
    decide(child, parent, Keeping::WhatBreaks)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Keeping {
    Everything,
    WhatBreaks,
}

fn decide(child: &str, parent: &str, keeping: Keeping) -> Containment {
    let (Some(child_spec), Some(parent_spec)) = (class_by_name(child), class_by_name(parent))
    else {
        return Containment::Unknown;
    };
    let (child, parent) = (child_spec.name(), parent_spec.name());
    let parents = parent_rule(child);
    if parents == ParentRule::Unparentable {
        return Containment::Unparentable { child };
    }
    let child_is_service = child_spec.kind.is_service();
    let parent_is_root = parent_spec.kind == ClassKind::Singleton && parent == "DataModel";
    if child_is_service || parent_is_root {
        return match (child_is_service, parent_is_root) {
            (true, true) => Containment::Allowed,
            (true, false) => Containment::NotItsPlace {
                child,
                belongs: DATA_MODEL,
            },
            _ => Containment::RootHoldsServices,
        };
    }
    match child_rule(parent) {
        ChildRule::Storage => return Containment::Allowed,
        ChildRule::Nothing if keeping == Keeping::Everything => {
            return Containment::NotAccepted {
                parent,
                accepts: &[],
                inverted: false,
            };
        }
        ChildRule::Only(accepts) if keeping == Keeping::Everything => {
            let welcome = parents == ParentRule::Anywhere
                || accepts.iter().any(|allowed| is_a(child, allowed));
            if !welcome {
                return Containment::NotAccepted {
                    parent,
                    accepts,
                    inverted: false,
                };
            }
        }
        ChildRule::Any | ChildRule::Nothing | ChildRule::Only(_) => {}
    }
    match parents {
        ParentRule::Any | ParentRule::Anywhere => Containment::Allowed,
        ParentRule::Under(belongs) => {
            if belongs.iter().any(|home| is_a(parent, home)) {
                return Containment::Allowed;
            }
            match keeping {
                Keeping::Everything => Containment::NotItsPlace { child, belongs },
                Keeping::WhatBreaks if is_attached(child) => {
                    Containment::NotItsPlace { child, belongs }
                }
                Keeping::WhatBreaks => Containment::Allowed,
            }
        }
        ParentRule::Unparentable => Containment::Unparentable { child },
    }
}

pub fn required_home(class: &str) -> Option<&'static str> {
    match parent_rule(class) {
        ParentRule::Under([only]) => {
            let spec = class_by_name(only)?;
            spec.kind.is_service().then(|| spec.name())
        }
        _ => None,
    }
}

pub fn natural_home(class: &str) -> Option<&'static str> {
    if let Some(home) = required_home(class) {
        return Some(home);
    }
    if let Some(home) = class_by_name(class).and_then(|spec| spec.home) {
        return Some(home);
    }
    can_parent(class, "World").is_allowed().then_some("World")
}

pub fn is_container(class: &str) -> bool {
    !matches!(child_rule(class), ChildRule::Nothing)
}

pub fn is_authored_container(class: &str) -> bool {
    is_container(class)
        && class_by_name(class).is_some_and(|spec| spec.capability == super::Capability::None)
}

pub fn accepted_children(parent: &str, creatable_only: bool) -> Vec<&'static str> {
    super::classes()
        .filter(|spec| !creatable_only || spec.is_creatable())
        .filter(|spec| can_parent(spec.name(), parent).is_allowed())
        .map(|spec| spec.name())
        .collect()
}
