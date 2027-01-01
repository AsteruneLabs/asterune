mod attribute_wire;
mod attributes;
mod properties;
mod ranges;
pub(crate) mod registry;

#[allow(unused_imports)]
pub(crate) mod declare {
    pub(crate) use super::registry::{
        appearance, deprecated_event, deprecated_property, event, method, property,
    };
    pub(crate) use super::{EnumValue, PropertyCategory, TransformValue, UDimValue, Variant};
    pub(crate) use crate::instance::ClassId::*;
}
mod variant;

pub use attribute_wire::{
    AttributeMap, AttributeValue, attributes_from_wire, attributes_to_wire, decode_attributes,
    encode_attributes,
};
pub(crate) use attribute_wire::{remap_attribute_refs, remap_variant_refs};
pub use attributes::{Mutability, PropertyCategory, PropertyFunctionality};
pub(crate) use properties::carry_runtime_state;
pub use properties::{
    PropertyError, PropertyLock, PropertySlot, ReferenceSlot, builtin_field_types, builtin_fields,
    content_values, enum_choices, is_material_asset, raised_size, read, reference_slots, slots,
    write,
};
pub use ranges::{number_range, number_ranges};
pub use registry::{
    ClassDescriptor, MemberDescriptor, MemberKind, ReflectionRegistry, Security, Serialization,
};
pub use variant::{EnumValue, TransformValue, UDimValue, Variant};

pub use crate::api::ReplicationLevel;
