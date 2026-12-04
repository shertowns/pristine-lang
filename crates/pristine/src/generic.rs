//! Single-parameter type schemes. Aliases are expanded before interning.
use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct Alias {
    pub generic: bool,
    pub dense: bool,
    pub body: Type,
    pub public: bool,
}

pub(super) fn element(ty: Type, types: &[Applied], span: Span) -> Result<()> {
    if matches!(Applied::of(ty, types), Some(Applied::Option(_))) {
        Err(error(
            "E0214",
            span,
            "native array element cannot be optional",
        ))
    } else {
        Ok(())
    }
}

pub(super) fn open(ty: Type, types: &[Applied]) -> bool {
    match Applied::of(ty, types) {
        Some(Applied::Completion(t) | Applied::Admission(t) | Applied::Outcome(t) | Applied::Deque(t) | Applied::Atom(t) | Applied::Set(t) | Applied::Endpoint(_, t, _) | Applied::Array(t) | Applied::Option(t)) => open(t, types),
        Some(Applied::Tuple(items)) => items.iter().any(|t| open(*t, types)),
        Some(Applied::Map(a, b) | Applied::Result(a, b)) => open(a, types) || open(b, types),
        Some(Applied::Callable(c)) => c.params.iter().chain([&c.result]).any(|t| open(*t, types)),
        None => ty == Type::Param,
    }
}

pub(super) fn substitute(
    ty: Type,
    arg: Type,
    types: &mut Vec<Applied>,
    span: Span,
) -> Result<Type> {
    if ty == Type::Param {
        return Ok(arg);
    }
    let Some(shape) = Applied::of(ty, types) else {
        return Ok(ty);
    };
    let shape = match shape {
        Applied::Completion(t) => Applied::Completion(substitute(t,arg,types,span)?),
        Applied::Admission(t) => Applied::Admission(substitute(t,arg,types,span)?),
        Applied::Outcome(t) => Applied::Outcome(substitute(t,arg,types,span)?),

        Applied::Deque(t) => Applied::Deque(substitute(t,arg,types,span)?),
        Applied::Atom(t) => Applied::Atom(substitute(t,arg,types,span)?),
        Applied::Set(t) => Applied::Set(substitute(t,arg,types,span)?),
        Applied::Endpoint(kind,t,one) => Applied::Endpoint(kind, substitute(t,arg,types,span)?,one),
        Applied::Callable(mut callable) => {
            for param in &mut callable.params {
                *param = substitute(*param, arg, types, span)?;
            }
            callable.result = substitute(callable.result, arg, types, span)?;
            Applied::Callable(callable)
        }
        Applied::Array(t) => {
            let item = substitute(t, arg, types, span)?;
            element(item, types, span)?;
            Applied::Array(item)
        }
        Applied::Option(t) => Applied::Option(substitute(t, arg, types, span)?),
        Applied::Map(a, b) => Applied::Map(
            substitute(a, arg, types, span)?,
            substitute(b, arg, types, span)?,
        ),
        Applied::Tuple(items) => Applied::Tuple(
            items
                .into_iter()
                .map(|t| substitute(t, arg, types, span))
                .collect::<Result<_>>()?,
        ),
        Applied::Result(a, b) => Applied::Result(
            substitute(a, arg, types, span)?,
            substitute(b, arg, types, span)?,
        ),
    };
    Ok(Applied::intern(types, shape))
}

pub(super) fn argument(pattern: Type, actual: Type, types: &[Applied]) -> Option<Type> {
    if pattern == Type::Param {
        return Some(actual);
    }
    match (Applied::of(pattern, types), Applied::of(actual, types)) {
        (Some(Applied::Array(p)), Some(Applied::Array(a))) => argument(p, a, types),
        _ => None,
    }
}

impl Type {
    pub(super) fn annotation(self, types: &[Applied]) -> String {
        if let Some(Applied::Array(t)) = Applied::of(self, types) {
            format!("{{{}}}", t.annotation(types))
        } else {
            self.luau()
        }
    }
}

// The shared body needs no runtime representation descriptor for T or nested
// native arrays. Open sum, tuple and map construction requires a descriptor.
pub(super) fn supported(ty: Type, types: &[Applied]) -> bool {
    match Applied::of(ty, types) {
        Some(Applied::Array(t)) => supported(t, types),
        Some(_) => !open(ty, types),
        None => true,
    }
}
pub(super) fn requires_dense(ty: Type, types: &[Applied]) -> bool {
    matches!(Applied::of(ty,types),Some(Applied::Array(t)) if t==Type::Param || requires_dense(t,types))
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
