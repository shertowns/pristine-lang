//! Full Studio declarations. These describe the native API and its access
//! restrictions. They never add grants to the audited Engine adapters.
pub use super::schema::{Api, Class, Enum, EnumItem, Kind, Member, Parameter, TypeRef};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;

impl TypeRef {
    pub fn display(&self) -> String {
        match self.category.as_str() {
            "Enum" => format!("Enum.{}", self.name),
            "Class" => format!("Roblox.{}", self.name),
            _ => self.name.clone(),
        }
    }

    pub fn variadic(&self) -> bool {
        self.category == "Group" && self.name == "Tuple"
    }

    pub fn void(&self) -> bool {
        self.category == "Primitive" && self.name == "null"
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Read,
    Write,
    Call,
    Connect,
    Install,
}

impl Access {
    pub fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Call => "call",
            Self::Connect => "connect",
            Self::Install => "install",
        }
    }
}

impl Member {
    /// Methods that register a callback own their result just like an event
    /// subscription. A raw connection supplied by the host is still borrowed.
    pub(crate) fn returns_connection(&self) -> bool {
        self.kind == Kind::Function
            && matches!(self.returns.as_slice(), [t] if t.category == "DataType" && t.name == "RBXScriptConnection")
    }

    pub fn accesses(&self) -> &'static [Access] {
        use Access::*;
        match self.kind {
            Kind::Property => &[Read, Write],
            Kind::Function => &[Call],
            Kind::Event => &[Connect],
            Kind::Callback => &[Install],
        }
    }

    pub fn security(&self, access: Access) -> &str {
        let selection = match access {
            Access::Read => &self.security["Read"],
            Access::Write => &self.security["Write"],
            _ => &self.security,
        };
        selection.as_str().unwrap_or("Unknown")
    }

    pub fn yields(&self) -> bool {
        self.tags
            .iter()
            .any(|tag| matches!(tag.as_str(), "Yields" | "CanYield"))
    }

    // Ordinary scripts have no PluginSecurity or RobloxScriptSecurity grants.
    // "Hidden" alone concerns Studio's inspector, not script access.
    pub fn restriction(&self, access: Access) -> Option<&str> {
        self.restriction_for(access, false)
    }

    pub fn plugin_restriction(&self, access: Access) -> Option<&str> {
        self.restriction_for(access, true)
    }

    pub(super) fn restriction_for(&self, access: Access, plugin: bool) -> Option<&str> {
        if !self.accesses().contains(&access) {
            return Some("wrong member kind");
        }
        let security = self.security(access);
        if security != "None" && !(plugin && security == "PluginSecurity") {
            return Some(security);
        }
        if self.tags.iter().any(|t| t == "NotScriptable") {
            return Some("NotScriptable");
        }
        if access == Access::Write && self.tags.iter().any(|t| t == "ReadOnly") {
            return Some("ReadOnly");
        }
        if access == Access::Read && self.tags.iter().any(|t| t == "WriteOnly") {
            return Some("WriteOnly");
        }
        if access == Access::Call
            && !self.returns_connection()
            && self.returns.iter().any(|t| {
                t.category == "DataType" && t.name.trim_end_matches('?') == "RBXScriptConnection"
            })
        {
            return Some("unsupported optional or tuple connection ownership");
        }
        self.capabilities_for(access).find(|c| {
            matches!(*c, "InternalTest" | "Assistant" | "RemoteCommand")
                || !plugin && *c == "PluginOrOpenCloud"
        })
    }

    pub fn access_capabilities(&self, access: Access) -> &Value {
        match access {
            Access::Read => &self.capabilities["Read"],
            Access::Write => &self.capabilities["Write"],
            _ => &self.capabilities,
        }
    }

    pub(super) fn capabilities_for(&self, access: Access) -> impl Iterator<Item = &str> {
        self.access_capabilities(access)
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    }

    pub fn variadic(&self) -> bool {
        self.parameters.last().is_some_and(|p| p.ty.variadic())
    }
}

impl Class {
    pub fn service(&self) -> bool {
        self.tags.iter().any(|t| t == "Service")
    }

    pub fn creatable(&self) -> bool {
        !self.service() && !self.tags.iter().any(|t| t == "NotCreatable")
    }
}

impl Api {
    pub fn class(&self, name: &str) -> Option<&Class> {
        self.classes
            .binary_search_by_key(&name, |c| c.name.as_str())
            .ok()
            .map(|i| &self.classes[i])
    }

    pub fn family(&self, name: &str) -> Option<&Enum> {
        self.enums
            .binary_search_by_key(&name, |e| e.name.as_str())
            .ok()
            .map(|i| &self.enums[i])
    }

    pub fn ancestors(&self, name: &str) -> impl Iterator<Item = &Class> {
        std::iter::successors(self.class(name), |class| self.class(&class.superclass))
            .take(self.classes.len())
    }

    /// Nearest declaration wins, even if it is more restricted than its ancestor.
    pub fn lookup(&self, receiver: &str, name: &str) -> Option<(&Class, &Member)> {
        self.ancestors(receiver).find_map(|class| {
            let i = class
                .members
                .binary_search_by_key(&name, |m| m.name.as_str())
                .ok()?;
            Some((class, &class.members[i]))
        })
    }

    pub fn members(&self, receiver: &str) -> BTreeMap<&str, (&Class, &Member)> {
        let mut rows = BTreeMap::new();
        for class in self.ancestors(receiver) {
            for member in &class.members {
                rows.entry(member.name.as_str()).or_insert((class, member));
            }
        }
        rows
    }

    pub fn require_class(&self, name: &str) -> Result<&Class, String> {
        self.class(name).ok_or_else(|| {
            let mut msg = format!("unknown Roblox class {name:?}");
            if let Some(found) = self
                .classes
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(name))
            {
                msg.push_str(&format!(" (did you mean {:?}?)", found.name));
            }
            msg
        })
    }
}

/// The compiler's immutable API snapshot, embedded unless explicitly overridden.
pub fn embedded() -> &'static Api {
    if let Some(selected) = super::source::snapshot() {
        return &selected.api;
    }
    static API: OnceLock<Api> = OnceLock::new();
    API.get_or_init(|| {
        serde_json::from_slice(include_bytes!(concat!(env!("OUT_DIR"), "/catalog.json")))
            .expect("generated Roblox API catalog")
    })
}
