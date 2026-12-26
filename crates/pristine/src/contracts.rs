//! Local content contracts. Asset identifiers stay decimal strings to preserve every digit.
use super::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub enum AssetKind {
    ImageAsset,
    SoundAsset,
    MeshAsset,
}

impl AssetKind {
    pub(crate) const ALL: [Self; 3] = [Self::ImageAsset, Self::SoundAsset, Self::MeshAsset];
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::ImageAsset => "ImageAsset",
            Self::SoundAsset => "SoundAsset",
            Self::MeshAsset => "MeshAsset",
        }
    }
    pub(crate) fn named(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == s)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Scene {
    pub path: Vec<String>,
    pub class: HandleClass,
    pub result: Type,
}

impl Scene {
    pub fn check(&self, realm: packages::Realm, span: Span) -> Result<()> {
        match self.path[0].as_str() {
            "Workspace" | "ReplicatedStorage" | "ReplicatedFirst" => (),
            "ServerStorage" | "ServerScriptService" if realm == packages::Realm::Server => (),
            service => {
                return Err(error(
                    "E0260",
                    span,
                    format!("scene service {service} is inaccessible in {realm:?} realm"),
                ))
            }
        }
        bindings::lookup(self.class.name(), "ClassName", "read")
            .and_then(|b| b.check_ordinary(realm))
            .map_err(|why| error("E0260", span, why))
    }

    pub fn emit(&self) -> String {
        let path = self
            .path
            .iter()
            .map(|s| strings::luau_literal(s))
            .collect::<Vec<_>>()
            .join(", ");
        format!("lookupScene({{{path}}}, \"{}\")", self.class.name())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    kind: AssetKind,
    id: String,
}

#[derive(Debug, Default)]
pub(crate) struct Assets(BTreeMap<String, (AssetKind, String)>);

impl Assets {
    fn load(root: &Path) -> std::result::Result<Self, String> {
        let path = root.join("assets.json");
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let entries: Vec<Entry> =
            serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut assets = Self::default();
        let mut kinds = BTreeMap::new();
        for entry in entries {
            if entry.name.trim().is_empty()
                || entry.id.starts_with('0')
                || entry.id.parse::<u64>().is_err()
                || !entry.id.bytes().all(|c| c.is_ascii_digit())
            {
                return Err(format!(
                    "invalid asset name or positive decimal ID in {}",
                    path.display()
                ));
            }
            if kinds
                .insert(entry.id.clone(), entry.kind)
                .is_some_and(|k| k != entry.kind)
            {
                return Err(format!("conflicting asset kinds for ID {}", entry.id));
            }
            if assets
                .0
                .insert(
                    entry.name.clone(),
                    (entry.kind, format!("rbxassetid://{}", entry.id)),
                )
                .is_some()
            {
                return Err(format!("duplicate manifest asset {:?}", entry.name));
            }
        }
        Ok(assets)
    }

    pub fn resolve(module: &mut Module, root: Option<&Path>) -> Result<Self> {
        if !module.has_asset_types {
            return Ok(Self::default());
        }
        let source = module.functions.iter().find_map(|f| {
            let expr = f.body.value.as_ref()?;
            matches!(expr.kind, ExprKind::Asset(..)).then_some((expr.span, &f.source))
        });
        let diagnostic = |why: String| match source {
            Some((span, file)) => error("E0261", span, why).at(file),
            None => error("E0261", Span { start: 0, end: 0 }, why),
        };
        let Some(root) = root else {
            if source.is_none() {
                return Ok(Self::default());
            }
            return Err(diagnostic(
                "asset types require a project asset manifest (assets.json)".into(),
            ));
        };
        if source.is_none() && !root.join("assets.json").exists() {
            return Ok(Self::default());
        }
        let assets = Self::load(root).map_err(diagnostic)?;
        for f in &mut module.functions {
            let Some(expr) = f.body.value.as_deref_mut() else {
                continue;
            };
            let ExprKind::Asset(kind, key, uri) = &mut expr.kind else {
                continue;
            };
            let diag = |why: String| error("E0261", expr.span, why).at(&f.source);
            let (actual, value) = assets
                .0
                .get(key)
                .ok_or_else(|| diag(format!("unknown manifest asset {key:?}")))?;
            if actual != kind {
                return Err(diag(format!(
                    "manifest asset {key:?} is {actual:?}, expected {kind:?}"
                )));
            }
            uri.clone_from(value);
        }
        Ok(assets)
    }

    pub fn valid(&self, kind: AssetKind, uri: &str) -> bool {
        self.0.values().any(|(k, u)| *k == kind && u == uri)
    }

    pub fn luau(&self, needs_guard: impl Fn(&str) -> bool) -> String {
        use std::fmt::Write;
        let mut prelude = String::new();
        for kind in AssetKind::ALL {
            let name = kind.name();
            let values: BTreeSet<_> = self
                .0
                .values()
                .filter(|(k, _)| *k == kind)
                .map(|(_, u)| strings::luau_literal(u))
                .collect();
            let literals = values.iter().cloned().collect::<Vec<_>>();
            let ty = if literals.is_empty() {
                "never".into()
            } else {
                literals.join(" | ")
            };
            writeln!(prelude, "type {name} = {ty}").unwrap();
            if !needs_guard(&format!("valid{name}")) {
                continue;
            }
            let entries = literals
                .iter()
                .map(|v| format!("[{v}] = true"))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(prelude, "local allowed{name}: {{[string]: boolean}} = {{{entries}}}\nlocal function valid{name}(v: any): boolean return type(v) == 'string' and allowed{name}[v] == true end").unwrap();
        }
        prelude
    }
}

impl Function {
    pub(crate) fn scene(&self) -> Option<(&Scene, Span)> {
        let expr = self.body.value.as_ref()?;
        if let ExprKind::Scene(scene) = &expr.kind {
            Some((scene, expr.span))
        } else {
            None
        }
    }
}
