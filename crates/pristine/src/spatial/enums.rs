use super::Kind;
use std::collections::HashMap;
use std::sync::OnceLock;

// Keep Kind small. Existing public variants retain their identities, and
// newly shipped Roblox families need no handwritten Rust variants.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EnumId(u32);

struct Family {
    name: &'static str,
    items: HashMap<&'static str, i32>,
    codes: Vec<i32>,
}

fn families() -> &'static [Family] {
    static FAMILIES: OnceLock<Vec<Family>> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        let mut families = Vec::new();
        for line in crate::bindings::source::enum_index().lines() {
            let mut fields = line.split_ascii_whitespace();
            let first = fields.next().expect("empty enum catalog row");
            if first == "enum" {
                families.push(Family {
                    name: fields.next().unwrap(),
                    codes: Vec::new(),
                    items: HashMap::new(),
                });
            } else {
                let family = families.last_mut().expect("enum item without family");
                let code = first.parse().expect("invalid enum code");
                family.codes.push(code);
                family.items.insert(fields.next().unwrap(), code);
                for alias in fields {
                    family.items.entry(alias).or_insert(code);
                }
            }
        }
        families
    })
}

impl EnumId {
    pub(super) fn named(s: &str) -> Option<Self> {
        families()
            .binary_search_by_key(&s, |f| f.name)
            .ok()
            .map(|id| Self(id as u32))
    }

    pub(super) fn name(self) -> &'static str {
        match families()[self.0 as usize].name {
            // Roblox has both a Font value type and an unrelated Font enum.
            "Font" => "Enum.Font",
            name => name,
        }
    }
}

impl Kind {
    fn family(self) -> Option<&'static Family> {
        let id = match self {
            Self::GeneratedEnum(id) => id,
            _ if self.is_enum() => EnumId::named(self.name())?,
            _ => return None,
        };
        families().get(id.0 as usize)
    }

    pub(crate) fn enum_code(self, name: &str) -> Option<i32> {
        self.family()?.items.get(name).copied()
    }

    pub(crate) fn has_enum_code(self, code: i32) -> bool {
        self.family()
            .is_some_and(|family| family.codes.contains(&code))
    }

    pub(crate) fn default_enum_code(self) -> i32 {
        self.family()
            .and_then(|f| f.codes.first())
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn enum_codes(self) -> Vec<i32> {
        self.family().map(|f| f.codes.clone()).unwrap_or_default()
    }
}
