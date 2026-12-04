use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default)]
struct Locals {
    types: HashMap<String, Type>,
    nonzero: HashSet<String>,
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
                            if literal_number(zero) == Some(0.0) {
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
    symbol: String,
    local_index: Option<usize>,
    params: Vec<Type>,
    result: Type,
}
struct Checker {
    declarations: HashMap<usize, Declaration>,
    functions: HashMap<String, Signature>,
    calls: Vec<(usize, Span)>,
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
    fn block(
        &mut self,
        b: &mut Block,
        mut locals: Locals,
        hint: Option<Type>,
    ) -> Result<Option<Type>> {
        for s in &mut b.statements {
            match s {
                Statement::Let(name, annot, e) => {
                    let ty = self.expr(e, &locals, *annot)?;
                    if let Some(expected) = annot {
                        matches_type(ty, *expected, e.span)?;
                    }
                    bind(&mut locals, name, ty)?;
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
    fn value_block(&mut self, b: &mut Block, locals: Locals, hint: Option<Type>) -> Result<Type> {
        self.block(b, locals, hint)?
            .ok_or_else(|| error("E0203", b.span, "expected a block result"))
    }
    // A literal-only arithmetic tree takes its type from a concrete operand
    // or an annotation. Already-typed bindings and calls keep their own type.
    fn anchor(&self, e: &Expr, locals: &Locals) -> Option<Type> {
        match &e.kind {
            ExprKind::Int(_) => None,
            ExprKind::Number(_) => Some(Type::Number),
            ExprKind::Name(n) => locals.types.get(&n.text).copied(),
            ExprKind::Call(n, _) => self.functions.get(&n.text).map(|s| s.result),
            ExprKind::Neg(a) => self.anchor(a, locals),
            ExprKind::Bin(Op::Add | Op::Sub | Op::Mul, a, b) => {
                self.anchor(a, locals).or_else(|| self.anchor(b, locals))
            }
            ExprKind::Bin(Op::Div, ..) => Some(Type::Number),
            ExprKind::If(_, a, b) => [a, b]
                .iter()
                .filter_map(|block| block.value.as_ref())
                .find_map(|value| self.anchor(value, locals)),
            ExprKind::Construct(t, ..) => Some(*t),
            ExprKind::Match(value, arms) => {
                let Type::Nominal(id) = self.anchor(value, locals)? else {
                    return None;
                };
                let Shape::Enum(variants) = &self.declarations.get(&id)?.shape else {
                    return None;
                };
                self.arm_anchor(arms, variants, locals)
            }
            ExprKind::Field(base, n) => {
                let Type::Nominal(id) = self.anchor(base, locals)? else {
                    return None;
                };
                let Shape::Record(fields) = &self.declarations.get(&id)?.shape else {
                    return None;
                };
                fields.iter().find(|f| f.0.text == n.text).map(|f| f.1)
            }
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
        let ty = match &mut e.kind {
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
                let Type::Nominal(id) = t else {
                    return Err(error("E0201", base.span, "expected record"));
                };
                let Some(Shape::Record(fs)) = self.declarations.get(&id).map(|d| &d.shape) else {
                    return Err(error("E0201", base.span, "expected local record"));
                };
                fs.iter()
                    .find(|f| f.0.text == n.text)
                    .ok_or_else(|| error("E0204", n.span, "unknown field"))?
                    .1
            }
            ExprKind::Match(value, arms) => {
                let t = self.expr(value, locals, None)?;
                let Type::Nominal(id) = t else {
                    return Err(error("E0201", value.span, "expected enum"));
                };
                let Some(Shape::Enum(vs)) = self.declarations.get(&id).map(|d| d.shape.clone())
                else {
                    return Err(error("E0201", value.span, "expected local enum"));
                };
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
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Name(n) => *locals
                .types
                .get(&n.text)
                .ok_or_else(|| error("E0204", n.span, format!("unknown binding '{}'", n.text)))?,
            ExprKind::Call(n, args) => {
                if locals.types.contains_key(&n.text) {
                    return Err(error("E0205", n.span, "scalar binding is not callable"));
                }
                let sig = self.functions.get(&n.text).ok_or_else(|| {
                    error("E0204", n.span, format!("unknown function '{}'", n.text))
                })?;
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
                let result = sig.result;
                if let Some(index) = sig.local_index {
                    self.calls.push((index, n.span));
                }
                n.text.clone_from(&sig.symbol);
                for (arg, t) in args.iter_mut().zip(sig.params.clone()) {
                    matches_type(self.expr(arg, locals, Some(t))?, t, arg.span)?;
                }
                result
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
                matches_type(self.expr(c, locals, None)?, Type::Bool, c.span)?;
                let branch_hint =
                    hint.or_else(|| b.value.as_ref().and_then(|v| self.anchor(v, locals)));
                let yes = self.value_block(a, locals.guarded(c, true), branch_hint)?;
                matches_type(
                    self.value_block(b, locals.guarded(c, false), Some(yes))?,
                    yes,
                    b.span,
                )?;
                yes
            }
        };
        e.ty = Some(ty);
        Ok(ty)
    }
}
impl Signature {
    pub(super) fn imported(f: &Function) -> Self {
        Self {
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
) -> Result<()> {
    let mut c = Checker {
        declarations: HashMap::new(),
        functions: imports,
        calls: Vec::new(),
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
    for (index, f) in m.functions.iter().enumerate() {
        let mut sig = Signature::imported(f);
        sig.local_index = Some(index);
        sig.symbol = format!("{prefix}{}", f.name.text);
        if c.functions.insert(f.name.text.clone(), sig).is_some() {
            return Err(error("E0202", f.name.span, "duplicate function"));
        }
    }
    let mut edges = Vec::new();
    for f in &mut m.functions {
        f.name.text = format!("{prefix}{}", f.name.text);
        let mut locals = Locals::default();
        for (p, ty) in &f.params {
            bind(&mut locals, p, *ty)?;
        }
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
        let ty = c.value_block(&mut f.body, locals, Some(f.result))?;
        matches_type(ty, f.result, f.body.value.as_ref().unwrap().span)?;
        edges.push(std::mem::take(&mut c.calls));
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
    let mut names = HashSet::new();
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
    }
    Ok(())
}
