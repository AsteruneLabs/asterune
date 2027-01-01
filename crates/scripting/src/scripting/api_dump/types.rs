use anyhow::Result;
use serde::{Deserialize, Serialize};

pub const API_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiSurface {
    pub schema: u32,
    pub generator: String,
    pub classes: Vec<ApiClass>,
    pub data_types: Vec<ApiDataType>,
    pub enums: Vec<ApiEnum>,
    pub globals: Vec<ApiGlobal>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiClass {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superclass: Option<String>,
    pub creatable: bool,
    pub service: bool,
    pub replication: String,
    pub members: Vec<ApiMember>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiDataType {
    pub name: String,
    pub constructors: Vec<ApiMember>,
    pub members: Vec<ApiMember>,
    pub operators: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiEnum {
    pub name: String,
    pub items: Vec<ApiEnumItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiEnumItem {
    pub name: String,
    pub value: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiGlobal {
    pub name: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub links_to: Option<String>,
    pub server_only: bool,
    pub client_only: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiMemberKind {
    Property,
    Method,
    Event,
    Callback,
    Function,
    Constant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiSource {
    Reflection,
    Probe,
    Vm,
    Signature,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiAttribution {
    Reflection,
    Guard,
    Universal,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiParameter {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub r#type: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiMember {
    pub name: String,
    pub kind: ApiMemberKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Vec<ApiParameter>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub returns: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias_for: Option<String>,
    pub read_only: bool,
    pub deprecated: bool,
    pub security: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    pub replicated: bool,
    pub serialized: bool,
    pub scriptable: bool,
    pub sources: Vec<ApiSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attribution: Option<ApiAttribution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_safety: Option<String>,
}

impl ApiMember {
    pub fn bare(name: impl Into<String>, kind: ApiMemberKind, source: ApiSource) -> Self {
        Self {
            name: name.into(),
            kind,
            summary: None,
            value_type: None,
            parameters: None,
            returns: None,
            default: None,
            alias_for: None,
            read_only: false,
            deprecated: false,
            security: "None".to_owned(),
            category: None,
            replicated: false,
            serialized: false,
            scriptable: true,
            sources: vec![source],
            attribution: None,
            thread_safety: None,
        }
    }
}

impl ApiSurface {
    pub fn member_count(&self) -> usize {
        self.classes
            .iter()
            .map(|class| class.members.len())
            .sum::<usize>()
            + self
                .data_types
                .iter()
                .map(|data_type| data_type.constructors.len() + data_type.members.len())
                .sum::<usize>()
            + self
                .enums
                .iter()
                .map(|r#enum| r#enum.items.len())
                .sum::<usize>()
            + self.globals.len()
    }
}

pub fn serialize_surface(surface: &ApiSurface) -> Result<String> {
    let mut json = serde_json::to_string_pretty(surface)?;
    json.push('\n');
    Ok(json)
}
