use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

use crate::blobs::BlobKind;
use crate::instance::{ClassId, InstanceArena, InstanceComponent};
use crate::reflection::{MemberKind, ReflectionRegistry, Variant};
use crate::serialize::props::{
    ATTRIBUTES_PROP, COMPONENTS_PROP, EDITOR_LOCKED_PROP, PropMap, PropVal, SCENE_LINK_PROP,
    SCENE_RAW_PROP, TAGS_PROP, UNIQUE_ID_PROP, to_prop_record,
};

pub(crate) const SPECIAL_PROPS: [&str; 8] = [
    "Name",
    ATTRIBUTES_PROP,
    TAGS_PROP,
    UNIQUE_ID_PROP,
    COMPONENTS_PROP,
    SCENE_LINK_PROP,
    SCENE_RAW_PROP,
    EDITOR_LOCKED_PROP,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BlobUse {
    Hashed(BlobKind),
    InlineJson,
    Data,
}

pub(crate) fn blob_use(codec_name: &str) -> Option<BlobUse> {
    use crate::serialize::props::objects as o;
    Some(match codec_name {
        o::GEOMETRY_MESH => BlobUse::Hashed(BlobKind::Mesh),
        o::GEOMETRY_DEFORMATION => BlobUse::Hashed(BlobKind::Deform),
        o::GEOMETRY_OPERANDS | o::RENDER_SURFACE => BlobUse::InlineJson,
        "Ground" | "FoliageCells" => BlobUse::Data,
        _ => return None,
    })
}

const RENAMES: [(&str, &str); 0] = [];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Kind {
    String,
    Content,
    Blob,
    Bool,
    Int,
    Float,
    Double,
    Token,
    Color,
    Vector2,
    Vector3,
    UDim2,
    Transform,
    Ref,
    Physical,
}

pub(crate) fn kind_of(value: &PropVal) -> Kind {
    match value {
        PropVal::String(_) => Kind::String,
        PropVal::Content(_) => Kind::Content,
        PropVal::Blob(_) | PropVal::BlobRef(..) => Kind::Blob,
        PropVal::Bool(_) => Kind::Bool,
        PropVal::Int(_) => Kind::Int,
        PropVal::Float(_) => Kind::Float,
        PropVal::Double(_) => Kind::Double,
        PropVal::Token(_) => Kind::Token,
        PropVal::Color(_) => Kind::Color,
        PropVal::Vector2(_) => Kind::Vector2,
        PropVal::Vector3(_) => Kind::Vector3,
        PropVal::UDim2 { .. } => Kind::UDim2,
        PropVal::Transform { .. } => Kind::Transform,
        PropVal::Ref(_) => Kind::Ref,
        PropVal::PhysicalProperties(_) => Kind::Physical,
    }
}

fn kind_of_variant(value: &Variant) -> Option<Kind> {
    Some(match value {
        Variant::Bool(_) => Kind::Bool,
        Variant::Int(_) => Kind::Int,
        Variant::Float(_) => Kind::Float,
        Variant::String(_) => Kind::String,
        Variant::ContentId(_) => Kind::Content,
        Variant::Vector2(_) => Kind::Vector2,
        Variant::Vector3(_) => Kind::Vector3,
        Variant::Color(_) => Kind::Color,
        Variant::Transform(_) => Kind::Transform,
        Variant::UDim(_) | Variant::UDim2(_) => Kind::UDim2,
        Variant::Enum(_) => Kind::Token,
        Variant::PhysicalProperties(_) => Kind::Physical,
        Variant::Instance(_) => Kind::Ref,
        _ => return None,
    })
}

pub(crate) struct ClassSchema {
    pub defaults: PropMap,
    kinds: HashMap<&'static str, Kind>,
    enums: HashMap<&'static str, &'static str>,
    public: HashMap<&'static str, &'static str>,
    codec: HashMap<&'static str, &'static str>,
}

impl ClassSchema {
    fn build(class: ClassId) -> Self {
        let registry = ReflectionRegistry::standard();
        let defaults = default_props(class);
        let mut kinds: HashMap<&'static str, Kind> = defaults
            .iter()
            .map(|(name, value)| (*name, kind_of(value)))
            .collect();
        let mut enums = HashMap::new();
        let mut public = HashMap::new();
        if let Some(descriptor) = registry.class(class.name()) {
            for member in &descriptor.members {
                if member.kind != MemberKind::Property {
                    continue;
                }
                if let Some(Variant::Enum(item)) = &member.default {
                    enums.insert(member.name, item.enum_name);
                }
                if let Some(kind) = member.default.as_ref().and_then(kind_of_variant) {
                    kinds.entry(member.name).or_insert(kind);
                }
                if member.display_name != member.name
                    && member
                        .display_name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric())
                {
                    public.insert(member.name, member.display_name);
                }
            }
        }
        for (name, kind) in EXTRA_KINDS {
            kinds.entry(name).or_insert(kind);
        }
        for (codec, name) in RENAMES {
            public.entry(codec).or_insert(name);
        }
        // A public name must not be some other property's codec name, nor
        // two codec names' public name: such a rename is not made.
        let mut taken: HashMap<&'static str, &'static str> = HashMap::new();
        public.retain(|codec, name| {
            let clashes = kinds.contains_key(name) && name != codec;
            !clashes && taken.insert(*name, *codec).is_none()
        });
        let codec = public.iter().map(|(codec, name)| (*name, *codec)).collect();
        Self {
            defaults,
            kinds,
            enums,
            public,
            codec,
        }
    }

    pub fn public_name(&self, name: &'static str) -> &'static str {
        self.public.get(name).copied().unwrap_or(name)
    }

    pub fn codec_name(&self, name: &str) -> Option<&'static str> {
        if let Some(codec) = self.codec.get(name) {
            return Some(codec);
        }
        let interned = self
            .kinds
            .get_key_value(name)
            .map(|(key, _)| *key)
            .or_else(|| crate::serialize::props::intern_prop_name(name))?;
        (!self.public.contains_key(interned)).then_some(interned)
    }

    pub fn own_kind(&self, name: &str) -> Option<Kind> {
        self.kinds.get(name).copied()
    }

    pub fn kind(&self, name: &str) -> Option<Kind> {
        self.kinds
            .get(name)
            .copied()
            .or_else(|| GLOBAL_KINDS.get(name).copied())
    }

    pub fn enum_name(&self, name: &str) -> Option<&'static str> {
        self.enums.get(name).copied()
    }

    pub fn token_enum(&self, name: &str) -> super::values::TokenEnum {
        self.enum_name(name)
            .map(|enum_name| (enum_name, self.token_indexed(name)))
    }

    pub fn token_indexed(&self, name: &str) -> bool {
        let Some(items) = self.enum_name(name).and_then(crate::enums::enum_items) else {
            return false;
        };
        match self.defaults.get(name) {
            Some(PropVal::Token(token)) => !items.iter().any(|(_, value)| value == token),
            _ => false,
        }
    }
}

const EXTRA_KINDS: [(&str, Kind); 3] = [
    ("Ground", Kind::Blob),
    ("FoliageCells", Kind::Blob),
    ("TextureId", Kind::Content),
];

static GLOBAL_KINDS: LazyLock<HashMap<&'static str, Kind>> = LazyLock::new(|| {
    let mut kinds = HashMap::new();
    for descriptor in ReflectionRegistry::standard().classes() {
        if let Some(schema) = schema(descriptor.id) {
            for (name, kind) in &schema.kinds {
                kinds.entry(*name).or_insert(*kind);
            }
        }
    }
    kinds
});

static SCHEMAS: LazyLock<RwLock<HashMap<ClassId, &'static ClassSchema>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

pub(crate) fn schema(class: ClassId) -> Option<&'static ClassSchema> {
    if let Some(found) = SCHEMAS.read().ok()?.get(&class) {
        return Some(found);
    }
    let built: &'static ClassSchema = Box::leak(Box::new(ClassSchema::build(class)));
    let mut cell = SCHEMAS.write().ok()?;
    Some(*cell.entry(class).or_insert(built))
}

static SERVICE_RECORDS: LazyLock<HashMap<ClassId, crate::place::Record>> = LazyLock::new(|| {
    let world = crate::world::World::new_with_context(crate::datamodel::RuntimeContext::Studio);
    let arena = world.instances();
    arena
        .iter()
        .filter(|node| node.parent == Some(world.data_model.root))
        .map(|node| (node.class, crate::place::record_for(node)))
        .collect()
});

fn default_props(class: ClassId) -> PropMap {
    if let Some(record) = SERVICE_RECORDS.get(&class) {
        let mut props = to_prop_record(record, ReflectionRegistry::standard()).props;
        for name in SPECIAL_PROPS {
            props.remove(name);
        }
        return props;
    }
    let mut arena = InstanceArena::new();
    let id = arena.allocate(class, class.name(), InstanceComponent::None);
    let component = fresh_component(class, id);
    if let Some(node) = arena.get_mut(id) {
        node.component = component;
    }
    let record = crate::place::record_for(arena.get(id).expect("just allocated"));
    let mut props = to_prop_record(&record, ReflectionRegistry::standard()).props;
    for name in SPECIAL_PROPS {
        props.remove(name);
    }
    props
}

pub(crate) fn fresh_component(
    class: ClassId,
    _id: crate::instance::InstanceId,
) -> InstanceComponent {
    if class == ClassId::Object {
        InstanceComponent::Object(Default::default())
    } else {
        crate::world::default_component(class).unwrap_or(InstanceComponent::None)
    }
}

pub(crate) fn same_bits(a: &PropVal, b: &PropVal) -> bool {
    fn floats(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
    }
    match (a, b) {
        (PropVal::Float(a), PropVal::Float(b)) => a.to_bits() == b.to_bits(),
        (PropVal::Double(a), PropVal::Double(b)) => a.to_bits() == b.to_bits(),
        (PropVal::Color(a), PropVal::Color(b)) | (PropVal::Vector3(a), PropVal::Vector3(b)) => {
            floats(a, b)
        }
        (PropVal::Vector2(a), PropVal::Vector2(b)) => floats(a, b),
        (PropVal::UDim2 { x: ax, y: ay }, PropVal::UDim2 { x: bx, y: by }) => {
            floats(&[ax.0, ay.0], &[bx.0, by.0]) && ax.1 == bx.1 && ay.1 == by.1
        }
        (
            PropVal::Transform {
                position: ap,
                rotation: ar,
            },
            PropVal::Transform {
                position: bp,
                rotation: br,
            },
        ) => floats(ap, bp) && floats(ar, br),
        (PropVal::PhysicalProperties(Some(a)), PropVal::PhysicalProperties(Some(b))) => {
            floats(a, b)
        }
        (PropVal::Blob(a), PropVal::Blob(b)) => std::sync::Arc::ptr_eq(a, b) || a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_class_has_schema_with_unambiguous_names() {
        for descriptor in ReflectionRegistry::standard().classes() {
            let schema = schema(descriptor.id).unwrap();
            let mut seen = std::collections::HashSet::new();
            for name in schema.defaults.keys() {
                let public = schema.public_name(name);
                assert!(
                    seen.insert(public),
                    "{}: two properties are written as {public}",
                    descriptor.name
                );
                assert_eq!(
                    schema.codec_name(public),
                    Some(*name),
                    "{}.{public}",
                    descriptor.name
                );
                assert!(schema.kind(name).is_some());
            }
        }
        let object = schema(ClassId::Object).unwrap();
        assert_eq!(object.public_name("LocalTransform"), "LocalTransform");
    }
}
