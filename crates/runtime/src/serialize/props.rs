//! Shared property representation for native, imported and reflected values.
//! Component codecs keep both directions together; record metadata and schema
//! filtering are applied independently of the wire format.

mod animation;
mod appearance;
mod audio;
mod characters;
mod components;
mod constraints;
mod data;
mod effects;
mod entities;
mod environment;
mod gui;
mod interaction;
mod lighting;
mod names;
pub(crate) mod objects;
mod particles;
mod physics;
mod record;
mod scene;
mod scripts;
mod settings;
mod value;

use std::collections::BTreeMap;

use crate::instance::InstanceId;

pub(crate) use gui::components::{
    component_fields as gui_component_fields, component_from_fields as gui_component_from_fields,
};
pub(crate) use names::intern_prop_name;
pub(crate) use objects::ObjectRecord;
pub(crate) use record::{
    ATTRIBUTES_PROP, COMPONENTS_PROP, EDITOR_LOCKED_PROP, SCENE_LINK_PROP, SCENE_RAW_PROP,
    TAGS_PROP, UNIQUE_ID_PROP, decode_tags, encode_tags, encode_unique_id, from_prop_record,
    live_component, live_props, saved_props, to_live_prop_record, to_prop_record,
};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PropVal {
    String(String),
    Blob(std::sync::Arc<[u8]>),
    BlobRef(crate::blobs::BlobKind, crate::blobs::BlobHash),
    Content(String),
    Bool(bool),
    Int(i32),
    Float(f32),
    Double(f64),
    Token(u32),
    Color([f32; 3]),
    Vector2([f32; 2]),
    Vector3([f32; 3]),
    UDim2 {
        x: (f32, i32),
        y: (f32, i32),
    },
    Transform {
        position: [f32; 3],
        rotation: [f32; 4],
    },
    Ref(Option<InstanceId>),
    PhysicalProperties(Option<[f32; 5]>),
}

pub(crate) type PropMap = BTreeMap<&'static str, PropVal>;

pub(super) fn keep_declared(class: &str, p: &mut PropMap, names: &[&'static str]) {
    let registry = crate::reflection::ReflectionRegistry::standard();
    if registry.class(class).is_none() {
        return;
    }
    for name in names {
        if registry.member(class, name).is_none() {
            p.remove(name);
        }
    }
}

pub(crate) struct PropRecord {
    pub id: InstanceId,
    pub class: String,
    pub parent: Option<InstanceId>,
    pub props: PropMap,
}
