//! Static cleanup bounds, carried unchanged through package signatures.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerKind {
    Scope,
    Connection,
    Task(u16),
    Token {
        module: usize,
        declaration: usize,
        asynchronous: bool,
        context: Context,
        effects: u16,
    },
}

impl OwnerKind {
    pub(crate) fn mask(effects: &Effects) -> u16 {
        Effect::ALL.iter().enumerate().fold(0, |mask, (i, effect)| {
            mask | ((effects.contains(effect) as u16) << i)
        })
    }

    pub(crate) fn contract(self) -> EffectContract {
        let effects: Effects = match self {
            Self::Connection => [Effect::Writes].into(),
            Self::Scope => [Effect::Reads, Effect::Writes].into(),
            Self::Task(mask) | Self::Token { effects: mask, .. } => Effect::ALL
                .into_iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, e)| e)
                .collect(),
        };
        let mut effects = effects;
        if self.close_only() {
            effects.insert(Effect::Yields);
        }
        EffectContract {
            context: match self {
                Self::Token { context, .. } => context,
                Self::Task(_) => Context::Serial,
                Self::Scope | Self::Connection => Context::NoYield,
            },
            authority: effects.clone(),
            invocation: effects,
        }
    }

    pub(crate) fn abi_tag(self) -> String {
        match self {
            Self::Connection => "'connection'".into(),
            Self::Scope => "-1".into(),
            Self::Token {
                module,
                declaration,
                ..
            } => format!("'{module}.{declaration}'"),
            Self::Task(mask) => mask.to_string(),
        }
    }

    pub(crate) fn close_only(self) -> bool {
        matches!(
            self,
            Self::Task(_)
                | Self::Token {
                    asynchronous: true,
                    ..
                }
        )
    }
}

/// Token destructor fields can hold completions, but cannot own a scope or receiver. Preserve that distinction
/// through payloads so channels can admit tokens without admitting ownership cycles.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Ownership {
    Copyable,
    Token,
    OtherOwner,
}

pub(crate) fn ownership(
    ty: Type,
    applied: &[Applied],
    declarations: &std::collections::HashMap<usize, Declaration>,
) -> Ownership {
    classify(
        ty,
        applied,
        &|id| declarations.get(&id),
        &mut Default::default(),
    )
}

fn classify<'a>(
    ty: Type,
    applied: &[Applied],
    decls: &impl Fn(usize) -> Option<&'a Declaration>,
    seen: &mut std::collections::HashSet<usize>,
) -> Ownership {
    use Ownership::*;
    match ty {
        Type::Owner(OwnerKind::Token { .. }) => Token,
        Type::Owner(_) | Type::Engine(HandleClass::OwnedInstance) => OtherOwner,
        Type::Applied(id) => match &applied[id] {
            Applied::Atom(t) | Applied::Set(t) | Applied::Array(t) | Applied::Option(t) => {
                classify(*t, applied, decls, seen)
            }
            Applied::Map(k, v) | Applied::Result(k, v) => {
                classify(*k, applied, decls, seen).max(classify(*v, applied, decls, seen))
            }
            Applied::Tuple(ts) => ts
                .iter()
                .map(|t| classify(*t, applied, decls, seen))
                .max()
                .unwrap_or(Copyable),
            Applied::Endpoint(kind, _, one) if *kind != channels::Kind::Sender || *one => {
                OtherOwner
            }
            Applied::Completion(_)
            | Applied::Admission(_)
            | Applied::Outcome(_)
            | Applied::Endpoint(..)
            | Applied::Callable(_) => Copyable,
        },
        Type::Nominal(id) if decls(id).is_some_and(|d| d.resource) => OtherOwner,
        Type::Nominal(id) if seen.insert(id) => decls(id).map_or(Copyable, |d| match &d.shape {
            Shape::Record(fields) => fields
                .iter()
                .map(|(_, t)| classify(*t, applied, decls, seen))
                .max()
                .unwrap_or(Copyable),
            Shape::Enum(variants) => variants
                .iter()
                .flat_map(|(_, fields)| fields)
                .map(|(_, t)| classify(*t, applied, decls, seen))
                .max()
                .unwrap_or(Copyable),
        }),
        _ => Copyable,
    }
}

pub(crate) fn is_affine(
    ty: Type,
    applied: &[Applied],
    declarations: &std::collections::HashMap<usize, Declaration>,
) -> bool {
    ownership(ty, applied, declarations) != Ownership::Copyable
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub acquired: usize,
    pub released: usize,
    pub transferred: usize,
}

impl Module {
    pub(super) fn is_owned_record(&self, ty: Type) -> bool {
        let Type::Nominal(id) = ty else { return false };
        matches!(
            self.declarations.get(id).map(|d| &d.shape),
            Some(Shape::Record(_))
        ) && classify(
            ty,
            &self.applied,
            &|id| self.declarations.get(id),
            &mut Default::default(),
        ) != Ownership::Copyable
    }

    /// Counts acquisitions, attempted finalizers and successful ownership transfers.
    pub fn resource_counts(&self) -> std::collections::BTreeMap<String, Counts> {
        self.resource_counts.borrow().clone()
    }
}
