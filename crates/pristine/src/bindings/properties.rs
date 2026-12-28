//! Dump-driven Roblox property catalog loaded from `OUT_DIR/properties.txt`.
use crate::spatial::Kind;
use crate::Type;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PropertyId(pub u16);

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PropertyType {
    Bool,
    Int,
    Number,
    String,
    Spatial(Kind),
}

impl PropertyType {
    pub fn to_type(self) -> Type {
        match self {
            Self::Bool => Type::Bool,
            Self::Int => Type::Int,
            Self::Number => Type::Number,
            Self::String => Type::String,
            Self::Spatial(kind) => Type::Spatial(kind),
        }
    }

    pub fn needs_spatial(self) -> bool {
        matches!(self, Self::Spatial(_))
    }

    pub fn runtime_tag(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Int => "int",
            Self::Number => "number",
            Self::String => "string",
            Self::Spatial(kind) => kind.name(),
        }
    }

    pub fn is_enum(self) -> bool {
        matches!(self, Self::Spatial(kind) if kind.is_enum())
    }

    pub fn display_name(self) -> std::borrow::Cow<'static, str> {
        if self.is_enum() {
            format!("Enum.{}", self.runtime_tag().trim_start_matches("Enum.")).into()
        } else {
            self.runtime_tag().into()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertySpec {
    pub id: PropertyId,
    pub declared_on: &'static str,
    pub name: &'static str,
    pub ty: PropertyType,
    pub writable: bool,
}

struct PropertyTable {
    superclass: HashMap<&'static str, &'static str>,
    specs: Vec<PropertySpec>,
    // None masks an inherited property hidden by a more restrictive declaration.
    by_class_name: HashMap<(&'static str, &'static str), Option<PropertyId>>,
}

fn parse_type(token: &str) -> PropertyType {
    match token {
        "bool" => PropertyType::Bool,
        "int" => PropertyType::Int,
        "number" => PropertyType::Number,
        "string" => PropertyType::String,
        "Color3" => PropertyType::Spatial(Kind::Color),
        "Vector2" => PropertyType::Spatial(Kind::Vector2),
        "Vector3" => PropertyType::Spatial(Kind::Vector),
        "CFrame" => PropertyType::Spatial(Kind::Pose),
        "UDim" => PropertyType::Spatial(Kind::UDim),
        "UDim2" => PropertyType::Spatial(Kind::UDim2),
        "Font" => PropertyType::Spatial(Kind::Font),
        other => {
            let family = other
                .strip_prefix("Enum.")
                .unwrap_or_else(|| panic!("unknown property catalog type: {other}"));
            let kind = Kind::enum_family(family)
                .unwrap_or_else(|| panic!("unknown enum family in property catalog: {family}"));
            PropertyType::Spatial(kind)
        }
    }
}

fn table() -> &'static PropertyTable {
    static TABLE: OnceLock<PropertyTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut superclass = HashMap::new();
        let mut specs = Vec::new();
        let mut by_class_name = HashMap::new();
        for raw in super::source::property_index().lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&'static str> = line.split_ascii_whitespace().collect();
            match parts.as_slice() {
                ["class", name, parent] => {
                    superclass.insert(*name, *parent);
                }
                ["prop", declared_on, name, ty, mode] => {
                    let id = PropertyId(
                        u16::try_from(specs.len()).expect("property catalog exceeds u16"),
                    );
                    let writable = match *mode {
                        "rw" => true,
                        "ro" => false,
                        other => panic!("invalid property mode {other}"),
                    };
                    specs.push(PropertySpec {
                        id,
                        declared_on,
                        name,
                        ty: parse_type(ty),
                        writable,
                    });
                    by_class_name.insert((*declared_on, *name), Some(id));
                }
                ["hide", declared_on, name] => {
                    by_class_name.insert((*declared_on, *name), None);
                }
                _ => panic!("malformed property catalog line: {line}"),
            }
        }
        PropertyTable {
            superclass,
            specs,
            by_class_name,
        }
    })
}

fn ancestors<'a>(tbl: &'static PropertyTable, class: &'a str) -> impl Iterator<Item = &'a str> {
    let mut next = Some(class);
    let mut hops = 0;
    std::iter::from_fn(move || {
        let current = next.filter(|&c| c != "<<<ROOT>>>" && hops < tbl.superclass.len())?;
        hops += 1;
        next = tbl.superclass.get(current).copied();
        Some(current)
    })
}

/// Look up a Roblox property by receiver class (walking its superclass chain).
pub fn lookup(class: &str, name: &str) -> Option<&'static PropertySpec> {
    let tbl = table();
    ancestors(tbl, class)
        .find_map(|current| tbl.by_class_name.get(&(current, name)))
        .and_then(|id| id.map(get))
}

pub fn get(id: PropertyId) -> &'static PropertySpec {
    &table().specs[usize::from(id.0)]
}

pub fn all() -> &'static [PropertySpec] {
    &table().specs
}

/// True if `class` equals `ancestor` or inherits from `ancestor` in the dump catalog.
pub fn is_a(class: &str, ancestor: &str) -> bool {
    class == ancestor || ancestors(table(), class).any(|c| c == ancestor)
}

/// Sorted list of all Roblox classes present in the dump property catalog.
pub fn classes() -> Vec<&'static str> {
    let mut list: Vec<&'static str> = table().superclass.keys().copied().collect();
    list.sort_unstable();
    list
}

/// All properties (including inherited) available on `class`, sorted by name.
pub fn class_properties(class: &str) -> Option<Vec<&'static PropertySpec>> {
    let tbl = table();
    if !tbl.superclass.contains_key(class) {
        return None;
    }
    let chain: Vec<_> = ancestors(tbl, class).collect();
    let mut by_name: std::collections::BTreeMap<&'static str, &'static PropertySpec> =
        std::collections::BTreeMap::new();
    for ancestor in chain.into_iter().rev() {
        for spec in &tbl.specs {
            if spec.declared_on == ancestor {
                by_name.insert(spec.name, spec);
            }
        }
    }
    Some(
        by_name
            .into_values()
            .filter(|spec| lookup(class, spec.name).is_some())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_inherited_and_read_only_properties_from_api_dump() {
        let health = lookup("Humanoid", "Health").unwrap();
        assert_eq!(health.declared_on, "Humanoid");
        assert_eq!(health.ty, PropertyType::Number);
        assert!(health.writable);
        assert_eq!(get(health.id), health);

        let floor = lookup("Humanoid", "FloorMaterial").unwrap();
        assert_eq!(floor.ty, PropertyType::Spatial(Kind::Material));
        assert!(!floor.writable);

        let cls = lookup("Humanoid", "ClassName").unwrap();
        assert_eq!(cls.declared_on, "Object");
        assert_eq!(cls.ty, PropertyType::String);
        assert!(!cls.writable);

        let name = lookup("TextButton", "Name").unwrap();
        assert_eq!(name.declared_on, "Instance");
        assert!(name.writable);

        let visible = lookup("TextButton", "Visible").unwrap();
        assert_eq!(visible.declared_on, "GuiObject");
        assert_eq!(visible.ty, PropertyType::Bool);
        assert!(visible.writable);

        let text = lookup("TextLabel", "Text").unwrap();
        assert_eq!(text.ty, PropertyType::String);
        assert!(text.writable);

        assert!(lookup("GuiObject", "Text").is_none());
        assert!(lookup("Instance", "Sandboxed").is_none());
        assert!(lookup("Model", "LevelOfDetail").is_none());
        assert!(all().len() >= 100);
    }
}
