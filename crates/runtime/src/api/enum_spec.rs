use super::enums_table::ENUMS;
use super::version::ApiVersion;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnumTarget {
    Whole,
    Item(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct EnumSpec {
    pub name: &'static str,
    pub target: EnumTarget,
    pub since: ApiVersion,
}

impl EnumSpec {
    pub const fn item(&self) -> Option<&'static str> {
        match self.target {
            EnumTarget::Item(item) => Some(item),
            EnumTarget::Whole => None,
        }
    }
}

const fn spec(name: &'static str, target: EnumTarget) -> EnumSpec {
    EnumSpec {
        name,
        target,
        since: ApiVersion::V1,
    }
}

pub(super) const fn enum_type(name: &'static str) -> EnumSpec {
    spec(name, EnumTarget::Whole)
}

pub(super) const fn enum_item(name: &'static str, item: &'static str) -> EnumSpec {
    spec(name, EnumTarget::Item(item))
}

impl EnumSpec {
    pub(super) const fn added(mut self) -> Self {
        self.since = ApiVersion::V2;
        self
    }
}

pub fn enum_specs() -> impl Iterator<Item = &'static EnumSpec> {
    ENUMS.iter()
}

pub fn enum_spec(name: &str) -> Option<&'static EnumSpec> {
    ENUMS
        .iter()
        .find(|spec| spec.name == name && spec.target == EnumTarget::Whole)
}

pub fn enum_item_spec(name: &str, item: &str) -> Option<&'static EnumSpec> {
    ENUMS.iter().find(|spec| {
        spec.name == name && matches!(spec.target, EnumTarget::Item(candidate) if candidate == item)
    })
}
