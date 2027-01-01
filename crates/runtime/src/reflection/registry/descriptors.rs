use std::collections::{BTreeMap, HashMap};

use super::super::{
    Mutability, PropertyCategory, PropertyFunctionality, ReplicationLevel, Variant,
};
use crate::api;
use crate::instance::ClassId;
use crate::reflection::registry::members_characters::add_members_characters;
use crate::reflection::registry::members_constraints::add_members_constraints;
use crate::reflection::registry::members_effects::add_members_effects;
use crate::reflection::registry::members_gui::add_members_gui;
use crate::reflection::registry::members_interaction::add_members_interaction;
use crate::reflection::registry::members_lighting::add_members_lighting;
use crate::reflection::registry::members_scripting::add_members_scripting;
use crate::reflection::registry::members_services::add_members_services;
use crate::reflection::registry::members_sound::add_members_sound;
use crate::reflection::registry::members_world::add_members_world;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemberKind {
    Property,
    Method,
    Event,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Security {
    None,
    LocalUser,
    Plugin,
    Server,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Serialization {
    Always,
    Never,
}

#[derive(Clone, Debug)]
pub struct MemberDescriptor {
    pub name: &'static str,
    pub display_name: &'static str,
    pub kind: MemberKind,
    pub default: Option<Variant>,
    pub alias_for: Option<&'static str>,
    pub deprecated: bool,
    pub security: Security,
    pub replicated: bool,
    pub serialization: Serialization,
    pub category: PropertyCategory,
    pub mutability: Mutability,
    pub functionality: PropertyFunctionality,
}

impl MemberDescriptor {
    pub(crate) fn in_category(mut self, category: PropertyCategory) -> Self {
        self.category = category;
        self
    }
    pub(crate) fn server_only(mut self) -> Self {
        self.security = Security::Server;
        self
    }
    pub(crate) fn read_only(mut self) -> Self {
        self.mutability = Mutability::ReadOnly;
        self.functionality = PropertyFunctionality::read_only();
        self.replicated = false;
        self.serialization = Serialization::Never;
        self
    }
    pub(super) fn live_only(mut self) -> Self {
        self.replicated = false;
        self.serialization = Serialization::Never;
        self.functionality.can_xml_read = false;
        self.functionality.can_xml_write = false;
        self
    }
    pub(crate) fn saved_read_only(self) -> Self {
        let mut member = self.read_only();
        member.functionality.can_xml_read = true;
        member.functionality.can_xml_write = true;
        member.serialization = Serialization::Always;
        member
    }
}

#[derive(Clone, Debug)]
pub struct ClassDescriptor {
    pub id: ClassId,
    pub name: &'static str,
    pub superclass: Option<&'static str>,
    pub creatable: bool,
    pub service: bool,
    pub replication_level: ReplicationLevel,
    pub members: Vec<MemberDescriptor>,
    member_index: HashMap<&'static str, usize, BuildNameHasher>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct NameHasher(u64);

impl std::hash::Hasher for NameHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(*word)).wrapping_mul(K);
        }
        for byte in rest {
            self.0 = (self.0.rotate_left(5) ^ u64::from(*byte)).wrapping_mul(K);
        }
    }
}

pub(crate) type BuildNameHasher = std::hash::BuildHasherDefault<NameHasher>;

pub struct ReflectionRegistry {
    by_name: BTreeMap<&'static str, ClassDescriptor>,
    index: HashMap<&'static str, &'static str, BuildNameHasher>,
}

pub(crate) fn property(name: &'static str, default: Variant) -> MemberDescriptor {
    MemberDescriptor {
        name,
        display_name: name,
        kind: MemberKind::Property,
        default: Some(default),
        alias_for: None,
        deprecated: false,
        security: Security::None,
        replicated: true,
        serialization: Serialization::Always,
        category: PropertyCategory::Data,
        mutability: Mutability::ReadWrite,
        functionality: PropertyFunctionality::standard(),
    }
}

pub(crate) fn appearance(name: &'static str, default: Variant) -> MemberDescriptor {
    property(name, default).in_category(PropertyCategory::Appearance)
}

pub(crate) fn event(name: &'static str) -> MemberDescriptor {
    MemberDescriptor {
        name,
        display_name: name,
        kind: MemberKind::Event,
        default: None,
        alias_for: None,
        deprecated: false,
        security: Security::None,
        replicated: false,
        serialization: Serialization::Never,
        category: PropertyCategory::State,
        mutability: Mutability::ReadOnly,
        functionality: PropertyFunctionality::member_only(),
    }
}

pub(crate) fn method(name: &'static str) -> MemberDescriptor {
    MemberDescriptor {
        name,
        display_name: name,
        kind: MemberKind::Method,
        default: None,
        alias_for: None,
        deprecated: false,
        security: Security::None,
        replicated: false,
        serialization: Serialization::Never,
        category: PropertyCategory::State,
        mutability: Mutability::ReadOnly,
        functionality: PropertyFunctionality::member_only(),
    }
}

pub(crate) fn deprecated_property(name: &'static str, default: Variant) -> MemberDescriptor {
    let mut member = property(name, default);
    member.deprecated = true;
    member
}

pub(crate) fn deprecated_event(name: &'static str) -> MemberDescriptor {
    let mut member = event(name);
    member.deprecated = true;
    member
}

impl ReflectionRegistry {
    pub fn standard() -> &'static Self {
        static STANDARD: std::sync::LazyLock<ReflectionRegistry> =
            std::sync::LazyLock::new(ReflectionRegistry::build);
        &STANDARD
    }

    pub fn build() -> Self {
        let mut by_name = BTreeMap::new();
        for spec in api::classes() {
            let Some(id) = spec.id() else { continue };
            let members = class_members(id);
            let mut member_index = HashMap::default();
            for (at, member) in members.iter().enumerate() {
                member_index.entry(member.name).or_insert(at);
            }
            by_name.insert(
                spec.name(),
                ClassDescriptor {
                    id,
                    name: spec.name(),
                    superclass: spec.superclass,
                    creatable: spec.is_creatable(),
                    service: spec.is_service(),
                    replication_level: spec.replication,
                    members,
                    member_index,
                },
            );
        }
        let index = by_name.keys().map(|name| (*name, *name)).collect();
        Self { by_name, index }
    }

    pub fn class(&self, name: &str) -> Option<&ClassDescriptor> {
        self.by_name.get(self.index.get(name)?)
    }
    pub fn classes(&self) -> impl Iterator<Item = &ClassDescriptor> {
        self.by_name.values()
    }
    pub fn member(&self, class: &str, name: &str) -> Option<&MemberDescriptor> {
        let class = self.class(class)?;
        class.member_index.get(name).map(|at| &class.members[*at])
    }
}

impl Default for ReflectionRegistry {
    fn default() -> Self {
        Self::build()
    }
}

fn class_members(id: ClassId) -> Vec<MemberDescriptor> {
    let mut members = crate::world_api::instance_identity_reflection(id);
    members.push(method("GetExecutionGroup"));
    if id == ClassId::ScreenGui {
        members.extend(crate::world_api::screen_gui_layer_reflection(id));
    }
    add_members_services(id, &mut members);
    add_members_scripting(id, &mut members);
    add_members_world(id, &mut members);
    add_members_sound(id, &mut members);
    add_members_characters(id, &mut members);
    add_members_gui(id, &mut members);
    add_members_lighting(id, &mut members);
    add_members_effects(id, &mut members);
    add_members_interaction(id, &mut members);
    add_members_constraints(id, &mut members);
    members
}

pub(super) fn declared(entries: &[MemberDescriptor], name: &str) -> MemberDescriptor {
    entries
        .iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("{name} is declared with its family"))
        .clone()
}
