use super::*;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum OwnerOp {
    Insert,
    Take,
    TryInsert,
}

/// Each path selects a scalar leaf of the statically checked key type.
#[derive(Debug, Default, Clone)]
pub(super) struct KeyPaths(Vec<(Vec<String>, bool)>);

impl KeyPaths {
    pub fn build(
        ty: Type,
        types: &[Applied],
        declarations: &HashMap<usize, Declaration>,
        span: Span,
    ) -> Result<Self> {
        fn visit(
            ty: Type,
            types: &[Applied],
            declarations: &HashMap<usize, Declaration>,
            seen: &mut Vec<Type>,
            path: &mut Vec<String>,
            out: &mut KeyPaths,
        ) -> Option<()> {
            if seen.contains(&ty) {
                return None;
            }
            if matches!(ty, Type::Nominal(id) if declarations.get(&id).is_some_and(|d| d.resource))
            {
                return None;
            }
            seen.push(ty);
            let fields: Vec<(String, Type)> = match ty {
                Type::Engine(HandleClass::Player | HandleClass::Instance)
                | Type::Int
                | Type::U32
                | Type::I32
                | Type::String
                | Type::Bytes
                | Type::Bool => {
                    out.0.push((path.clone(), false));
                    vec![]
                }
                Type::Nominal(id) => match &declarations.get(&id)?.shape {
                    Shape::Enum(variants) if variants.iter().all(|v| v.1.is_empty()) => {
                        out.0.push((path.clone(), true));
                        vec![]
                    }
                    Shape::Record(fields) => {
                        fields.iter().map(|(n, t)| (n.text.clone(), *t)).collect()
                    }
                    _ => return None,
                },
                Type::Applied(id) => match &types[id] {
                    Applied::Tuple(ts) => ts
                        .iter()
                        .enumerate()
                        .map(|(i, t)| (i.to_string(), *t))
                        .collect(),
                    _ => return None,
                },
                _ => return None,
            };
            for (name, t) in fields {
                path.push(name);
                visit(t, types, declarations, seen, path, out)?;
                path.pop();
            }
            seen.pop();
            Some(())
        }
        let mut paths = Self::default();
        visit(
            ty,
            types,
            declarations,
            &mut vec![],
            &mut vec![],
            &mut paths,
        )
        .ok_or_else(|| error("E0220", span, "map key must implement Key"))?;
        Ok(paths)
    }
    pub fn leaves(&self) -> impl Iterator<Item = (&[String], bool)> {
        self.0.iter().map(|(p, tag)| (p.as_slice(), *tag))
    }
    pub fn luau_function(&self, ty: Type) -> String {
        let mut components = Vec::new();
        for (fields, tag) in self.leaves() {
            let mut expr = "k".to_owned();
            for f in fields {
                expr.push_str(".f_");
                expr.push_str(f);
            }
            if tag {
                expr.push_str(".tag");
            }
            components.push(expr);
        }
        if components.is_empty() {
            components.push("true".into());
        }
        format!(
            "function(k: {}): {{any}} return {{{}}} end",
            ty.luau(),
            components.join(", ")
        )
    }
    pub fn luau(&self, key: &str, ty: Type) -> String {
        format!("({})({key})", self.luau_function(ty))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Component {
    Instance(InstanceKey),
    Integer(i64),
    Bool(bool),
    Text(String),
    Bytes(Vec<u8>),
    Tag(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct InstanceKey(pub ModelInstance);
impl Eq for InstanceKey {}
impl Ord for InstanceKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.identity().cmp(&other.0.identity())
    }
}
impl PartialOrd for InstanceKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Component {
    pub fn luau(&self) -> String {
        match self {
            Self::Instance(_) => unreachable!("engine keys cannot be emitted as literals"),
            Self::Integer(n) => n.to_string(),
            Self::Bool(b) => b.to_string(),
            Self::Bytes(b) => strings::luau_bytes_literal(b),
            Self::Text(t) | Self::Tag(t) => strings::luau_literal(t),
        }
    }
}

#[derive(Clone, Debug)]
pub struct MapValue {
    pub(super) ty: Type,
    pub(super) module: Arc<()>,
    pub(super) entries: BTreeMap<Vec<Component>, Value>,
}

impl PartialEq for MapValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.module, &other.module)
            && self.ty == other.ty
            && self.entries == other.entries
    }
}
