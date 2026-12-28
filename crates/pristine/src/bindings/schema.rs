//! Catalog data shared by the compiler and Cargo build script.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize, Serialize)]
pub struct Api {
    pub build: String,
    pub api_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_api_sha256: Option<String>,
    pub version: u32,
    pub classes: Vec<Class>,
    pub enums: Vec<Enum>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Class {
    pub name: String,
    pub superclass: String,
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tag_metadata: Vec<Value>,
    pub memory_category: String,
    pub members: Vec<Member>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Enum {
    pub name: String,
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tag_metadata: Vec<Value>,
    pub items: Vec<EnumItem>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct EnumItem {
    pub name: String,
    pub value: i32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legacy_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tag_metadata: Vec<Value>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Parameter {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: TypeRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct TypeRef {
    pub category: String,
    pub name: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
pub enum Kind {
    Property,
    Function,
    Event,
    Callback,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Member {
    pub name: String,
    pub kind: Kind,
    pub security: Value,
    pub thread_safety: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<Parameter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub returns: Vec<TypeRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_type: Option<TypeRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tag_metadata: Vec<Value>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub default: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub capabilities: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub category: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub serialization: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub simulation_access: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub release_state: Value,
}
