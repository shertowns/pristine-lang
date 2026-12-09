//! Bounds on the value of an expression when it returns normally. These bounds
//! select individual Luau instructions; they never replace expression evaluation.
use super::*;
use std::collections::{HashMap, HashSet};

type Interval = [f64; 2];
type Locals = HashMap<String, Interval>;
const FINITE: Interval = [-f64::MAX, f64::MAX];
const INT_RANGE: Interval = [-(MAX_INT as f64), MAX_INT as f64];
const SQRT_MAX: f64 = 1.3407807929942596e154; // floor(sqrt(f64::MAX))

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct FloatProof {
    pub left_range: [f64; 2],
    pub right_range: [f64; 2],
    pub result_range: [f64; 2],
}

#[derive(Default)]
pub(crate) struct FloatProofs {
    ops: HashMap<*const Expr, FloatProof>,
    non_neg: HashSet<*const Expr>,
    noise_safe: HashSet<*const Expr>,
}

impl FloatProofs {
    pub(crate) fn for_module(
        module: &Module,
        external_entry: Option<&str>,
        include_tests: bool,
    ) -> Self {
        let mut summaries = HashMap::new();
        // Pass 1 (bottom-up): direct callees before callers to summarize return intervals.
        for &idx in &module.order {
            let f = &module.functions[idx];
            if f.type_params > 0 {
                continue;
            }
            let can_summarize = f.result.is_number()
                && f.effects.invocation.is_empty()
                && !f.inout.iter().any(|v| *v)
                && f.params.iter().all(|(_, t)| t.is_number());
            if !can_summarize {
                continue;
            }
            let mut locals = Locals::new();
            let mut mutable_vars = HashSet::new();
            seed_param_locals(f, None, &mut locals, &mut mutable_vars);
            let mut dummy_ops = HashMap::new();
            let mut dummy_nn = HashSet::new();
            let mut dummy_noise = HashSet::new();
            let mut analysis = Analysis {
                summaries: &summaries,
                sites: &mut dummy_ops,
                non_neg: &mut dummy_nn,
                noise_safe: &mut dummy_noise,
                mutable_vars,
                outbound_calls: None,
                ret_range: None,
                ret_unknown: false,
            };
            let tail = analysis.block(&f.body, &mut locals);
            let combined = if f.early_returns {
                if analysis.ret_unknown {
                    None
                } else {
                    let always_ret = crate::check::block_always_returns(&f.body);
                    match (analysis.ret_range, tail) {
                        (Some(r), Some(t)) if !always_ret => {
                            Some([r[0].min(t[0]), r[1].max(t[1])])
                        }
                        (Some(r), _) if always_ret => Some(r),
                        _ => None,
                    }
                }
            } else {
                tail
            };
            if let Some(range) = combined {
                summaries.insert(f.name.text.clone(), range);
            }
        }
        // Pass 2 (top-down): callers before private callees to propagate argument intervals
        // and collect final float proofs & non-negative proofs across all bodies and closures.
        let opaque = super::collect_opaque_callers(module, external_entry, include_tests);
        let mut call_arg_intervals: HashMap<String, Vec<Option<Interval>>> = HashMap::new();
        let mut call_counts: HashMap<String, usize> = HashMap::new();
        let mut proofs = Self::default();
        for &idx in module.order.iter().rev() {
            let f = &module.functions[idx];
            if f.type_params > 0 {
                continue;
            }
            let param_hints = if !opaque.contains(&f.name.text)
                && call_counts.get(&f.name.text).copied().unwrap_or(0) > 0
            {
                call_arg_intervals.get(&f.name.text).map(Vec::as_slice)
            } else {
                None
            };
            let mut locals = Locals::new();
            let mut mutable_vars = HashSet::new();
            seed_param_locals(f, param_hints, &mut locals, &mut mutable_vars);
            let mut outbound = Vec::new();
            let mut analysis = Analysis {
                summaries: &summaries,
                sites: &mut proofs.ops,
                non_neg: &mut proofs.non_neg,
                noise_safe: &mut proofs.noise_safe,
                mutable_vars,
                outbound_calls: Some(&mut outbound),
                ret_range: None,
                ret_unknown: false,
            };
            let _ = analysis.block(&f.body, &mut locals);
            for (callee, args) in outbound {
                *call_counts.entry(callee.clone()).or_insert(0) += 1;
                match call_arg_intervals.get_mut(&callee) {
                    None => {
                        call_arg_intervals.insert(callee, args);
                    }
                    Some(existing) => {
                        for (slot, next) in existing.iter_mut().zip(args) {
                            match (slot.as_mut(), next) {
                                (Some([lo, hi]), Some([nlo, nhi])) => {
                                    *lo = lo.min(nlo);
                                    *hi = hi.max(nhi);
                                }
                                _ => {
                                    *slot = None;
                                }
                            }
                        }
                    }
                }
            }
        }
        proofs
    }

    pub(crate) fn get(&self, expr: &Expr) -> Option<FloatProof> {
        self.ops.get(&std::ptr::from_ref(expr)).copied()
    }

    pub(crate) fn is_non_negative(&self, expr: &Expr) -> bool {
        self.non_neg.contains(&std::ptr::from_ref(expr))
    }

    pub(crate) fn is_noise_safe(&self, expr: &Expr) -> bool {
        self.noise_safe.contains(&std::ptr::from_ref(expr))
    }
}

fn seed_param_locals(
    f: &Function,
    param_hints: Option<&[Option<Interval>]>,
    locals: &mut Locals,
    mutable_vars: &mut HashSet<String>,
) {
    for (i, ((name, ty), inout)) in f.params.iter().zip(&f.inout).enumerate() {
        if *inout {
            mutable_vars.insert(name.text.clone());
            continue;
        }
        let mut range = match *ty {
            Type::Refined(bounds) => [bounds.lower(), bounds.upper()],
            Type::Number => FINITE,
            Type::Int => INT_RANGE,
            Type::I32 => [i32::MIN as f64, i32::MAX as f64],
            Type::U32 => [0.0, u32::MAX as f64],
            _ => continue,
        };
        if let Some(Some([hlo, hhi])) = param_hints.and_then(|h| h.get(i)) {
            let nlo = range[0].max(*hlo);
            let nhi = range[1].min(*hhi);
            if nlo <= nhi {
                range = [nlo, nhi];
            }
        }
        locals.insert(name.text.clone(), range);
    }
    if f.checked_entry {
        for pre in &f.requires {
            narrow(pre, true, locals);
        }
    }
}

type OutboundFloatCall = (String, Vec<Option<Interval>>);

struct Analysis<'a> {
    summaries: &'a HashMap<String, Interval>,
    sites: &'a mut HashMap<*const Expr, FloatProof>,
    non_neg: &'a mut HashSet<*const Expr>,
    noise_safe: &'a mut HashSet<*const Expr>,
    mutable_vars: HashSet<String>,
    outbound_calls: Option<&'a mut Vec<OutboundFloatCall>>,
    ret_range: Option<Interval>,
    ret_unknown: bool,
}

fn default_range_for_type(ty: Option<Type>) -> Option<Interval> {
    match ty? {
        Type::Refined(bounds) => Some([bounds.lower(), bounds.upper()]),
        Type::Number => Some(FINITE),
        Type::Int => Some(INT_RANGE),
        Type::I32 => Some([i32::MIN as f64, i32::MAX as f64]),
        Type::U32 => Some([0.0, u32::MAX as f64]),
        _ => None,
    }
}

impl Analysis<'_> {
    fn block(&mut self, block: &Block, locals: &mut Locals) -> Option<Interval> {
        for stmt in &block.statements {
            self.statement(stmt, locals);
        }
        block.value.as_deref().and_then(|e| self.expr(e, locals))
    }

    fn statement(&mut self, stmt: &Statement, locals: &mut Locals) {
        match stmt {
            Statement::Let(name, _, value) | Statement::Var(name, _, value) => {
                let r = self.expr(value, locals);
                if matches!(stmt, Statement::Var(..)) {
                    self.mutable_vars.insert(name.text.clone());
                } else {
                    self.mutable_vars.remove(&name.text);
                }
                locals.remove(&name.text);
                if let Some(range) = r.or_else(|| default_range_for_type(value.ty)) {
                    locals.insert(name.text.clone(), range);
                }
            }
            Statement::LetTuple(names, value) => {
                let _ = self.expr(value, locals);
                for n in names {
                    locals.remove(&n.text);
                }
            }
            Statement::Assign(place, value) => {
                let r = self.expr(value, locals);
                locals.remove(&place.root.text);
                if place.fields.is_empty() {
                    if let Some(range) = r.or_else(|| default_range_for_type(value.ty)) {
                        locals.insert(place.root.text.clone(), range);
                    }
                }
            }
            Statement::ArraySet(_, index, value) | Statement::IndexSet(_, index, value) => {
                let _ = self.expr(index, locals);
                let _ = self.expr(value, locals);
            }
            Statement::MapSet(_, k, v, _) => {
                let _ = self.expr(k, locals);
                let _ = self.expr(v, locals);
            }
            Statement::MapRemove(_, k, _) => {
                let _ = self.expr(k, locals);
            }
            Statement::Assert(e) => {
                let _ = self.expr(e, locals);
                narrow(e, true, locals);
            }
            Statement::Discard(e) => {
                let _ = self.expr(e, locals);
            }
            Statement::If(binding, c, yes, no) => {
                let _ = self.expr(c, locals);
                let mut mutated = HashSet::new();
                collect_mutated_roots(yes, &mut mutated);
                collect_mutated_roots(no, &mut mutated);
                let mut a = locals.clone();
                if let Some(b) = binding {
                    a.remove(&b.text);
                } else {
                    narrow(c, true, &mut a);
                }
                let _ = self.block(yes, &mut a);
                let mut b_locals = locals.clone();
                if binding.is_none() {
                    narrow(c, false, &mut b_locals);
                }
                let _ = self.block(no, &mut b_locals);
                for m in mutated {
                    locals.remove(&m);
                }
                if binding.is_none()
                    && no.statements.is_empty()
                    && no.value.is_none()
                    && block_always_exits_loop(yes)
                {
                    narrow(c, false, locals);
                }
            }
            Statement::WhileBounded(cond, bound, body) => {
                let _ = self.expr(bound, locals);
                let mut mutated = HashSet::new();
                collect_expr_mutated_roots(cond, &mut mutated);
                collect_mutated_roots(body, &mut mutated);
                let mut loop_locals = locals.clone();
                for m in &mutated {
                    loop_locals.remove(m);
                    locals.remove(m);
                }
                let _ = self.expr(cond, &mut loop_locals);
                narrow(cond, true, &mut loop_locals);
                let _ = self.block(body, &mut loop_locals);
            }
            Statement::ForRange(n, first, end, body) => {
                let _ = self.expr(first, locals);
                let _ = self.expr(end, locals);
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                let mut loop_locals = locals.clone();
                for m in &mutated {
                    loop_locals.remove(m);
                    locals.remove(m);
                }
                loop_locals.insert(n.text.clone(), INT_RANGE);
                let _ = self.block(body, &mut loop_locals);
            }
            Statement::ForArray(n, src, body) | Statement::ForSet(n, src, body, _) => {
                let _ = self.expr(src, locals);
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                let mut loop_locals = locals.clone();
                for m in &mutated {
                    loop_locals.remove(m);
                    locals.remove(m);
                }
                loop_locals.remove(&n.text);
                let _ = self.block(body, &mut loop_locals);
            }
            Statement::ForMap(k, v, src, body) => {
                let _ = self.expr(src, locals);
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                let mut loop_locals = locals.clone();
                for m in &mutated {
                    loop_locals.remove(m);
                    locals.remove(m);
                }
                loop_locals.remove(&k.text);
                loop_locals.remove(&v.text);
                let _ = self.block(body, &mut loop_locals);
            }
            Statement::ForReceiver(n, _, body) | Statement::ForDrained(n, _, body) => {
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                let mut loop_locals = locals.clone();
                for m in &mutated {
                    loop_locals.remove(m);
                    locals.remove(m);
                }
                loop_locals.remove(&n.text);
                let _ = self.block(body, &mut loop_locals);
            }
            Statement::ForOwnerMap(k, v, _, body) => {
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                let mut loop_locals = locals.clone();
                for m in &mutated {
                    loop_locals.remove(m);
                    locals.remove(m);
                }
                if let Some(k) = k {
                    loop_locals.remove(&k.text);
                }
                loop_locals.remove(&v.text);
                let _ = self.block(body, &mut loop_locals);
            }
            Statement::PayloadLet(n, e) => {
                let _ = self.expr(e, locals);
                locals.remove(&n.text);
            }
            Statement::Defer(_, body, _)
            | Statement::Spawn(_, body, _)
            | Statement::Branch(_, body, _) => {
                let mut sub = locals.clone();
                for m in &self.mutable_vars {
                    sub.remove(m);
                }
                let _ = self.block(body, &mut sub);
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                for m in mutated {
                    locals.remove(&m);
                }
            }
            Statement::Group { arms, bindings, .. } => {
                let mut mutated = HashSet::new();
                for (arm, _) in arms {
                    collect_mutated_roots(arm, &mut mutated);
                    let mut sub = locals.clone();
                    for m in &self.mutable_vars {
                        sub.remove(m);
                    }
                    let _ = self.block(arm, &mut sub);
                }
                for m in mutated {
                    locals.remove(&m);
                }
                for b in bindings {
                    locals.remove(&b.text);
                }
            }
            Statement::OpenScope(n, _, cleanup) => {
                if let Some((_, args)) = cleanup {
                    for a in args {
                        let _ = self.expr(a, locals);
                    }
                }
                locals.remove(&n.text);
            }
            _ => {}
        }
    }

    fn expr(&mut self, e: &Expr, locals: &mut Locals) -> Option<Interval> {
        let res = self.eval_expr(e, locals);
        if let Some([lo, _]) = res {
            if lo >= 0.0 && e.ty.is_some_and(Type::is_number) {
                self.non_neg.insert(std::ptr::from_ref(e));
            }
        }
        res
    }

    fn eval_expr(&mut self, e: &Expr, locals: &mut Locals) -> Option<Interval> {
        use ExprKind::*;
        match &e.kind {
            Inout(place) => {
                locals.remove(&place.root.text);
                None
            }
            Number(n) => Some([*n; 2]),
            Int(n) => Some([*n as f64; 2]),
            Name(n) => locals
                .get(&n.text)
                .copied()
                .or_else(|| default_range_for_type(e.ty)),
            Neg(x) if e.ty.is_some_and(Type::is_number) => {
                let [lo, hi] = self.expr(x, locals)?;
                Some([-hi, -lo])
            }
            NumericUnary(op, x) => {
                let r = self.expr(x, locals);
                match op {
                    numeric::Unary::ToNumber
                    | numeric::Unary::I32ToInt
                    | numeric::Unary::U32ToInt => r.or(Some(INT_RANGE)),
                    numeric::Unary::Sin | numeric::Unary::Cos => Some([-1.0, 1.0]),
                    numeric::Unary::Atan => Some([
                        -std::f64::consts::FRAC_PI_2,
                        std::f64::consts::FRAC_PI_2,
                    ]),
                    numeric::Unary::Rad => {
                        let factor = std::f64::consts::PI / 180.0;
                        r.and_then(|iv| numeric::finite_range(Op::Mul, iv, [factor, factor]))
                            .or(Some(FINITE))
                    }
                    _ => default_range_for_type(e.ty),
                }
            }
            MathOp(op, args) => {
                let arg_r: Vec<Option<Interval>> =
                    args.iter().map(|a| self.expr(a, locals)).collect();
                if !e.ty.is_some_and(Type::is_number) {
                    return default_range_for_type(e.ty);
                }
                match op {
                    numeric::MathOp::Pi => Some([std::f64::consts::PI; 2]),
                    numeric::MathOp::Sign => Some([-1.0, 1.0]),
                    numeric::MathOp::Atan2 => {
                        Some([-std::f64::consts::PI, std::f64::consts::PI])
                    }
                    numeric::MathOp::Noise => {
                        if arg_r.iter().all(|r| {
                            r.is_some_and(|[lo, hi]| lo >= -16_777_216.0 && hi <= 16_777_216.0)
                        }) {
                            self.noise_safe.insert(std::ptr::from_ref(e));
                        }
                        Some([-2.0, 2.0])
                    }
                    numeric::MathOp::Abs => {
                        let [lo, hi] = arg_r[0]?;
                        Some(if lo >= 0.0 {
                            [lo, hi]
                        } else if hi <= 0.0 {
                            [-hi, -lo]
                        } else {
                            [0.0, (-lo).max(hi)]
                        })
                    }
                    numeric::MathOp::Min => match (arg_r[0], arg_r[1]) {
                        (Some(a), Some(b)) => Some([a[0].min(b[0]), a[1].min(b[1])]),
                        (Some(a), None) => Some([-f64::MAX, a[1]]),
                        (None, Some(b)) => Some([-f64::MAX, b[1]]),
                        (None, None) => Some(FINITE),
                    },
                    numeric::MathOp::Max => match (arg_r[0], arg_r[1]) {
                        (Some(a), Some(b)) => Some([a[0].max(b[0]), a[1].max(b[1])]),
                        (Some(a), None) => Some([a[0], f64::MAX]),
                        (None, Some(b)) => Some([b[0], f64::MAX]),
                        (None, None) => Some(FINITE),
                    },
                    numeric::MathOp::Clamp => match (arg_r[1], arg_r[2]) {
                        (Some(lo), Some(hi)) => Some([lo[0].min(hi[0]), hi[1]]),
                        (_, Some(hi)) => Some([-f64::MAX, hi[1]]),
                        _ => Some(FINITE),
                    },
                }
            }
            Block(b) => {
                let mut mutated = HashSet::new();
                collect_mutated_roots(b, &mut mutated);
                let mut sub = locals.clone();
                let res = self.block(b, &mut sub);
                for m in mutated {
                    locals.remove(&m);
                }
                res
            }
            Call(name, args) => {
                let mut all_known = true;
                let mut arg_ivs = Vec::with_capacity(args.len());
                for arg in args {
                    let r = self.expr(arg, locals);
                    if r.is_none() {
                        all_known = false;
                    }
                    arg_ivs.push(r);
                }
                if let Some(out) = &mut self.outbound_calls {
                    out.push((name.text.clone(), arg_ivs));
                }
                if all_known {
                    if let Some(&summary) = self.summaries.get(&name.text) {
                        return Some(summary);
                    }
                }
                default_range_for_type(e.ty)
            }
            Bracket(name, args) => {
                let mut arg_ivs = Vec::with_capacity(args.len());
                for arg in args {
                    arg_ivs.push(self.expr(arg, locals));
                }
                if let Some(out) = &mut self.outbound_calls {
                    out.push((name.text.clone(), arg_ivs));
                }
                default_range_for_type(e.ty)
            }
            Default(value, fallback) => {
                let inner_r = match &value.kind {
                    Primitive(failure::Primitive::Pow, args) => {
                        for a in args {
                            let _ = self.expr(a, locals);
                        }
                        Some(FINITE)
                    }
                    Primitive(failure::Primitive::Sqrt, args) => {
                        let arg_r = self.expr(&args[0], locals);
                        let hi = arg_r
                            .map(|iv| iv[1].max(0.0).sqrt().min(SQRT_MAX))
                            .unwrap_or(SQRT_MAX);
                        Some([0.0, hi])
                    }
                    _ => self.expr(value, locals),
                };
                let fb_r = self.expr(fallback, locals);
                match (inner_r, fb_r) {
                    (Some(a), Some(b)) => Some([a[0].min(b[0]), a[1].max(b[1])]),
                    _ => default_range_for_type(e.ty),
                }
            }
            If(condition, yes, no) => {
                let _ = self.expr(condition, locals);
                let mut mutated = HashSet::new();
                collect_mutated_roots(yes, &mut mutated);
                collect_mutated_roots(no, &mut mutated);
                let mut a = locals.clone();
                let mut b = locals.clone();
                narrow(condition, true, &mut a);
                narrow(condition, false, &mut b);
                let yes_r = self.block(yes, &mut a);
                let no_r = self.block(no, &mut b);
                for m in mutated {
                    locals.remove(&m);
                }
                match (yes_r, no_r) {
                    (Some(y), Some(n)) => Some([y[0].min(n[0]), y[1].max(n[1])]),
                    _ => default_range_for_type(e.ty),
                }
            }
            IfLet(bound, init, yes, no) => {
                let _ = self.expr(init, locals);
                let mut mutated = HashSet::new();
                collect_mutated_roots(yes, &mut mutated);
                collect_mutated_roots(no, &mut mutated);
                let mut a = locals.clone();
                a.remove(&bound.text);
                let mut b = locals.clone();
                let yes_r = self.block(yes, &mut a);
                let no_r = self.block(no, &mut b);
                for m in mutated {
                    locals.remove(&m);
                }
                match (yes_r, no_r) {
                    (Some(y), Some(n)) => Some([y[0].min(n[0]), y[1].max(n[1])]),
                    _ => default_range_for_type(e.ty),
                }
            }
            Match(v, arms) => {
                let _ = self.expr(v, locals);
                let mut mutated = HashSet::new();
                let mut acc: Option<Interval> = None;
                let mut all = !arms.is_empty();
                for arm in arms {
                    collect_mutated_roots(&arm.body, &mut mutated);
                    let mut arm_locals = locals.clone();
                    for b in &arm.bindings {
                        arm_locals.remove(&b.text);
                    }
                    if let Some(r) = self.block(&arm.body, &mut arm_locals) {
                        acc = Some(match acc {
                            None => r,
                            Some(prev) => [prev[0].min(r[0]), prev[1].max(r[1])],
                        });
                    } else {
                        all = false;
                    }
                }
                for m in mutated {
                    locals.remove(&m);
                }
                if all {
                    acc
                } else {
                    default_range_for_type(e.ty)
                }
            }
            Bin(op @ (Op::Add | Op::Sub | Op::Mul | Op::Div), a, b)
                if e.ty.is_some_and(Type::is_number) =>
            {
                let same_square = matches!(op, Op::Mul)
                    && matches!((&a.kind, &b.kind), (Name(x), Name(y)) if x.text == y.text);
                let a = self.expr(a, locals);
                let b = self.expr(b, locals);
                // When a proof fails this operation keeps its runtime check.
                // An enclosing expression may use its finite normal result.
                let fallback = match (op, a, b) {
                    _ if same_square => [0.0, f64::MAX],
                    (Op::Add, Some(ar), Some(br)) if ar[0] >= 0.0 && br[0] >= 0.0 => {
                        [0.0, f64::MAX]
                    }
                    (Op::Mul, Some(ar), Some(br))
                        if (ar[0] >= 0.0 && br[0] >= 0.0) || (ar[1] <= 0.0 && br[1] <= 0.0) =>
                    {
                        [0.0, f64::MAX]
                    }
                    _ => FINITE,
                };
                let (Some(a), Some(b)) = (a, b) else {
                    return Some(fallback);
                };
                let Some(mut result) = numeric::finite_range(*op, a, b) else {
                    return Some(fallback);
                };
                if same_square {
                    result[0] = result[0].max(0.0);
                }
                self.sites.insert(
                    e,
                    FloatProof {
                        left_range: a,
                        right_range: b,
                        result_range: result,
                    },
                );
                Some(result)
            }
            Bin(Op::And, a, b) => {
                let _ = self.expr(a, locals);
                let mut rhs = locals.clone();
                narrow(a, true, &mut rhs);
                let _ = self.expr(b, &mut rhs);
                let mut m = HashSet::new();
                collect_expr_mutated_roots(b, &mut m);
                for v in m {
                    locals.remove(&v);
                }
                None
            }
            Bin(Op::Or, a, b) => {
                let _ = self.expr(a, locals);
                let mut rhs = locals.clone();
                narrow(a, false, &mut rhs);
                let _ = self.expr(b, &mut rhs);
                let mut m = HashSet::new();
                collect_expr_mutated_roots(b, &mut m);
                for v in m {
                    locals.remove(&v);
                }
                None
            }
            Bin(_, a, b)
            | ArrayRepeat(a, b)
            | MapGet(a, b, _)
            | MapOptionGet(a, b, _)
            | MapContains(a, b, _)
            | ArrayGet(a, b)
            | RobloxPropertyWrite(a, _, _, b)
            | ProfileScope(a, b) => {
                let _ = self.expr(a, locals);
                let _ = self.expr(b, locals);
                default_range_for_type(e.ty)
            }
            Realm(op) => {
                match op {
                    RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body) => {
                        let mut sub = locals.clone();
                        for m in &self.mutable_vars {
                            sub.remove(m);
                        }
                        let _ = self.block(body, &mut sub);
                        let mut mutated = HashSet::new();
                        collect_mutated_roots(body, &mut mutated);
                        for m in mutated {
                            locals.remove(&m);
                        }
                    }
                    RealmExpr::Await(x) | RealmExpr::Dispose(x) => {
                        let _ = self.expr(x, locals);
                    }
                    _ => {}
                }
                default_range_for_type(e.ty)
            }
            Return(Some(x)) => {
                match self.expr(x, locals) {
                    Some(iv) => {
                        self.ret_range = Some(match self.ret_range {
                            None => iv,
                            Some(prev) => [prev[0].min(iv[0]), prev[1].max(iv[1])],
                        });
                    }
                    None => {
                        self.ret_unknown = true;
                    }
                }
                None
            }
            Return(None) => None,
            Not(x)
            | Neg(x)
            | BitNot(x)
            | Field(x, _)
            | CheckedPayload(x)
            | ExtractOption(x)
            | ConstructionBound(_, _, x)
            | Try(x)
            | Rebind(x)
            | Atom(_, x)
            | Sleep(x)
            | JsonEncode(x)
            | JsonDecode(_, _, x)
            | RobloxPropertyRead(x, ..)
            | RemoteSend(_, _, x)
            | OptionBlock(x) => {
                let _ = self.expr(x, locals);
                default_range_for_type(e.ty)
            }
            Transform(param, body) => {
                let mut sub = locals.clone();
                for m in &self.mutable_vars {
                    sub.remove(m);
                }
                sub.remove(&param.text);
                let _ = self.expr(body, &mut sub);
                None
            }
            EventHandler(params, body) | Closure(params, body) => {
                let mut sub = locals.clone();
                for m in &self.mutable_vars {
                    sub.remove(m);
                }
                for p in params {
                    sub.remove(&p.text);
                }
                let saved_ret = self.ret_range.take();
                let saved_unk = std::mem::replace(&mut self.ret_unknown, false);
                let _ = self.block(body, &mut sub);
                self.ret_range = saved_ret;
                self.ret_unknown = saved_unk;
                None
            }
            Parallel(op, xs) => {
                let worker_idx = if op.has_shared() { 2 } else { 1 };
                let mut first_iv = None;
                for (i, a) in xs.iter().enumerate() {
                    if i == worker_idx {
                        if let Closure(params, body) = &a.kind {
                            let mut sub = locals.clone();
                            for m in &self.mutable_vars {
                                sub.remove(m);
                            }
                            for p in params {
                                sub.remove(&p.text);
                            }
                            if !op.is_map() && !params.is_empty() && params[0].text != "_" {
                                let hi = first_iv
                                    .map(|iv: Interval| (iv[1] - 1.0).max(0.0).min(MAX_INT as f64))
                                    .unwrap_or(MAX_INT as f64);
                                sub.insert(params[0].text.clone(), [0.0, hi]);
                            }
                            let saved_ret = self.ret_range.take();
                            let saved_unk = std::mem::replace(&mut self.ret_unknown, false);
                            let _ = self.block(body, &mut sub);
                            self.ret_range = saved_ret;
                            self.ret_unknown = saved_unk;
                            continue;
                        }
                    }
                    let r = self.expr(a, locals);
                    if i == 0 {
                        first_iv = r;
                    }
                }
                default_range_for_type(e.ty)
            }
            Array(xs)
            | Tuple(xs)
            | Engine(_, xs)
            | Variant(_, xs)
            | Instantiate(_, _, _, xs)
            | Primitive(_, xs)
            | StringOp(_, xs)
            | ChannelOp(_, _, xs)
            | RemoteEvent(_, _, _, xs)
            | Signal(_, _, _, xs) => {
                for a in xs {
                    let _ = self.expr(a, locals);
                }
                default_range_for_type(e.ty)
            }
            Method(base, _, args) | Invoke(base, args) => {
                let _ = self.expr(base, locals);
                for a in args {
                    let _ = self.expr(a, locals);
                }
                default_range_for_type(e.ty)
            }
            Construct(_, _, fields, base) => {
                for (_, v) in fields {
                    let _ = self.expr(v, locals);
                }
                if let Some(b) = base {
                    let _ = self.expr(b, locals);
                }
                None
            }
            PackRecord(_, fields) => {
                for (_, v) in fields {
                    let _ = self.expr(v, locals);
                }
                None
            }
            OwnerMapContains(_, k, _) => {
                let _ = self.expr(k, locals);
                None
            }
            OwnerMapOp(_, _, k, _, input, limit) => {
                let _ = self.expr(k, locals);
                if let Some(v) = input {
                    let _ = self.expr(v, locals);
                }
                if let Some(v) = limit {
                    let _ = self.expr(v, locals);
                }
                None
            }
            _ => default_range_for_type(e.ty),
        }
    }
}

// Keep endpoints inclusive even for strict comparisons. This can retain an
// unnecessary check, but lets both signed zeros share one interval endpoint.
fn narrow(condition: &Expr, truth: bool, locals: &mut Locals) {
    if let ExprKind::Not(inner) = &condition.kind {
        narrow(inner, !truth, locals);
        return;
    }
    let ExprKind::Bin(op, left, right) = &condition.kind else {
        return;
    };
    if matches!((op, truth), (Op::And, true) | (Op::Or, false)) {
        narrow(left, truth, locals);
        narrow(right, truth, locals);
        return;
    }
    let (name, bound, effective_op) = match (&left.kind, &right.kind) {
        (ExprKind::Name(n), _) if right.ty.is_some_and(Type::is_number) => {
            let Some(b) = check::literal_number(right) else {
                return;
            };
            (&n.text, b, *op)
        }
        (_, ExprKind::Name(n)) if left.ty.is_some_and(Type::is_number) => {
            let Some(b) = check::literal_number(left) else {
                return;
            };
            let flipped = match op {
                Op::Lt => Op::Gt,
                Op::Le => Op::Ge,
                Op::Gt => Op::Lt,
                Op::Ge => Op::Le,
                Op::Eq => Op::Eq,
                Op::Ne => Op::Ne,
                _ => return,
            };
            (&n.text, b, flipped)
        }
        _ => return,
    };
    let Some(range) = locals.get_mut(name) else {
        return;
    };
    match (effective_op, truth) {
        (Op::Lt | Op::Le, true) | (Op::Gt | Op::Ge, false) => range[1] = range[1].min(bound),
        (Op::Gt | Op::Ge, true) | (Op::Lt | Op::Le, false) => range[0] = range[0].max(bound),
        (Op::Eq, true) | (Op::Ne, false) => {
            range[0] = range[0].max(bound);
            range[1] = range[1].min(bound);
        }
        _ => (),
    }
    if range[0] > range[1] {
        locals.remove(name);
    }
}
