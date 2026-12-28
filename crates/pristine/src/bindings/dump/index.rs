//! Lightweight compiler indexes. Engine handles intentionally expose a smaller
//! property set than the native Roblox API; mirror bindings/extract.py here.
use super::{identifier, Api, Kind, Member, Result};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

pub(super) fn enums(api: &Api) -> String {
    let mut text = String::new();
    for family in &api.enums {
        writeln!(text, "enum {}", family.name).unwrap();
        for item in &family.items {
            write!(text, "{} {}", item.value, item.name).unwrap();
            for alias in &item.legacy_names {
                if identifier(alias) {
                    write!(text, " {alias}").unwrap();
                }
            }
            text.push('\n');
        }
    }
    text
}

fn allowed(m: &Member, access: &str) -> bool {
    m.security[access] == "None"
        && m.capabilities[access].as_array().is_none_or(|caps| {
            caps.iter().all(|cap| {
                matches!(
                    cap.as_str(),
                    Some(
                        "Basic"
                            | "UI"
                            | "Audio"
                            | "LegacySound"
                            | "AvatarAppearance"
                            | "AvatarBehavior"
                            | "Physics"
                            | "Animation"
                            | "Input"
                            | "Environment"
                            | "CSG"
                    )
                )
            })
        })
}

fn property(m: &Member) -> Option<String> {
    if m.kind != Kind::Property
        || m.tags.iter().any(|tag| {
            matches!(
                tag.as_str(),
                "Deprecated" | "NotScriptable" | "Hidden" | "WriteOnly"
            )
        })
        || !allowed(m, "Read")
    {
        return None;
    }
    let ty = m.value_type.as_ref()?;
    let (prefix, name) = match (ty.category.as_str(), ty.name.as_str()) {
        ("Primitive", name @ ("bool" | "string")) => ("", name),
        ("Primitive", "int" | "int64") => ("", "int"),
        ("Primitive", "float" | "double") => ("", "number"),
        (
            "DataType",
            name @ ("Color3" | "Vector2" | "Vector3" | "CFrame" | "UDim" | "UDim2" | "Font"),
        ) => ("", name),
        ("Enum", name) if !name.ends_with('?') => ("Enum.", name),
        _ => return None,
    };
    let writable = allowed(m, "Write") && !m.tags.iter().any(|t| t == "ReadOnly");
    Some(format!(
        "{prefix}{name} {}",
        if writable { "rw" } else { "ro" }
    ))
}

pub(super) fn properties(api: &Api) -> Result<String> {
    properties_with_max_id(api, u16::MAX.into())
}

pub(super) fn properties_with_max_id(api: &Api, max_id: usize) -> Result<String> {
    let mut text = String::new();
    let mut parents = HashMap::new();
    let mut visible = HashSet::new();
    let mut skipped = Vec::new();
    for class in &api.classes {
        let name = class.name.as_str();
        parents.insert(name, class.superclass.as_str());
        writeln!(text, "class {name} {}", class.superclass).unwrap();
        for member in &class.members {
            let key = member.name.as_str();
            if !identifier(key) {
                continue;
            }
            if let Some(spec) = property(member) {
                // PropertyId is a zero-based u16. Reject a bad override before
                // any process-wide compiler lookups can observe a partial set.
                if visible.len() > max_id {
                    return Err("property catalog exceeds u16".into());
                }
                visible.insert((name, key));
                writeln!(text, "prop {name} {key} {spec}").unwrap();
            } else {
                skipped.push((name, key));
            }
        }
    }
    // A restricted declaration shadows the inherited grant, even when the
    // superclass appears later in the dump or uses a different member kind.
    for (name, key) in skipped {
        let mut current = name;
        while let Some(&parent) = parents.get(current) {
            if visible.contains(&(parent, key)) {
                writeln!(text, "hide {name} {key}").unwrap();
                break;
            }
            current = parent;
        }
    }
    Ok(text)
}
