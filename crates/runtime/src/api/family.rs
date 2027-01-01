use super::class::{ancestry, class_by_name};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Family {
    Object,
    Lighting,
    Effect,
    Appearance,
    Sound,
    Script,
    Value,
    Interface,
    Physics,
    Animation,
    Service,
    Other,
}

impl Family {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Object => "objects",
            Self::Lighting => "lighting",
            Self::Effect => "effects",
            Self::Appearance => "appearance",
            Self::Sound => "sound",
            Self::Script => "scripts",
            Self::Value => "values",
            Self::Interface => "interface",
            Self::Physics => "physics",
            Self::Animation => "animation",
            Self::Service => "services",
            Self::Other => "other",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Object => "Objects",
            Self::Lighting => "Lighting",
            Self::Effect => "Effects",
            Self::Appearance => "Appearance",
            Self::Sound => "Sound",
            Self::Script => "Scripts",
            Self::Value => "Values",
            Self::Interface => "Interface",
            Self::Physics => "Physics",
            Self::Animation => "Animation",
            Self::Service => "Services",
            Self::Other => "Other",
        }
    }

    pub const ALL: &'static [Family] = &[
        Self::Object,
        Self::Lighting,
        Self::Effect,
        Self::Appearance,
        Self::Sound,
        Self::Script,
        Self::Value,
        Self::Interface,
        Self::Physics,
        Self::Animation,
        Self::Service,
        Self::Other,
    ];

    pub fn by_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|family| family.id() == id)
    }
}

pub fn family(class: &str) -> Family {
    let Some(spec) = class_by_name(class) else {
        return Family::Other;
    };
    if let Some(family) = spec.family {
        return family;
    }
    if spec.kind.is_service() {
        return Family::Service;
    }
    ancestry(class)
        .skip(1)
        .filter_map(class_by_name)
        .find_map(|spec| spec.family)
        .unwrap_or(Family::Other)
}
