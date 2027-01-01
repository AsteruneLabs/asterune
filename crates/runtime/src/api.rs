mod capability;
mod class;
mod classes_table;
mod containment;
mod enum_spec;
mod enums_table;
mod family;
mod member;
mod members_table;
mod suggest;
mod version;

#[cfg(test)]
mod tests;

pub use capability::{Capability, Contexts, ExecutionContext};
pub use class::{
    ClassKey, ClassKind, ClassSpec, ReplicationLevel, ancestry, class_by_id, class_by_name,
    classes, is_a, superclass_of,
};
pub use containment::{
    ChildRule, Containment, ParentRule, accepted_children, attaches_to, can_parent, child_rule,
    is_attached, is_authored_container, is_container, must_parent, natural_home, parent_rule,
    required_home,
};
pub use enum_spec::{EnumSpec, EnumTarget, enum_item_spec, enum_spec, enum_specs};
pub use family::{Family, family};
pub use member::{
    GLOBALS, MemberKind, MemberSpec, ThreadSafety, member, members, members_of, planned_additions,
    thread_safety,
};
pub use suggest::{did_you_mean, did_you_mean_hint};
pub use version::ApiVersion;
