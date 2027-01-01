use super::capability::{Capability, Contexts};
use super::members_table::MEMBERS;
use super::version::ApiVersion;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemberKind {
    Property,
    Method,
    Event,
}

impl MemberKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Property => "property",
            Self::Method => "method",
            Self::Event => "event",
        }
    }
}

pub const GLOBALS: &str = "<globals>";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ThreadSafety {
    Unaudited,
    ReadParallel,
    WriteParallel,
    SerialOnly,
}

impl ThreadSafety {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Unaudited => "Unsafe",
            Self::ReadParallel => "ReadParallel",
            Self::WriteParallel => "WriteParallel",
            Self::SerialOnly => "SerialOnly",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Unaudited,
            Self::ReadParallel,
            Self::WriteParallel,
            Self::SerialOnly,
        ]
        .into_iter()
        .find(|safety| safety.name() == name)
    }

    pub const fn wire_value(self) -> u32 {
        self as u32
    }

    pub const fn readable_in_parallel(self) -> bool {
        matches!(self, Self::ReadParallel | Self::WriteParallel)
    }

    pub const fn writable_in_parallel(self) -> bool {
        matches!(self, Self::WriteParallel)
    }

    pub const fn refusal(self) -> &'static str {
        match self {
            Self::Unaudited => {
                "it has not been audited for parallel use, so the engine will not \
                 guess that it is safe"
            }
            Self::SerialOnly => "it is SerialOnly: it writes state the parallel phase holds frozen",
            Self::ReadParallel => {
                "it is ReadParallel: readable in parallel, writable only in serial"
            }
            Self::WriteParallel => "it is WriteParallel",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MemberSpec {
    pub class: &'static str,
    pub name: &'static str,
    pub kind: MemberKind,
    pub parallel: Option<ThreadSafety>,
    pub contexts: Contexts,
    pub capability: Capability,
    pub since: ApiVersion,
    pub planned: bool,
}

const fn spec(class: &'static str, name: &'static str, kind: MemberKind) -> MemberSpec {
    MemberSpec {
        class,
        name,
        kind,
        parallel: None,
        contexts: Contexts::EVERYWHERE,
        capability: Capability::None,
        since: ApiVersion::V1,
        planned: false,
    }
}

pub(super) const fn property(class: &'static str, name: &'static str) -> MemberSpec {
    spec(class, name, MemberKind::Property)
}

pub(super) const fn method(class: &'static str, name: &'static str) -> MemberSpec {
    spec(class, name, MemberKind::Method)
}

pub(super) const fn event(class: &'static str, name: &'static str) -> MemberSpec {
    spec(class, name, MemberKind::Event)
}

impl MemberSpec {
    pub(super) const fn added(mut self) -> Self {
        self.since = ApiVersion::V2;
        self
    }

    #[allow(dead_code)]
    pub(super) const fn planned(mut self) -> Self {
        self.since = ApiVersion::V2;
        self.planned = true;
        self
    }

    pub(super) const fn parallel(mut self, safety: ThreadSafety) -> Self {
        self.parallel = Some(safety);
        self
    }
}

pub fn thread_safety(class: &str, name: &str, kind: MemberKind) -> ThreadSafety {
    for family in crate::world_api::FAMILIES {
        if family.class != class && !super::is_a(class, family.class) {
            continue;
        }
        if let Some(member) = family.member(name)
            && let asterune_api_meta::Kind::Method {
                parallel: Some(parallel),
                ..
            } = member.kind
            && let Some(safety) = ThreadSafety::parse(parallel)
        {
            return safety;
        }
    }
    let declared = MEMBERS
        .iter()
        .filter(|spec| spec.name == name && spec.parallel.is_some())
        .filter(|spec| spec.class == class || super::is_a(class, spec.class))
        .find_map(|spec| spec.parallel);
    declared.unwrap_or(match kind {
        MemberKind::Property | MemberKind::Event => ThreadSafety::ReadParallel,
        MemberKind::Method => ThreadSafety::Unaudited,
    })
}

pub fn members() -> impl Iterator<Item = &'static MemberSpec> {
    MEMBERS.iter()
}

pub fn member(class: &str, name: &str) -> Option<&'static MemberSpec> {
    MEMBERS
        .iter()
        .find(|spec| spec.class == class && spec.name == name)
}

pub fn members_of(class: &str) -> impl Iterator<Item = &'static MemberSpec> + '_ {
    MEMBERS.iter().filter(move |spec| spec.class == class)
}

pub fn planned_additions() -> impl Iterator<Item = &'static MemberSpec> {
    MEMBERS.iter().filter(|spec| spec.planned)
}
