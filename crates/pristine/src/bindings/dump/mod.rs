//! A local Studio dump is a distinct wire format from the compiler catalog.
//! Keep the conversion identical for a Cargo override and an installed CLI.
use super::schema::{Api, Class, Enum, EnumItem, Kind, Member, Parameter, TypeRef};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

mod index;
#[cfg(test)]
mod tests;

const MAX_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const PINS: &str = include_str!("../../../bindings/pins.json");
type Result<T> = std::result::Result<T, String>;

#[derive(Deserialize)]
struct Pins {
    build: String,
    full: String,
    reviewed: String,
}

pub(super) struct Snapshot {
    pub(super) api: Api,
    pub(super) properties: String,
    pub(super) enums: String,
}

pub(super) fn load(path: &Path) -> Result<Snapshot> {
    let mut raw = Vec::new();
    File::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut raw))
        .map_err(|e| format!("cannot read Roblox API dump {}: {e}", path.display()))?;
    if raw.len() as u64 > MAX_BYTES {
        return Err("Roblox dump too large (maximum 64 MiB)".into());
    }
    extract(&raw).map_err(|e| format!("Roblox API extraction failed for {}: {e}", path.display()))
}

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_'))
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn text<'a>(record: &'a Value, key: &str) -> Result<&'a str> {
    record[key]
        .as_str()
        .ok_or_else(|| format!("expected a string for {key}"))
}

fn list<'a>(record: &'a Value, key: &str) -> Result<&'a [Value]> {
    record[key]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("expected a list for {key}"))
}

fn declarations<'a>(record: &'a Value, key: &str) -> Result<Vec<(&'a str, &'a Value)>> {
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for row in list(record, key)? {
        let name = text(row, "Name")?;
        // Native member names may contain spaces and punctuation.
        if name.is_empty() || (key != "Members" && !identifier(name)) {
            return Err(format!("invalid name in {key}: {name:?}"));
        }
        if !seen.insert(name) {
            return Err(format!("duplicate name in {key}: {name:?}"));
        }
        rows.push((name, row));
    }
    // Enum items retain Studio order, including the precedence of aliases.
    if key != "Items" {
        rows.sort_unstable_by_key(|&(name, _)| name);
    }
    Ok(rows)
}

fn tags(record: &Value) -> Result<(Vec<String>, Vec<Value>)> {
    let mut flags = Vec::new();
    let mut metadata = Vec::new();
    if record.get("Tags").is_some() {
        for entry in list(record, "Tags")? {
            match entry {
                Value::String(flag) => flags.push(flag.clone()),
                Value::Object(_) => metadata.push(entry.clone()),
                _ => return Err(format!("invalid tags for {}", record["Name"])),
            }
        }
    }
    Ok((flags, metadata))
}

fn family((name, row): (&str, &Value)) -> Result<Enum> {
    let (tags, tag_metadata) = tags(row)?;
    let mut items = Vec::new();
    for (item, raw) in declarations(row, "Items")? {
        let value = raw["Value"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| format!("invalid enum code for {name}.{item}"))?;
        let legacy_names = raw
            .get("LegacyNames")
            .map(Vec::<String>::deserialize)
            .transpose()
            .map_err(|_| format!("invalid legacy names for {name}.{item}"))?
            .unwrap_or_default();
        let (tags, tag_metadata) = self::tags(raw)?;
        items.push(EnumItem {
            name: item.into(),
            value,
            legacy_names,
            tags,
            tag_metadata,
        });
    }
    Ok(Enum {
        name: name.into(),
        tags,
        tag_metadata,
        items,
    })
}

fn valid_caps(caps: &Value, kind: Kind) -> bool {
    let group = |v: &Value| {
        v.as_array()
            .is_some_and(|xs| xs.iter().all(|x| x.as_str().is_some_and(identifier)))
    };
    if kind == Kind::Property {
        caps.as_object().is_some_and(|map| {
            map.iter()
                .all(|(k, v)| matches!(k.as_str(), "Read" | "Write") && group(v))
        })
    } else {
        group(caps)
    }
}

struct References<'a> {
    enums: HashSet<&'a str>,
    // The local standard dump can refer to an omitted class. Keep it opaque.
    // The pinned Full dump must be self-contained.
    classes: Option<HashSet<&'a str>>,
}

impl References<'_> {
    fn ty(&self, raw: &Value) -> Result<TypeRef> {
        let name = text(raw, "Name")?;
        let base = name.strip_suffix('?').unwrap_or(name);
        let category = text(raw, "Category")?;
        if !identifier(base)
            || !matches!(
                category,
                "Class" | "Primitive" | "Enum" | "Group" | "DataType"
            )
        {
            return Err(format!("invalid Roblox type: {category} {name:?}"));
        }
        if category == "Enum" && !self.enums.contains(base)
            || category == "Class" && self.classes.as_ref().is_some_and(|c| !c.contains(base))
        {
            return Err(format!("unknown Roblox {category} reference: {name:?}"));
        }
        Ok(TypeRef {
            name: name.into(),
            category: category.into(),
        })
    }

    fn member(&self, (name, row): (&str, &Value)) -> Result<Member> {
        let kind = match text(row, "MemberType")? {
            "Property" => Kind::Property,
            "Event" => Kind::Event,
            "Callback" => Kind::Callback,
            "Function" => Kind::Function,
            other => return Err(format!("unknown Roblox member kind: {other:?}")),
        };
        let security = &row["Security"];
        if row
            .get("Capabilities")
            .is_some_and(|v| !valid_caps(v, kind))
        {
            return Err(format!("invalid capabilities for {name}"));
        }
        let (tags, tag_metadata) = tags(row)?;
        let mut member = Member {
            name: name.into(),
            kind,
            security: security.clone(),
            thread_safety: row
                .get("ThreadSafety")
                .map(|_| text(row, "ThreadSafety"))
                .transpose()?
                .unwrap_or("Unknown")
                .into(),
            parameters: Vec::new(),
            returns: Vec::new(),
            value_type: None,
            tags,
            tag_metadata,
            default: row["Default"].clone(),
            capabilities: row["Capabilities"].clone(),
            category: row["Category"].clone(),
            serialization: row["Serialization"].clone(),
            simulation_access: row["SimulationAccess"].clone(),
            release_state: row["ReleaseState"].clone(),
        };
        if kind == Kind::Property {
            if !security["Read"].is_string() || !security["Write"].is_string() {
                return Err(format!("invalid property security for {name}"));
            }
            member.value_type = Some(self.ty(&row["ValueType"])?);
            return Ok(member);
        }
        if !security.is_string() {
            return Err(format!("invalid {kind:?} security for {name}"));
        }
        for parameter in list(row, "Parameters")? {
            let default = parameter.get("Default");
            if default.is_some_and(|value| {
                !(value.is_number() || value.is_boolean() || value.is_string())
            }) {
                return Err(format!("invalid parameter default for {name}"));
            }
            member.parameters.push(Parameter {
                name: text(parameter, "Name")?.into(),
                ty: self.ty(&parameter["Type"])?,
                default: default.cloned(),
            });
        }
        if kind != Kind::Event {
            match &row["ReturnType"] {
                Value::Array(types) => {
                    for ty in types {
                        member.returns.push(self.ty(ty)?);
                    }
                }
                ty => member.returns.push(self.ty(ty)?),
            }
        }
        Ok(member)
    }
}

fn check_parents(classes: &[Class]) -> Result<()> {
    let parents: HashMap<_, _> = classes
        .iter()
        .map(|c| (c.name.as_str(), c.superclass.as_str()))
        .collect();
    let mut checked = HashSet::new();
    let mut path = HashSet::new();
    for mut name in parents.keys().copied() {
        while name != "<<<ROOT>>>" && !checked.contains(name) {
            if !path.insert(name) {
                return Err(format!("inheritance cycle at {name}"));
            }
            name = parents
                .get(name)
                .ok_or_else(|| format!("unknown superclass {name}"))?;
        }
        checked.extend(path.drain());
    }
    Ok(())
}

fn extract(raw: &[u8]) -> Result<Snapshot> {
    let pins: Pins = serde_json::from_str(PINS).expect("Studio catalog pins");
    extract_with_pins(raw, pins)
}

fn extract_with_pins(raw: &[u8], pins: Pins) -> Result<Snapshot> {
    let digest = format!("{:x}", Sha256::digest(raw));
    let full = digest == pins.full;
    let pinned = full || digest == pins.reviewed;
    let dump: Value = serde_json::from_slice(raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw))
        .map_err(|e| e.to_string())?;
    if dump["Version"].as_u64() != Some(1) {
        return Err(format!(
            "unsupported Roblox API dump version: {}",
            dump["Version"]
        ));
    }
    let classes = declarations(&dump, "Classes")?;
    let enums = declarations(&dump, "Enums")?;
    if classes.is_empty() || enums.is_empty() {
        return Err("empty Roblox API dump".into());
    }
    let refs = References {
        classes: full.then(|| classes.iter().map(|&(name, _)| name).collect()),
        enums: enums.iter().map(|&(name, _)| name).collect(),
    };
    let mut api = Api {
        build: if pinned { pins.build } else { "local".into() },
        api_sha256: digest,
        reviewed_api_sha256: pinned.then_some(pins.reviewed),
        version: 1,
        classes: Vec::with_capacity(classes.len()),
        enums: enums.into_iter().map(family).collect::<Result<_>>()?,
    };
    for (name, row) in classes {
        let (tags, tag_metadata) = tags(row)?;
        let members = declarations(row, "Members")?
            .into_iter()
            .map(|m| {
                refs.member(m)
                    .map_err(|why| format!("{name}.{}: {why}", m.0))
            })
            .collect::<Result<_>>()?;
        api.classes.push(Class {
            name: name.into(),
            superclass: text(row, "Superclass")?.into(),
            memory_category: row
                .get("MemoryCategory")
                .map(|_| text(row, "MemoryCategory"))
                .transpose()?
                .unwrap_or("")
                .into(),
            tags,
            tag_metadata,
            members,
        });
    }
    check_parents(&api.classes)?;
    Ok(Snapshot {
        properties: index::properties(&api)?,
        enums: index::enums(&api),
        api,
    })
}
