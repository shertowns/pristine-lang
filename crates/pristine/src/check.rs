#[path = "check/generic.rs"]
mod instantiation;
use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default)]
struct Locals {
    loans: Vec<Place>,
    types: HashMap<String, Type>,
    nonzero: HashSet<String>,
    // Each mutable binding records the failure depth at its introduction.
    places: HashMap<String, usize>,
    failure_depth: usize,
}

fn literal_number(e: &Expr) -> Option<f64> {
    match &e.kind {
        ExprKind::Int(n) => Some(*n as f64),
        ExprKind::Number(n) => Some(*n),
        ExprKind::Neg(a) => literal_number(a).map(|x| -x),
        _ => None,
    }
}

impl Locals {
    fn speculative(&self) -> Self {
        let mut scope = self.clone();
        scope.failure_depth += 1;
        scope
    }

    fn available(&self, place: &Place, span: Span) -> Result<()> {
        if self.loans.iter().any(|loan| loan.overlaps(place)) {
            return Err(error(
                "E0212",
                span,
                "place overlaps an exclusive inout argument",
            ));
        }
        Ok(())
    }

    fn writable(&self, n: &Name) -> Result<Type> {
        let ty = self
            .types
            .get(&n.text)
            .ok_or_else(|| error("E0204", n.span, "unknown binding"))?;
        let depth = self
            .places
            .get(&n.text)
            .ok_or_else(|| error("E0211", n.span, "assignment requires a mutable place"))?;
        if *depth < self.failure_depth {
            return Err(error(
                "E0210",
                n.span,
                "failure context cannot write an outer place",
            ));
        }
        Ok(*ty)
    }

    fn guarded(&self, cond: &Expr, truth: bool) -> Self {
        let mut result = self.clone();
        result.record_guard(cond, truth);
        result
    }

    fn record_guard(&mut self, cond: &Expr, truth: bool) {
        match &cond.kind {
            ExprKind::Not(c) => self.record_guard(c, !truth),
            ExprKind::Bin(Op::And, a, b) if truth => {
                self.record_guard(a, true);
                self.record_guard(b, true);
            }
            ExprKind::Bin(Op::Or, a, b) if !truth => {
                self.record_guard(a, false);
                self.record_guard(b, false);
            }
            ExprKind::Bin(op, a, b) => {
                let excludes_zero = match op {
                    Op::Ne | Op::Lt | Op::Gt => truth,
                    Op::Eq | Op::Le | Op::Ge => !truth,
                    _ => false,
                };
                if excludes_zero {
                    for (value, zero) in [(a, b), (b, a)] {
                        if let ExprKind::Name(n) = &value.kind {
                            if literal_number(zero) == Some(0.0)
                                && !self.places.contains_key(&n.text)
                            {
                                self.nonzero.insert(n.text.clone());
                            }
                        }
                    }
                }
            }
            _ => (),
        }
    }

    fn known_nonzero(&self, e: &Expr) -> bool {
        literal_number(e).is_some_and(|x| x != 0.0)
            || matches!(&e.kind, ExprKind::Name(n) if self.nonzero.contains(&n.text))
    }
}

#[derive(Clone)]
pub(super) struct Signature {
    generic: bool,
    dense: bool,
    symbol: String,
    effects: EffectContract,
    local_index: Option<usize>,
    params: Vec<Type>,
    inout: Vec<bool>,
    result: Type,
}
struct Checker {
    dense: bool,
    instances: Vec<(usize, Type, Span)>,
    applied: Vec<Applied>,
    enclosing_result: Option<Type>,
    propagates: bool,
    first_local_declaration: usize,
    declarations: HashMap<usize, Declaration>,
    functions: HashMap<String, Signature>,
    calls: Vec<(usize, Span)>,
    context: EffectContract,
    authority: Effects,
}

fn matches_type(actual: Type, expected: Type, span: Span) -> Result<()> {
    if actual != expected {
        return Err(error(
            "E0201",
            span,
            format!("expected {expected:?}, found {actual:?}"),
        ));
    }
    Ok(())
}
fn bind(locals: &mut Locals, name: &Name, ty: Type) -> Result<()> {
    if locals.types.insert(name.text.clone(), ty).is_some() {
        return Err(error(
            "E0202",
            name.span,
            format!("duplicate binding '{}'", name.text),
        ));
    }
    Ok(())
}
impl Checker {
    fn local_declaration(&self, id: usize) -> Option<&Declaration> {
        self.declarations
            .get(&id)
            .filter(|_| id >= self.first_local_declaration)
    }
    fn key_paths(&self, ty: Type, span: Span) -> Result<maps::KeyPaths> {
        maps::KeyPaths::build(ty, &self.applied, &self.declarations, span)
    }
    fn field_type(&self, t: Type, name: &Name, base: Span) -> Result<Type> {
        if let Some(Applied::Tuple(fields)) = Applied::of(t, &self.applied) {
            return name
                .text
                .parse::<usize>()
                .ok()
                .filter(|i| i.to_string() == name.text)
                .and_then(|i| fields.get(i).copied())
                .ok_or_else(|| error("E0204", name.span, "unknown tuple component"));
        }
        let Type::Nominal(id) = t else {
            return Err(error("E0201", base, "expected record"));
        };
        let Some(Shape::Record(fs)) = self.local_declaration(id).map(|d| &d.shape) else {
            return Err(error("E0201", base, "expected local record"));
        };
        fs.iter()
            .find(|f| f.0.text == name.text)
            .map(|f| f.1)
            .ok_or_else(|| error("E0204", name.span, "unknown field"))
    }
    fn writable_place(&self, place: &Place, locals: &Locals) -> Result<Type> {
        locals.available(place, place.root.span)?;
        let mut ty = locals.writable(&place.root)?;
        for field in &place.fields {
            ty = self.field_type(ty, field, place.root.span)?;
        }
        Ok(ty)
    }
    fn variants(&self, ty: Type, span: Span) -> Option<Vec<(Name, Fields)>> {
        let variant = |tag: &str, payload: Option<Type>| {
            let name = Name {
                text: tag.into(),
                span,
            };
            let fields = payload.map(|t| (name.clone(), t)).into_iter().collect();
            (name, fields)
        };
        match ty {
            Type::Nominal(id) => match &self.local_declaration(id)?.shape {
                Shape::Enum(v) => Some(v.clone()),
                _ => None,
            },
            Type::Applied(id) => Some(match self.applied[id] {
                Applied::Option(t) => vec![variant("Some", Some(t)), variant("None", None)],
                Applied::Array(_) | Applied::Map(..) | Applied::Tuple(_) => return None,
                Applied::Result(t, e) => vec![variant("Ok", Some(t)), variant("Err", Some(e))],
            }),
            _ => None,
        }
    }

    fn block(
        &mut self,
        b: &mut Block,
        mut locals: Locals,
        hint: Option<Type>,
    ) -> Result<Option<Type>> {
        for s in &mut b.statements {
            let mutable = matches!(s, Statement::Var(..));
            match s {
                Statement::Let(name, annot, e) | Statement::Var(name, annot, e) => {
                    let ty = self.expr(e, &locals, *annot)?;
                    if let Some(expected) = annot {
                        matches_type(ty, *expected, e.span)?;
                    }
                    bind(&mut locals, name, ty)?;
                    if mutable {
                        locals
                            .places
                            .insert(name.text.clone(), locals.failure_depth);
                    }
                }
                Statement::MapSet(place, key, value, paths) => {
                    let ty = self.writable_place(place, &locals)?;
                    let Some(Applied::Map(k, v)) = Applied::of(ty, &self.applied) else {
                        return Err(error("E0201", place.root.span, "set requires a map"));
                    };
                    *paths = self.key_paths(k, key.span)?;
                    matches_type(self.expr(key, &locals, Some(k))?, k, key.span)?;
                    matches_type(self.expr(value, &locals, Some(v))?, v, value.span)?;
                }
                Statement::If(binding, c, a, b) => {
                    let (yes, no) = self.branch_scopes(binding.as_ref(), c, &locals)?;
                    self.block(a, yes, None)?;
                    self.block(b, no, None)?;
                }
                Statement::Assign(name, e) => {
                    let ty = self.writable_place(name, &locals)?;
                    matches_type(self.expr(e, &locals, Some(ty))?, ty, e.span)?;
                }
                Statement::Discard(e) => {
                    self.expr(e, &locals, None)?;
                }
                Statement::Assert(e) => {
                    matches_type(self.expr(e, &locals, None)?, Type::Bool, e.span)?;
                }
            }
        }
        b.value
            .as_mut()
            .map(|e| self.expr(e, &locals, hint))
            .transpose()
    }
    fn branch_scopes(
        &mut self,
        binding: Option<&Name>,
        cond: &mut Expr,
        locals: &Locals,
    ) -> Result<(Locals, Locals)> {
        if let Some(name) = binding {
            let ty = self.expr(cond, &locals.speculative(), None)?;
            let mut yes = locals.clone();
            bind(&mut yes, name, ty)?;
            Ok((yes, locals.clone()))
        } else {
            matches_type(self.expr(cond, locals, None)?, Type::Bool, cond.span)?;
            Ok((locals.guarded(cond, true), locals.guarded(cond, false)))
        }
    }

    fn value_block(&mut self, b: &mut Block, locals: Locals, hint: Option<Type>) -> Result<Type> {
        self.block(b, locals, hint)?
            .ok_or_else(|| error("E0203", b.span, "expected a block result"))
    }
    // A literal-only arithmetic tree takes its type from a concrete operand
    // or an annotation. Already-typed bindings and calls keep their own type.
    fn anchor(&self, e: &Expr, locals: &Locals) -> Option<Type> {
        match &e.kind {
            ExprKind::Instantiate(..) | ExprKind::Array(_) | ExprKind::Inout(_) => None,
            ExprKind::Try(v) => match Applied::of(self.anchor(v, locals)?, &self.applied)? {
                Applied::Result(ok, _) => Some(ok),
                _ => None,
            },
            ExprKind::Variant(..) | ExprKind::Tuple(_) | ExprKind::EmptyMap => None,
            ExprKind::ExtractOption(base) => {
                match Applied::of(self.anchor(base, locals)?, &self.applied)? {
                    Applied::Option(v) => Some(v),
                    _ => None,
                }
            }
            ExprKind::MapGet(base, ..) => {
                match Applied::of(self.anchor(base, locals)?, &self.applied)? {
                    Applied::Map(_, v) => Some(v),
                    _ => None,
                }
            }
            ExprKind::Int(_) => None,
            ExprKind::Number(_) => Some(Type::Number),
            ExprKind::Name(n) => locals.types.get(&n.text).copied(),
            ExprKind::Primitive(..) => Some(Type::Int),
            ExprKind::Bracket(n, _) if locals.types.contains_key(&n.text) => {
                match Applied::of(locals.types[&n.text], &self.applied)? {
                    Applied::Map(_, v) | Applied::Option(v) => Some(v),
                    _ => None,
                }
            }
            ExprKind::Bracket(n, _) => self
                .functions
                .get(&n.text)
                .map(|s| s.result)
                .or_else(|| failure::Primitive::named(&n.text).map(|_| Type::Int)),
            ExprKind::Block(b) => b.value.as_ref().and_then(|v| self.anchor(v, locals)),
            ExprKind::OptionBlock(_) => None,
            ExprKind::Default(a, b) => self.anchor(a, locals).or_else(|| self.anchor(b, locals)),
            ExprKind::Call(n, _) => self
                .functions
                .get(&n.text)
                .filter(|s| !s.generic)
                .map(|s| s.result),
            ExprKind::Neg(a) => self.anchor(a, locals),
            ExprKind::Bin(Op::Add | Op::Sub | Op::Mul, a, b) => {
                self.anchor(a, locals).or_else(|| self.anchor(b, locals))
            }
            ExprKind::Bin(Op::Div, ..) => Some(Type::Number),
            ExprKind::If(_, a, b) | ExprKind::IfLet(_, _, a, b) => [a, b]
                .iter()
                .filter_map(|block| block.value.as_ref())
                .find_map(|value| self.anchor(value, locals)),
            ExprKind::Construct(t, ..) => Some(*t),
            ExprKind::Match(value, arms) => {
                let variants = self.variants(self.anchor(value, locals)?, value.span)?;
                self.arm_anchor(arms, &variants, locals)
            }
            ExprKind::Field(base, n) => self
                .field_type(self.anchor(base, locals)?, n, base.span)
                .ok(),
            ExprKind::String(_) => Some(Type::String),
            ExprKind::Bool(_) | ExprKind::Not(_) | ExprKind::Bin(..) => Some(Type::Bool),
        }
    }
    fn arm_anchor(
        &self,
        arms: &[Arm],
        variants: &[(Name, Fields)],
        locals: &Locals,
    ) -> Option<Type> {
        arms.iter().find_map(|arm| {
            let (_, fields) = variants.iter().find(|(n, _)| n.text == arm.variant.text)?;
            let mut scope = locals.clone();
            for (name, (_, ty)) in arm.bindings.iter().zip(fields) {
                scope.types.insert(name.text.clone(), *ty);
            }
            self.anchor(arm.body.value.as_ref()?, &scope)
        })
    }
    fn expr(&mut self, e: &mut Expr, locals: &Locals, hint: Option<Type>) -> Result<Type> {
        if let ExprKind::Neg(a) = &e.kind {
            if let ExprKind::Int(n) = a.kind {
                if hint != Some(Type::Number) {
                    e.kind = ExprKind::Int(-n);
                }
            }
        }
        let explicit = if let ExprKind::Instantiate(n, t, span, args) = &mut e.kind {
            let argument = (*t, *span);
            e.kind = ExprKind::Call(n.clone(), std::mem::take(args));
            Some(argument)
        } else {
            None
        };
        let bracket = matches!(e.kind, ExprKind::Bracket(..));
        if let ExprKind::Bracket(n, args) = &mut e.kind {
            if locals.failure_depth == 0 {
                return Err(error(
                    "E0209",
                    e.span,
                    "failable operation requires a failure context",
                ));
            }
            if matches!(
                locals
                    .types
                    .get(&n.text)
                    .and_then(|t| Applied::of(*t, &self.applied)),
                Some(Applied::Option(_))
            ) {
                if !args.is_empty() {
                    return Err(error(
                        "E0205",
                        e.span,
                        "option extraction takes no arguments",
                    ));
                }
                e.kind = ExprKind::ExtractOption(Box::new(Expr {
                    kind: ExprKind::Name(n.clone()),
                    span: n.span,
                    ty: None,
                }));
            } else if let Some(Applied::Map(..)) = locals
                .types
                .get(&n.text)
                .and_then(|t| Applied::of(*t, &self.applied))
            {
                if args.len() != 1 {
                    return Err(error("E0205", e.span, "map lookup takes one key"));
                }
                e.kind = ExprKind::MapGet(
                    Box::new(Expr {
                        kind: ExprKind::Name(n.clone()),
                        span: n.span,
                        ty: None,
                    }),
                    Box::new(args.pop().unwrap()),
                    Default::default(),
                );
            } else if !self.functions.contains_key(&n.text) && !locals.types.contains_key(&n.text) {
                if let Some(op) = failure::Primitive::named(&n.text) {
                    e.kind = ExprKind::Primitive(op, std::mem::take(args));
                }
            }
        }
        // A projection reads only that path. Its base forms the address.
        let mut unrestricted;
        let locals = if let Some(place) = (!locals.loans.is_empty())
            .then(|| Place::from_expr(e))
            .flatten()
        {
            locals.available(&place, e.span)?;
            unrestricted = locals.clone();
            unrestricted.loans.clear();
            &unrestricted
        } else {
            locals
        };
        let ty = match &mut e.kind {
            ExprKind::Instantiate(..) => unreachable!(),
            ExprKind::Array(items) => {
                let mut element = match hint.and_then(|t| Applied::of(t, &self.applied)) {
                    Some(Applied::Array(t)) => Some(t),
                    _ => None,
                };
                for item in items {
                    let actual = self.expr(item, locals, element)?;
                    generic::element(actual, &self.applied, item.span)?;
                    if let Some(t) = element {
                        matches_type(actual, t, item.span)?;
                    }
                    element = Some(actual);
                }
                let t = element
                    .ok_or_else(|| error("E0201", e.span, "empty array needs an element type"))?;
                self.dense |= t == Type::Param;
                Applied::intern(&mut self.applied, Applied::Array(t))
            }
            ExprKind::ExtractOption(base) => {
                if locals.failure_depth == 0 {
                    return Err(error(
                        "E0209",
                        e.span,
                        "option extraction requires a failure context",
                    ));
                }
                let ty = self.expr(base, locals, None)?;
                let Some(Applied::Option(t)) = Applied::of(ty, &self.applied) else {
                    return Err(error("E0201", base.span, "expected Option"));
                };
                t
            }
            ExprKind::EmptyMap => hint
                .filter(|t| matches!(Applied::of(*t, &self.applied), Some(Applied::Map(..))))
                .ok_or_else(|| error("E0201", e.span, "Map() requires an expected Map type"))?,
            ExprKind::MapGet(base, key, paths) => {
                if locals.failure_depth == 0 {
                    return Err(error(
                        "E0209",
                        e.span,
                        "map lookup requires a failure context",
                    ));
                }
                let ty = self.expr(base, locals, None)?;
                let Some(Applied::Map(k, v)) = Applied::of(ty, &self.applied) else {
                    return Err(error("E0201", base.span, "lookup requires a map"));
                };
                *paths = self.key_paths(k, key.span)?;
                matches_type(self.expr(key, locals, Some(k))?, k, key.span)?;
                v
            }
            ExprKind::Tuple(fields) => {
                let hints = match hint.and_then(|t| Applied::of(t, &self.applied)) {
                    Some(Applied::Tuple(ts)) => ts,
                    _ => Vec::new(),
                };
                let ts = fields
                    .iter_mut()
                    .enumerate()
                    .map(|(i, f)| self.expr(f, locals, hints.get(i).copied()))
                    .collect::<Result<Vec<_>>>()?;
                Applied::intern(&mut self.applied, Applied::Tuple(ts))
            }
            ExprKind::Inout(_) => {
                return Err(error("E0213", e.span, "inout requires an inout parameter"))
            }
            ExprKind::Try(v) => {
                let operand = self.expr(v, locals, None)?;
                let Some(Applied::Result(ok, err)) = Applied::of(operand, &self.applied) else {
                    return Err(error("E0201", v.span, "try expects a Result"));
                };
                let Some(Applied::Result(_, target)) = self
                    .enclosing_result
                    .and_then(|t| Applied::of(t, &self.applied))
                else {
                    return Err(error(
                        "E0201",
                        e.span,
                        "try requires a Result-returning function",
                    ));
                };
                matches_type(err, target, v.span)?;
                self.propagates = true;
                ok
            }
            ExprKind::Variant(name, args) => {
                let tag = name.text.as_str();
                if args.len() != usize::from(tag != "None") {
                    return Err(error("E0205", e.span, "wrong constructor arity"));
                }
                let shape = hint.and_then(|t| Applied::of(t, &self.applied));
                let payload = match (tag, shape) {
                    ("Some" | "None", Some(Applied::Option(t))) => Some(t),
                    ("Ok", Some(Applied::Result(t, _))) | ("Err", Some(Applied::Result(_, t))) => {
                        Some(t)
                    }
                    ("Some", None) if hint.is_none() => None,
                    _ => {
                        return Err(error(
                            "E0201",
                            e.span,
                            "constructor requires a matching Option or Result type",
                        ))
                    }
                };
                if let Some(arg) = args.first_mut() {
                    let actual = self.expr(arg, locals, payload)?;
                    if let Some(expected) = payload {
                        matches_type(actual, expected, arg.span)?;
                    }
                    hint.unwrap_or_else(|| {
                        Applied::intern(&mut self.applied, Applied::Option(actual))
                    })
                } else {
                    hint.unwrap()
                }
            }
            ExprKind::Primitive(op, args) => {
                let (ty, count) = op.signature();
                if args.len() != count {
                    return Err(error(
                        "E0205",
                        e.span,
                        format!("expected {count} arguments"),
                    ));
                }
                for arg in args {
                    matches_type(self.expr(arg, locals, Some(ty))?, ty, arg.span)?;
                }
                Type::Int
            }
            ExprKind::OptionBlock(body) => {
                let payload = match hint.and_then(|t| Applied::of(t, &self.applied)) {
                    Some(Applied::Option(inner)) => Some(inner),
                    _ => None,
                };
                let inner = self.expr(body, &locals.speculative(), payload)?;
                Applied::intern(&mut self.applied, Applied::Option(inner))
            }
            ExprKind::Block(b) => self.value_block(b, locals.clone(), hint)?,
            ExprKind::Default(a, b) => {
                let ty = self.expr(
                    a,
                    &locals.speculative(),
                    hint.or_else(|| self.anchor(b, locals)),
                )?;
                matches_type(self.expr(b, locals, Some(ty))?, ty, b.span)?;
                ty
            }
            ExprKind::IfLet(n, init, a, b) => {
                let (yes, no) = self.branch_scopes(Some(n), init, locals)?;
                let ty = self.value_block(
                    a,
                    yes,
                    hint.or_else(|| b.value.as_ref().and_then(|e| self.anchor(e, locals))),
                )?;
                matches_type(self.value_block(b, no, Some(ty))?, ty, b.span)?;
                ty
            }
            ExprKind::Int(n) => {
                let ty = hint
                    .filter(|t| matches!(t, Type::Int | Type::Number | Type::I32 | Type::U32))
                    .unwrap_or(Type::Int);
                if (ty == Type::I32 && i32::try_from(*n).is_err())
                    || (ty == Type::U32 && u32::try_from(*n).is_err())
                {
                    return Err(error(
                        "E0101",
                        e.span,
                        format!("integer literal outside {ty:?} range"),
                    ));
                }
                ty
            }
            ExprKind::Construct(t, variant, args, base) => {
                let Type::Nominal(id) = t else { unreachable!() };
                let shape = &self.declarations[id].shape;
                let fields = match (shape, variant) {
                    (Shape::Record(fs), None) => fs,
                    (Shape::Enum(vs), Some(n)) => {
                        &vs.iter()
                            .find(|v| v.0.text == n.text)
                            .ok_or_else(|| error("E0204", n.span, "unknown variant"))?
                            .1
                    }
                    _ => return Err(error("E0201", e.span, "invalid constructor")),
                }
                .clone();
                let mut seen = HashSet::new();
                for (i, (field, arg)) in args.iter_mut().enumerate() {
                    let ty = if let Some(n) = field {
                        if !seen.insert(n.text.clone()) {
                            return Err(error("E0202", n.span, "duplicate field"));
                        }
                        fields
                            .iter()
                            .find(|f| f.0.text == n.text)
                            .ok_or_else(|| error("E0204", n.span, "unknown field"))?
                            .1
                    } else {
                        fields
                            .get(i)
                            .ok_or_else(|| error("E0205", arg.span, "extra payload"))?
                            .1
                    };
                    matches_type(self.expr(arg, locals, Some(ty))?, ty, arg.span)?;
                }
                if let Some(b) = base {
                    matches_type(self.expr(b, locals, Some(*t))?, *t, b.span)?;
                } else if args.len() != fields.len() {
                    return Err(error("E0205", e.span, "missing constructor fields"));
                }
                *t
            }
            ExprKind::Field(base, n) => {
                let t = self.expr(base, locals, None)?;
                self.field_type(t, n, base.span)?
            }
            ExprKind::Match(value, arms) => {
                let t = self.expr(value, locals, None)?;
                let vs = self
                    .variants(t, value.span)
                    .ok_or_else(|| error("E0201", value.span, "expected enum, Option or Result"))?;
                let mut seen = HashSet::new();
                let hint = hint.or_else(|| self.arm_anchor(arms, &vs, locals));
                let mut result = None;
                for arm in arms {
                    let n = &arm.variant;
                    if let Some(owner) = arm.owner {
                        matches_type(owner, t, n.span)?;
                    }
                    let fs = &vs
                        .iter()
                        .find(|v| v.0.text == n.text)
                        .ok_or_else(|| error("E0204", n.span, "unknown variant"))?
                        .1;
                    if !seen.insert(n.text.clone()) {
                        return Err(error("E0202", n.span, "duplicate arm"));
                    }
                    if fs.len() != arm.bindings.len() {
                        return Err(error("E0205", n.span, "wrong pattern arity"));
                    }
                    let mut scope = locals.clone();
                    for (b, (_, ty)) in arm.bindings.iter().zip(fs) {
                        bind(&mut scope, b, *ty)?;
                    }
                    let ty = self.value_block(&mut arm.body, scope, result.or(hint))?;
                    if let Some(r) = result {
                        matches_type(ty, r, arm.body.span)?;
                    }
                    result = Some(ty);
                }
                if seen.len() != vs.len() {
                    return Err(error("E0208", e.span, "missing match arm"));
                }
                result.ok_or_else(|| error("E0208", e.span, "empty match"))?
            }
            ExprKind::Number(_) => Type::Number,
            ExprKind::String(_) => Type::String,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Name(n) => *locals
                .types
                .get(&n.text)
                .ok_or_else(|| error("E0204", n.span, format!("unknown binding '{}'", n.text)))?,
            ExprKind::Call(n, args) | ExprKind::Bracket(n, args) => {
                if locals.types.contains_key(&n.text) {
                    return Err(error("E0205", n.span, "scalar binding is not callable"));
                }
                let mut sig = self.functions.get(&n.text).cloned().ok_or_else(|| {
                    error("E0204", n.span, format!("unknown function '{}'", n.text))
                })?;
                if bracket != sig.effects.invocation.contains(&Effect::Fails) {
                    return Err(error(
                        "E0209",
                        e.span,
                        if sig.effects.invocation.contains(&Effect::Fails) {
                            "failable function requires a bracket call"
                        } else {
                            "ordinary function requires a parenthesized call"
                        },
                    ));
                }
                if locals.failure_depth != 0 {
                    sig.effects
                        .check_speculation()
                        .map_err(|why| error("E0222", n.span, why))?;
                }
                self.context
                    .check_call(&sig.effects)
                    .map_err(|why| error("E0222", n.span, why))?;
                self.authority.extend(&sig.effects.authority);
                if sig.params.len() != args.len() {
                    return Err(error(
                        "E0205",
                        e.span,
                        format!(
                            "expected {} arguments, found {}",
                            sig.params.len(),
                            args.len()
                        ),
                    ));
                }
                if let Some(index) = sig.local_index {
                    self.calls.push((index, n.span));
                }
                n.text.clone_from(&sig.symbol);

                let mut scope = locals.clone();
                for (arg, required) in args.iter_mut().zip(&sig.inout) {
                    if let ExprKind::Inout(place) = &arg.kind {
                        if !required {
                            return Err(error("E0213", arg.span, "unexpected inout argument"));
                        }
                        scope.available(place, arg.span)?;
                        arg.ty = Some(self.writable_place(place, locals)?);
                        scope.loans.push(place.clone());
                    } else if *required {
                        return Err(error("E0213", arg.span, "expected explicit inout argument"));
                    }
                }
                self.instantiate(&mut sig, explicit, args, hint, &scope, e.span)?;
                for (arg, t) in args.iter_mut().zip(sig.params) {
                    let actual = match arg.ty {
                        Some(t) => t,
                        None => self.expr(arg, &scope, Some(t))?,
                    };
                    matches_type(actual, t, arg.span)?;
                }
                sig.result
            }
            ExprKind::Neg(a) => {
                let ty = self.expr(a, locals, hint)?;
                if !matches!(ty, Type::Int | Type::Number | Type::I32 | Type::U32) {
                    return Err(error("E0201", a.span, "expected numeric operand"));
                }
                ty
            }
            ExprKind::Not(a) => {
                matches_type(self.expr(a, locals, None)?, Type::Bool, a.span)?;
                Type::Bool
            }
            ExprKind::Bin(op, a, b) => {
                let arithmetic = matches!(op, Op::Add | Op::Sub | Op::Mul);
                let operand_hint = self
                    .anchor(a, locals)
                    .or_else(|| self.anchor(b, locals))
                    .or(if arithmetic { hint } else { None });
                let left = self.expr(a, locals, operand_hint)?;
                let right_scope;
                let right_locals = if matches!(op, Op::And | Op::Or) {
                    right_scope = locals.guarded(a, matches!(op, Op::And));
                    &right_scope
                } else {
                    locals
                };
                let right = self.expr(b, right_locals, Some(left))?;
                matches_type(right, left, b.span)?;
                match op {
                    Op::And | Op::Or => {
                        matches_type(left, Type::Bool, a.span)?;
                        Type::Bool
                    }
                    Op::Eq | Op::Ne => Type::Bool,
                    _ if !matches!(left, Type::Int | Type::Number | Type::I32 | Type::U32) => {
                        return Err(error("E0201", a.span, "expected numeric operand"))
                    }
                    Op::Div => {
                        if !matches!(left, Type::Int | Type::Number) {
                            return Err(error("E0201", a.span, "division requires int or number"));
                        }
                        if !locals.known_nonzero(b) {
                            return Err(error("E0207", b.span, "divisor requires a nonzero literal or a dominating comparison with zero"));
                        }
                        Type::Number
                    }
                    Op::Add | Op::Sub | Op::Mul => left,
                    _ => Type::Bool,
                }
            }
            ExprKind::If(c, a, b) => {
                let (yes_scope, no_scope) = self.branch_scopes(None, c, locals)?;
                let branch_hint =
                    hint.or_else(|| b.value.as_ref().and_then(|v| self.anchor(v, locals)));
                let yes = self.value_block(a, yes_scope, branch_hint)?;
                matches_type(self.value_block(b, no_scope, Some(yes))?, yes, b.span)?;
                yes
            }
        };
        if !generic::supported(ty, &self.applied) {
            return Err(error(
                "E0201",
                e.span,
                "unsupported open generic representation",
            ));
        }
        e.ty = Some(ty);
        Ok(ty)
    }
}
impl Signature {
    pub(super) fn imported(f: &Function) -> Self {
        Self {
            generic: f.generic,
            dense: f.dense,
            inout: f.inout.clone(),
            effects: f.effects.clone(),
            symbol: f.name.text.clone(),
            local_index: None,
            params: f.params.iter().map(|p| p.1).collect(),
            result: f.result,
        }
    }
}

pub(super) fn module(
    m: &mut Module,
    imports: HashMap<String, Signature>,
    prefix: &str,
    linked: &[Declaration],
    capabilities: Option<&Effects>,
) -> Result<()> {
    let mut c = Checker {
        dense: false,
        instances: Vec::new(),
        applied: std::mem::take(&mut m.applied),
        enclosing_result: None,
        propagates: false,
        first_local_declaration: linked.len(),
        declarations: linked
            .iter()
            .map(|d| {
                let Type::Nominal(id) = d.id else {
                    unreachable!()
                };
                (id, d.clone())
            })
            .collect(),
        functions: imports,
        calls: Vec::new(),
        context: EffectContract::default(),
        authority: Effects::new(),
    };
    for d in &m.declarations {
        fn unique<'a>(names: impl Iterator<Item = &'a Name>) -> Result<()> {
            let mut seen = HashSet::new();
            for n in names {
                if !seen.insert(&n.text) {
                    return Err(error("E0202", n.span, "duplicate declaration member"));
                }
            }
            Ok(())
        }
        match &d.shape {
            Shape::Record(fs) => unique(fs.iter().map(|f| &f.0))?,
            Shape::Enum(vs) => {
                unique(vs.iter().map(|v| &v.0))?;
                for (_, fs) in vs {
                    unique(fs.iter().map(|f| &f.0))?;
                }
            }
        }
        let Type::Nominal(id) = d.id else {
            unreachable!()
        };
        c.declarations.insert(id, d.clone());
    }
    for &(key, span) in &m.map_keys {
        c.key_paths(key, span)?;
    }
    for (index, f) in m.functions.iter().enumerate() {
        let mut sig = Signature::imported(f);
        sig.local_index = Some(index);
        sig.symbol = format!("{prefix}{}", f.name.text);
        if c.functions.insert(f.name.text.clone(), sig).is_some() {
            return Err(error("E0202", f.name.span, "duplicate function"));
        }
    }
    let mut edges = Vec::new();
    let mut instances = Vec::new();
    for f in &mut m.functions {
        for t in f.params.iter().map(|p| p.1).chain([f.result]) {
            if !generic::supported(t, &c.applied) {
                return Err(error(
                    "E0201",
                    f.name.span,
                    "unsupported open generic representation",
                ));
            }
            f.dense |= generic::requires_dense(t, &c.applied);
        }
        f.name.text = format!("{prefix}{}", f.name.text);
        let mut locals = Locals::default();
        for ((p, ty), inout) in f.params.iter().zip(&f.inout) {
            bind(&mut locals, p, *ty)?;
            if *inout {
                locals.places.insert(p.text.clone(), 0);
            }
        }
        c.context = EffectContract::default();
        for pre in &mut f.requires {
            matches_type(
                c.expr(pre, &locals, Some(Type::Bool))?,
                Type::Bool,
                pre.span,
            )?;
        }
        if !f.ensures.is_empty() {
            let mut post = locals.clone();
            if let Some((param, _)) = f.params.iter().find(|(p, _)| p.text == "result") {
                return Err(error(
                    "E0202",
                    param.span,
                    "'result' is reserved in postconditions",
                ));
            }
            post.types.insert("result".into(), f.result);
            for clause in &mut f.ensures {
                matches_type(
                    c.expr(clause, &post, Some(Type::Bool))?,
                    Type::Bool,
                    clause.span,
                )?;
            }
        }
        if f.effects.invocation.contains(&Effect::Fails) {
            locals = locals.speculative();
            // The caller has already checked that each loan is fresh in its failure context.
            for depth in locals.places.values_mut() {
                *depth = locals.failure_depth;
            }
        }
        c.context = f.effects.clone();
        c.enclosing_result = Some(f.result);
        let ty = c.value_block(&mut f.body, locals, Some(f.result))?;
        matches_type(ty, f.result, f.body.value.as_ref().unwrap().span)?;
        f.propagates = std::mem::take(&mut c.propagates);
        c.enclosing_result = None;
        f.dense |= std::mem::take(&mut c.dense);
        instances.push(std::mem::take(&mut c.instances));
        edges.push(std::mem::take(&mut c.calls));
        f.effects.authority.append(&mut c.authority);
    }
    // Postorder also gives the emitter lexically visible forward callees.
    fn visit(
        i: usize,
        edges: &[Vec<(usize, Span)>],
        state: &mut [u8],
        order: &mut Vec<usize>,
    ) -> Result<()> {
        state[i] = 1;
        for &(j, span) in &edges[i] {
            match state[j] {
                1 => {
                    return Err(error(
                        "E0206",
                        span,
                        "recursive calls require a termination measure and are unsupported",
                    ))
                }
                0 => visit(j, edges, state, order)?,
                _ => {}
            }
        }
        state[i] = 2;
        order.push(i);
        Ok(())
    }
    let mut state = vec![0; edges.len()];
    for i in 0..edges.len() {
        if state[i] == 0 {
            visit(i, &edges, &mut state, &mut m.order)?;
        }
    }
    for &caller in &m.order {
        for &(callee, _) in &edges[caller] {
            let authority = m.functions[callee].effects.authority.clone();
            m.functions[caller].effects.authority.extend(authority);
        }
        let function = &m.functions[caller];
        check_capabilities(
            &function.effects.authority,
            capabilities,
            function.name.span,
        )?;

        for &(callee, arg, span) in &instances[caller] {
            if m.functions[callee].dense {
                generic::element(arg, &c.applied, span)?;
                m.functions[caller].dense |= arg == Type::Param;
            }
        }
    }
    for sig in c.functions.values_mut() {
        if let Some(i) = sig.local_index {
            sig.dense = m.functions[i].dense;
            sig.effects = m.functions[i].effects.clone();
        }
    }
    let mut names = HashSet::new();
    // Tests have ordinary serial entry points and no BindToClose handler.
    c.context.context = Context::Serial;
    c.context.invocation = c
        .functions
        .values()
        .flat_map(|s| s.effects.invocation.iter().copied())
        .filter(|e| *e != Effect::Awaits)
        .collect();
    for t in &mut m.tests {
        if !names.insert(&t.name.text) {
            return Err(error("E0202", t.name.span, "duplicate test name"));
        }
        if c.block(&mut t.body, Locals::default(), None)?.is_some() {
            return Err(error(
                "E0203",
                t.body.value.as_ref().unwrap().span,
                "a test must finish with a statement",
            ));
        }
        check_capabilities(&c.authority, capabilities, t.name.span)?;
        c.authority.clear();
    }
    m.applied = c.applied;
    Ok(())
}

fn check_capabilities(
    authority: &Effects,
    capabilities: Option<&Effects>,
    span: Span,
) -> Result<()> {
    if let Some(missing) = capabilities.and_then(|caps| authority.difference(caps).next()) {
        return Err(error(
            "E0223",
            span,
            format!("crate lacks capability '{}'", missing.capability_name()),
        ));
    }
    Ok(())
}
