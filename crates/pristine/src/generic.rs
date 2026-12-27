//! Multi-parameter type schemes. Aliases are expanded before interning.
use super::*;

pub(super) const MAX_TYPE_PARAMS: usize = 8;

/// Each bit marks one parameter whose instantiations must be valid atom
/// payloads. Function parameter slots are local, even for interned shapes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct DataBounds(u8);

impl DataBounds {
    pub fn insert(&mut self, slot: usize) {
        self.0 |= 1 << slot;
    }
    pub fn contains(self, slot: usize) -> bool {
        self.0 & (1 << slot) != 0
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Alias {
    pub params: u8,
    pub body: Type,
    pub public: bool,
}

pub(super) fn open(ty: Type, types: &[Applied]) -> bool {
    unbound(ty, types, &[])
}

// Test the callee's parameter slots before substitution. A binding can itself
// contain a caller's type parameter, which is known in the caller's scope.
pub(super) fn unbound(ty: Type, types: &[Applied], bindings: &[Option<Type>]) -> bool {
    let unresolved = |t| unbound(t, types, bindings);
    match Applied::of(ty, types) {
        Some(
            Applied::Completion(t)
            | Applied::Admission(t)
            | Applied::Outcome(t)
            | Applied::Atom(t)
            | Applied::Set(t)
            | Applied::Endpoint(_, t, _)
            | Applied::Array(t)
            | Applied::Option(t),
        ) => unresolved(t),
        Some(Applied::Tuple(items)) => items.iter().any(|t| unresolved(*t)),
        Some(Applied::Map(a, b) | Applied::Result(a, b)) => unresolved(a) || unresolved(b),
        Some(Applied::Callable(c)) => c.params.iter().chain([&c.result]).any(|t| unresolved(*t)),
        None => {
            matches!(ty, Type::Param(i) if bindings.get(i as usize).copied().flatten().is_none())
        }
    }
}

pub(super) fn substitute(
    ty: Type,
    args: &[Type],
    types: &mut Vec<Applied>,
    span: Span,
) -> Result<Type> {
    if let Type::Param(i) = ty {
        return args
            .get(i as usize)
            .copied()
            .ok_or_else(|| error("E0201", span, "unbound type parameter"));
    }
    let Some(shape) = Applied::of(ty, types) else {
        return Ok(ty);
    };
    let shape = match shape {
        Applied::Completion(t) => Applied::Completion(substitute(t, args, types, span)?),
        Applied::Admission(t) => Applied::Admission(substitute(t, args, types, span)?),
        Applied::Outcome(t) => Applied::Outcome(substitute(t, args, types, span)?),
        Applied::Atom(t) => Applied::Atom(substitute(t, args, types, span)?),
        Applied::Set(t) => Applied::Set(substitute(t, args, types, span)?),
        Applied::Endpoint(kind, t, one) => {
            Applied::Endpoint(kind, substitute(t, args, types, span)?, one)
        }
        Applied::Callable(mut callable) => {
            for param in &mut callable.params {
                *param = substitute(*param, args, types, span)?;
            }
            callable.result = substitute(callable.result, args, types, span)?;
            Applied::Callable(callable)
        }
        Applied::Array(t) => Applied::Array(substitute(t, args, types, span)?),
        Applied::Option(t) => Applied::Option(substitute(t, args, types, span)?),
        Applied::Map(a, b) => Applied::Map(
            substitute(a, args, types, span)?,
            substitute(b, args, types, span)?,
        ),
        Applied::Tuple(items) => Applied::Tuple(
            items
                .into_iter()
                .map(|t| substitute(t, args, types, span))
                .collect::<Result<_>>()?,
        ),
        Applied::Result(a, b) => Applied::Result(
            substitute(a, args, types, span)?,
            substitute(b, args, types, span)?,
        ),
    };
    Ok(Applied::intern(types, shape))
}

pub(super) fn partial_substitute(
    ty: Type,
    args: &[Option<Type>],
    types: &mut Vec<Applied>,
) -> Type {
    if let Type::Param(i) = ty {
        return args.get(i as usize).copied().flatten().unwrap_or(ty);
    }
    let Some(shape) = Applied::of(ty, types) else {
        return ty;
    };
    let shape = match shape {
        Applied::Completion(t) => Applied::Completion(partial_substitute(t, args, types)),
        Applied::Admission(t) => Applied::Admission(partial_substitute(t, args, types)),
        Applied::Outcome(t) => Applied::Outcome(partial_substitute(t, args, types)),
        Applied::Atom(t) => Applied::Atom(partial_substitute(t, args, types)),
        Applied::Set(t) => Applied::Set(partial_substitute(t, args, types)),
        Applied::Endpoint(kind, t, one) => {
            Applied::Endpoint(kind, partial_substitute(t, args, types), one)
        }
        Applied::Callable(mut callable) => {
            for param in &mut callable.params {
                *param = partial_substitute(*param, args, types);
            }
            callable.result = partial_substitute(callable.result, args, types);
            Applied::Callable(callable)
        }
        Applied::Array(t) => Applied::Array(partial_substitute(t, args, types)),
        Applied::Option(t) => Applied::Option(partial_substitute(t, args, types)),
        Applied::Map(a, b) => Applied::Map(
            partial_substitute(a, args, types),
            partial_substitute(b, args, types),
        ),
        Applied::Tuple(items) => Applied::Tuple(
            items
                .into_iter()
                .map(|t| partial_substitute(t, args, types))
                .collect(),
        ),
        Applied::Result(a, b) => Applied::Result(
            partial_substitute(a, args, types),
            partial_substitute(b, args, types),
        ),
    };
    Applied::intern(types, shape)
}

pub(super) fn unify(
    pattern: Type,
    actual: Type,
    types: &[Applied],
    out: &mut [Option<(Type, Span)>],
    span: Span,
) {
    if let Type::Param(i) = pattern {
        if let Some(slot) = out.get_mut(i as usize) {
            if slot.is_none() {
                *slot = Some((actual, span));
            }
        }
        return;
    }
    match (Applied::of(pattern, types), Applied::of(actual, types)) {
        (Some(Applied::Array(p)), Some(Applied::Array(a)))
        | (Some(Applied::Option(p)), Some(Applied::Option(a)))
        | (Some(Applied::Set(p)), Some(Applied::Set(a)))
        | (Some(Applied::Atom(p)), Some(Applied::Atom(a)))
        | (Some(Applied::Completion(p)), Some(Applied::Completion(a)))
        | (Some(Applied::Admission(p)), Some(Applied::Admission(a)))
        | (Some(Applied::Outcome(p)), Some(Applied::Outcome(a))) => {
            unify(p, a, types, out, span);
        }
        (Some(Applied::Map(pk, pv)), Some(Applied::Map(ak, av)))
        | (Some(Applied::Result(pk, pv)), Some(Applied::Result(ak, av))) => {
            unify(pk, ak, types, out, span);
            unify(pv, av, types, out, span);
        }
        (Some(Applied::Tuple(ps)), Some(Applied::Tuple(as_))) if ps.len() == as_.len() => {
            for (p, a) in ps.into_iter().zip(as_) {
                unify(p, a, types, out, span);
            }
        }
        (Some(Applied::Callable(pc)), Some(Applied::Callable(ac)))
            if pc.params.len() == ac.params.len() =>
        {
            for (p, a) in pc.params.into_iter().zip(ac.params) {
                unify(p, a, types, out, span);
            }
            unify(pc.result, ac.result, types, out, span);
        }
        _ => {}
    }
}

fn type_matches_polymorphic(
    pattern: Type,
    actual: Type,
    types: &[Applied],
    bindings: &mut [Option<Type>; MAX_TYPE_PARAMS],
) -> bool {
    if let Type::Param(i) = pattern {
        return match bindings[i as usize] {
            Some(prev) => prev == actual,
            None => {
                bindings[i as usize] = Some(actual);
                true
            }
        };
    }
    if pattern == actual {
        return true;
    }
    match (Applied::of(pattern, types), Applied::of(actual, types)) {
        (Some(Applied::Array(p)), Some(Applied::Array(a)))
        | (Some(Applied::Option(p)), Some(Applied::Option(a)))
        | (Some(Applied::Set(p)), Some(Applied::Set(a)))
        | (Some(Applied::Atom(p)), Some(Applied::Atom(a)))
        | (Some(Applied::Completion(p)), Some(Applied::Completion(a)))
        | (Some(Applied::Admission(p)), Some(Applied::Admission(a)))
        | (Some(Applied::Outcome(p)), Some(Applied::Outcome(a))) => {
            type_matches_polymorphic(p, a, types, bindings)
        }
        (Some(Applied::Map(pk, pv)), Some(Applied::Map(ak, av)))
        | (Some(Applied::Result(pk, pv)), Some(Applied::Result(ak, av))) => {
            type_matches_polymorphic(pk, ak, types, bindings)
                && type_matches_polymorphic(pv, av, types, bindings)
        }
        (Some(Applied::Tuple(ps)), Some(Applied::Tuple(as_))) if ps.len() == as_.len() => ps
            .into_iter()
            .zip(as_)
            .all(|(p, a)| type_matches_polymorphic(p, a, types, bindings)),
        (Some(Applied::Callable(pc)), Some(Applied::Callable(ac)))
            if pc.params.len() == ac.params.len() && ac.effects.fits(&pc.effects).is_ok() =>
        {
            pc.params
                .into_iter()
                .zip(ac.params)
                .all(|(p, a)| type_matches_polymorphic(p, a, types, bindings))
                && type_matches_polymorphic(pc.result, ac.result, types, bindings)
        }
        _ => false,
    }
}

pub(super) fn callable_matches(actual: &Callable, target: &Callable, types: &[Applied]) -> bool {
    if actual.compatible(target).is_ok() {
        return true;
    }
    if actual.params.len() != target.params.len() || actual.effects.fits(&target.effects).is_err() {
        return false;
    }
    let mut bindings = [None; MAX_TYPE_PARAMS];
    target
        .params
        .iter()
        .zip(&actual.params)
        .all(|(&p, &a)| type_matches_polymorphic(p, a, types, &mut bindings))
        && type_matches_polymorphic(target.result, actual.result, types, &mut bindings)
}

impl Type {
    pub(super) fn annotation(self, types: &[Applied]) -> String {
        match Applied::of(self, types) {
            Some(Applied::Array(t)) => {
                if crate::emit::array_uses_sentinel(t, types) {
                    "{any}".into()
                } else {
                    format!("{{{}}}", t.annotation(types))
                }
            }
            Some(Applied::Callable(c)) if open(self, types) => format!(
                "{{invoke: ({}) -> {}}}",
                c.params
                    .iter()
                    .map(|t| t.annotation(types))
                    .collect::<Vec<_>>()
                    .join(", "),
                c.result.annotation(types)
            ),
            _ => self.luau(),
        }
    }
}

// Shared bodies can use native arrays and callables directly. Other supported
// open values are lowered to concrete representations by specialize::lower.
pub(super) fn supported(ty: Type, types: &[Applied]) -> bool {
    match Applied::of(ty, types) {
        Some(Applied::Array(t) | Applied::Option(t) | Applied::Atom(t)) => supported(t, types),
        Some(Applied::Map(k, v)) => !open(k, types) && supported(v, types),
        Some(Applied::Result(a, b)) => supported(a, types) && supported(b, types),
        Some(Applied::Tuple(items)) => items.iter().all(|t| supported(*t, types)),
        Some(Applied::Callable(c)) => {
            c.params.iter().all(|p| supported(*p, types)) && supported(c.result, types)
        }
        Some(_) => !open(ty, types),
        None => true,
    }
}

/// Split one CLI array argument, leaving nested values to their type parsers.
pub(super) fn array_arguments(input: &str) -> Option<Vec<&str>> {
    let body = input.strip_prefix('[')?.strip_suffix(']')?.trim();
    if body.is_empty() {
        return Some(vec![]);
    }
    let mut args = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => loop {
                match chars.next()?.1 {
                    '"' => break,
                    '\\' => {
                        chars.next()?;
                    }
                    _ => {}
                }
            },
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                args.push(&body[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    args.push(&body[start..]);
    (depth == 0).then_some(args)
}
