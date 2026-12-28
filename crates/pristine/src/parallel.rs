//! Safe data-parallel worker operations (`Parallel.map`, `Parallel.map_with`,
//! `Parallel.range`, `Parallel.range_with`).
//!
//! Workers are statically restricted to pure, frame-safe (`in frame`, zero effects)
//! computations over immutable snapshot values, keeping raw Roblox `Actor`,
//! `task.desynchronize`, and `SharedTable` primitives closed to user code.
use super::*;
use std::collections::{HashMap, HashSet};

pub const RUNTIME_LUAU: &str = include_str!("parallel.luau");
pub const ACTOR_WORKER_LUAU: &str = include_str!("parallel_actor.luau");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Map,
    MapWith,
    Range,
    RangeWith,
}

impl Op {
    pub(crate) fn named(member: &Name) -> Result<Self> {
        match member.text.as_str() {
            "map" => Ok(Self::Map),
            "map_with" => Ok(Self::MapWith),
            "range" => Ok(Self::Range),
            "range_with" => Ok(Self::RangeWith),
            _ => {
                let hint = suggest(&member.text, ["map", "map_with", "range", "range_with"]);
                Err(error(
                    "E0205",
                    member.span,
                    with_hint(
                        format!("unknown Parallel operation '{}'", member.text),
                        hint,
                    ),
                ))
            }
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Map => "map",
            Self::MapWith => "map_with",
            Self::Range => "range",
            Self::RangeWith => "range_with",
        }
    }

    pub(crate) fn arity(self) -> usize {
        match self {
            Self::Map | Self::Range => 2,
            Self::MapWith | Self::RangeWith => 3,
        }
    }

    pub(crate) fn has_shared(self) -> bool {
        matches!(self, Self::MapWith | Self::RangeWith)
    }

    pub(crate) fn is_map(self) -> bool {
        matches!(self, Self::Map | Self::MapWith)
    }
}

pub(crate) fn worker_contract() -> EffectContract {
    EffectContract {
        invocation: Effects::default(),
        authority: Effects::default(),
        context: Context::Frame,
    }
}

/// Validates that a type contains only immutable snapshot values safe to transfer
/// across Parallel Luau Actor boundaries (no live Engine handles, affine owners,
/// atoms, sets, channels, completions, closures, or open type parameters).
pub(crate) fn value_safe(
    ty: Type,
    applied: &[Applied],
    declarations: &HashMap<usize, Declaration>,
    span: Span,
) -> Result<()> {
    let mut checked = HashSet::new();
    let mut stack = Vec::new();
    check_value_safe(ty, applied, declarations, span, &mut checked, &mut stack)
}

fn check_value_safe(
    ty: Type,
    applied: &[Applied],
    declarations: &HashMap<usize, Declaration>,
    span: Span,
    checked: &mut HashSet<usize>,
    stack: &mut Vec<usize>,
) -> Result<()> {
    match ty {
        Type::Spatial(spatial::Kind::Hit) => Err(error(
            "E0224",
            span,
            "Parallel data cannot contain SpatialHit values (they retain live Engine handles)",
        )),
        Type::Int
        | Type::Number
        | Type::Refined(_)
        | Type::Bool
        | Type::String
        | Type::Bytes
        | Type::U32
        | Type::I32
        | Type::Unit
        | Type::Asset(_)
        | Type::Spatial(_) => Ok(()),
        Type::Applied(id) => match &applied[id] {
            Applied::Array(t) | Applied::Option(t) => {
                check_value_safe(*t, applied, declarations, span, checked, stack)
            }
            Applied::Result(a, b) | Applied::Map(a, b) => {
                check_value_safe(*a, applied, declarations, span, checked, stack)?;
                check_value_safe(*b, applied, declarations, span, checked, stack)
            }
            Applied::Tuple(ts) => {
                for &t in ts {
                    check_value_safe(t, applied, declarations, span, checked, stack)?;
                }
                Ok(())
            }
            Applied::Atom(_)
            | Applied::Set(_)
            | Applied::Endpoint(..)
            | Applied::Completion(_)
            | Applied::Admission(_)
            | Applied::Outcome(_)
            | Applied::Callable(_) => Err(error(
                "E0224",
                span,
                "Parallel data must be pure immutable snapshot values (no atoms, sets, channels, tasks, or closures)",
            )),
        },
        Type::Nominal(id) => {
            if stack.contains(&id) {
                return Err(error(
                    "E0224",
                    span,
                    "Parallel data requires nonrecursive snapshot types",
                ));
            }
            if checked.contains(&id) {
                return Ok(());
            }
            stack.push(id);
            if let Some(decl) = declarations.get(&id) {
                if decl.resource {
                    stack.pop();
                    return Err(error(
                        "E0224",
                        span,
                        "Parallel data cannot contain affine owned records",
                    ));
                }
                match &decl.shape {
                    Shape::Record(fields) => {
                        for (_, ft) in fields {
                            check_value_safe(*ft, applied, declarations, span, checked, stack)?;
                        }
                    }
                    Shape::Enum(variants) => {
                        for (_, fields) in variants {
                            for (_, ft) in fields {
                                check_value_safe(*ft, applied, declarations, span, checked, stack)?;
                            }
                        }
                    }
                }
            }
            stack.pop();
            checked.insert(id);
            Ok(())
        }
        Type::Roblox(_) | Type::Engine(_) | Type::Owner(_) | Type::Ui(_) | Type::Realm(_) | Type::Param(_) => {
            Err(error(
                "E0224",
                span,
                "Parallel data must be pure immutable snapshot values (no live Engine handles, owners, UI/realm handles, or open type parameters)",
            ))
        }
    }
}
