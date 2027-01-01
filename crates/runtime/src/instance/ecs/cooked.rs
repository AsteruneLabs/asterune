use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::definition::{DefinitionError, Schema};
use super::schema::{
    ComponentOptions, ComponentWorld, EnumMembers, FieldDef, FieldType, FieldValue, OnDestroy,
    Replicate, StructField,
};

pub const FORMAT: u32 = 1;

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Cooked {
    format: u32,
    source: String,
    fields: Vec<CookedField>,
    options: CookedOptions,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct CookedField {
    name: String,
    #[serde(rename = "type")]
    ty: CookedType,
    default: FieldValue,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    doc: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    renamed_from: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    predicted: bool,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum CookedType {
    Number {
        min: Option<f64>,
        max: Option<f64>,
        step: Option<f64>,
    },
    Integer {
        min: Option<i64>,
        max: Option<i64>,
    },
    Boolean,
    String {
        max_length: usize,
    },
    Enum {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        members: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        engine: Option<String>,
    },
    Vector2,
    Vector3,
    Color,
    UDim2,
    Transform,
    Ref {
        class: Option<String>,
        on_destroy: String,
    },
    List {
        item: Box<CookedType>,
        max_items: usize,
    },
    Map {
        key: Box<CookedType>,
        value: Box<CookedType>,
        max_items: usize,
    },
    Struct {
        fields: Vec<CookedStructField>,
    },
    Optional {
        inner: Box<CookedType>,
    },
    Buffer {
        max_bytes: usize,
    },
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
struct CookedStructField {
    name: String,
    #[serde(rename = "type")]
    ty: CookedType,
    default: FieldValue,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct CookedOptions {
    world: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    on: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replicate: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    doc: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    renamed_from: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    requires: Vec<String>,
    #[serde(default)]
    version: u32,
}

fn cook_type(ty: &FieldType) -> CookedType {
    match ty {
        FieldType::Number { min, max, step } => CookedType::Number {
            min: *min,
            max: *max,
            step: *step,
        },
        FieldType::Integer { min, max } => CookedType::Integer {
            min: *min,
            max: *max,
        },
        FieldType::Boolean => CookedType::Boolean,
        FieldType::String { max_length } => CookedType::String {
            max_length: *max_length,
        },
        FieldType::Enum(EnumMembers::Custom(members)) => CookedType::Enum {
            members: Some(members.to_vec()),
            engine: None,
        },
        FieldType::Enum(EnumMembers::Engine(name)) => CookedType::Enum {
            members: None,
            engine: Some((*name).to_owned()),
        },
        FieldType::Vector2 => CookedType::Vector2,
        FieldType::Vector3 => CookedType::Vector3,
        FieldType::Color => CookedType::Color,
        FieldType::UDim2 => CookedType::UDim2,
        FieldType::Transform => CookedType::Transform,
        FieldType::Ref { class, on_destroy } => CookedType::Ref {
            class: class.clone(),
            on_destroy: on_destroy.name().to_owned(),
        },
        FieldType::List { item, max_items } => CookedType::List {
            item: Box::new(cook_type(item)),
            max_items: *max_items,
        },
        FieldType::Map {
            key,
            value,
            max_items,
        } => CookedType::Map {
            key: Box::new(cook_type(key)),
            value: Box::new(cook_type(value)),
            max_items: *max_items,
        },
        FieldType::Struct(fields) => CookedType::Struct {
            fields: fields
                .iter()
                .map(|field| CookedStructField {
                    name: field.name.clone(),
                    ty: cook_type(&field.ty),
                    default: field.default.clone(),
                })
                .collect(),
        },
        FieldType::Optional(inner) => CookedType::Optional {
            inner: Box::new(cook_type(inner)),
        },
        FieldType::Buffer { max_bytes } => CookedType::Buffer {
            max_bytes: *max_bytes,
        },
    }
}

fn read_type(ty: CookedType) -> Result<FieldType, DefinitionError> {
    let refused = |what: String| DefinitionError(format!("the cooked schema {what}"));
    Ok(match ty {
        CookedType::Number { min, max, step } => FieldType::Number { min, max, step },
        CookedType::Integer { min, max } => FieldType::Integer { min, max },
        CookedType::Boolean => FieldType::Boolean,
        CookedType::String { max_length } => FieldType::String { max_length },
        CookedType::Enum {
            members: Some(members),
            engine: None,
        } => FieldType::Enum(EnumMembers::Custom(members.into())),
        CookedType::Enum {
            members: None,
            engine: Some(name),
        } => {
            let known = crate::enums::enum_types()
                .map(|(known, _)| known)
                .find(|known| *known == name)
                .ok_or_else(|| refused(format!("names an engine enum {name:?} there is not")))?;
            FieldType::Enum(EnumMembers::Engine(known))
        }
        CookedType::Enum { .. } => {
            return Err(refused(
                "has an enum that is neither custom nor the engine's".into(),
            ));
        }
        CookedType::Vector2 => FieldType::Vector2,
        CookedType::Vector3 => FieldType::Vector3,
        CookedType::Color => FieldType::Color,
        CookedType::UDim2 => FieldType::UDim2,
        CookedType::Transform => FieldType::Transform,
        CookedType::Ref { class, on_destroy } => FieldType::Ref {
            class,
            on_destroy: OnDestroy::from_name(&on_destroy)
                .ok_or_else(|| refused(format!("has an onDestroy {on_destroy:?}")))?,
        },
        CookedType::List { item, max_items } => FieldType::List {
            item: Box::new(read_type(*item)?),
            max_items,
        },
        CookedType::Map {
            key,
            value,
            max_items,
        } => FieldType::Map {
            key: Box::new(read_type(*key)?),
            value: Box::new(read_type(*value)?),
            max_items,
        },
        CookedType::Struct { fields } => FieldType::Struct(
            fields
                .into_iter()
                .map(|field| {
                    Ok(StructField {
                        name: field.name,
                        ty: read_type(field.ty)?,
                        default: field.default,
                    })
                })
                .collect::<Result<Vec<_>, DefinitionError>>()?
                .into(),
        ),
        CookedType::Optional { inner } => FieldType::Optional(Box::new(read_type(*inner)?)),
        CookedType::Buffer { max_bytes } => FieldType::Buffer { max_bytes },
    })
}

pub fn source_hash(source: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in source.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

pub fn cook(schema: &Schema, source_hash: &str) -> String {
    let options = &schema.options;
    let cooked = Cooked {
        format: FORMAT,
        source: source_hash.to_owned(),
        fields: schema
            .fields
            .iter()
            .map(|field| CookedField {
                name: field.name.clone(),
                ty: cook_type(&field.ty),
                default: field.default.clone(),
                doc: field.doc.clone(),
                renamed_from: field.renamed_from.clone(),
                predicted: field.predicted,
            })
            .collect(),
        options: CookedOptions {
            world: match options.world {
                ComponentWorld::Instances => "instances",
                ComponentWorld::Entities => "entities",
            }
            .to_owned(),
            on: options.on.clone(),
            replicate: options.replicate.map(|replicate| {
                match replicate {
                    Replicate::All => "all",
                    Replicate::Owner => "owner",
                    Replicate::None => "none",
                }
                .to_owned()
            }),
            doc: options.doc.clone(),
            renamed_from: options.renamed_from.clone(),
            requires: options.requires.clone(),
            version: options.version,
        },
    };
    serde_json::to_string(&cooked).expect("a cooked schema is plain data")
}

pub fn read(text: &str, source_hash: &str) -> Option<Result<Arc<Schema>, DefinitionError>> {
    let cooked: Cooked = serde_json::from_str(text).ok()?;
    if cooked.format != FORMAT || cooked.source != source_hash {
        return None;
    }
    Some((|| {
        let fields = cooked
            .fields
            .into_iter()
            .map(|field| {
                Ok(FieldDef {
                    name: field.name,
                    ty: read_type(field.ty)?,
                    default: field.default,
                    doc: field.doc,
                    renamed_from: field.renamed_from,
                    predicted: field.predicted,
                })
            })
            .collect::<Result<Vec<_>, DefinitionError>>()?;
        let options = cooked.options;
        let world = match options.world.as_str() {
            "instances" => ComponentWorld::Instances,
            "entities" => ComponentWorld::Entities,
            other => {
                return Err(DefinitionError(format!(
                    "the cooked schema has a world {other:?}"
                )));
            }
        };
        let replicate = match options.replicate.as_deref() {
            None => None,
            Some("all") => Some(Replicate::All),
            Some("owner") => Some(Replicate::Owner),
            Some("none") => Some(Replicate::None),
            Some(other) => {
                return Err(DefinitionError(format!(
                    "the cooked schema replicates to {other:?}"
                )));
            }
        };
        Ok(Arc::new(Schema {
            fields,
            options: ComponentOptions {
                world,
                on: options.on,
                replicate,
                doc: options.doc,
                renamed_from: options.renamed_from,
                requires: options.requires,
                version: options.version,
            },
        }))
    })())
}

#[cfg(test)]
mod tests {
    #[test]
    fn source_hash_is_stable() {
        assert_eq!(super::source_hash(""), "cbf29ce484222325");
        assert_eq!(super::source_hash("a"), "af63dc4c8601ec8c");
    }
}

const DESCRIBED: &str = "native";

pub fn describe(definitions: &[super::ComponentDef]) -> String {
    let described: Vec<serde_json::Value> = definitions
        .iter()
        .map(|def| {
            let schema = Schema {
                fields: def.fields.clone(),
                options: def.options.clone(),
            };
            serde_json::json!({ "name": def.name, "schema": cook(&schema, DESCRIBED) })
        })
        .collect();
    serde_json::to_string_pretty(&described).expect("plain data")
}

pub fn read_described(text: &str) -> Result<Vec<super::ComponentDef>, String> {
    let described: Vec<serde_json::Value> =
        serde_json::from_str(text).map_err(|error| error.to_string())?;
    described
        .into_iter()
        .map(|entry| {
            let name = entry["name"].as_str().ok_or("a component with no name")?;
            let schema = entry["schema"]
                .as_str()
                .ok_or("a component with no schema")?;
            let schema = read(schema, DESCRIBED)
                .ok_or_else(|| format!("{name}: a schema of another format"))?
                .map_err(|error| format!("{name}: {}", error.0))?;
            Ok(schema.named(name))
        })
        .collect()
}

#[cfg(test)]
mod without_the_vm {
    use crate::instance::ecs::definition::{Schema, evaluate_with};
    use crate::instance::ecs::schema::{ComponentOptions, FieldDef, FieldType, FieldValue};

    #[test]
    fn cooked_schema_needs_no_vm() {
        let schema = Schema {
            fields: vec![FieldDef {
                name: "Current".into(),
                ty: FieldType::Number {
                    min: Some(0.0),
                    max: None,
                    step: None,
                },
                default: FieldValue::Float(100.0),
                doc: String::new(),
                renamed_from: Vec::new(),
                predicted: false,
            }],
            options: ComponentOptions::default(),
        };
        let source = "return Component.define({ Current = Component.number(100, { min = 0 }) })";
        let cooked = super::cook(&schema, &super::source_hash(source));
        assert_eq!(*evaluate_with(source, Some(&cooked)).unwrap(), schema);
    }
}
