//! Evidence for removing a particular checked operation from typed Luau.
use super::*;
use crate::emit::expr_has_inout;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
mod float;
pub use float::FloatProof;
pub(crate) use float::FloatProofs;

/// floor(sqrt(MAX_INT)): 94_906_265^2 = 9_007_199_136_248_225 <= MAX_INT < 94_906_266^2.
const SQRT_MAX_INT: i64 = 94_906_265;

#[derive(Clone, Debug, serde::Serialize)]
pub struct Premise {
    pub kind: &'static str,
    pub span: Span,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct RangeProof {
    pub input: String,
    pub input_range: [i64; 2],
    pub result_range: [i64; 2],
    pub premises: Vec<Premise>,
    #[serde(skip)]
    pub(crate) may_neg_zero: bool,
}

#[derive(Debug, serde::Serialize)]
pub struct CheckSite {
    pub function: String,
    pub file: Option<PathBuf>,
    pub span: Span,
    pub operation: &'static str,
    pub status: &'static str,
    pub proof: Option<RangeProof>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub float_proof: Option<FloatProof>,
}

#[derive(Clone, Debug)]
struct Range {
    lo: i64,
    hi: i64,
    premises: Vec<Premise>,
}

impl Range {
    fn full(premises: Vec<Premise>) -> Self {
        Self {
            lo: -MAX_INT,
            hi: MAX_INT,
            premises,
        }
    }

    fn constant(v: i64) -> Self {
        Self {
            lo: v,
            hi: v,
            premises: Vec::new(),
        }
    }

    fn is_non_empty(&self) -> bool {
        self.lo <= self.hi
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SymLen {
    /// Exact length equals immutable integer variable `n` (from `Array.repeat(_, n)` or `let n = arr.len()`).
    Var(String),
    /// Exact length equals `a * b` (e.g. `Array.repeat(_, n * n)` or `let total = n * n`).
    Prod(String, String),
    /// Exact length equals `n + k` with `k >= 0` (from `Array.repeat(_, n + k)`).
    VarPlus(String, i64),
    /// Exact constant length `k >= 0`.
    Const(i64),
}

impl SymLen {
    fn mentions(&self, var: &str) -> bool {
        match self {
            Self::Var(v) | Self::VarPlus(v, _) => v == var,
            Self::Prod(a, b) => a == var || b == var,
            Self::Const(_) => false,
        }
    }
}

#[derive(Clone, Debug)]
enum SymDef {
    /// `let total = a * b`
    Prod(String, String),
    /// `let row_off = (row + row_off) * stride`
    RowOff {
        row: String,
        row_off: i64,
        stride: String,
    },
    /// `let idx = (row + row_off) * stride + (col + col_off)`
    Grid2D {
        row: String,
        row_off: i64,
        col: String,
        col_off: i64,
        stride: String,
    },
    /// `let n = arr.len()`
    LenOf(String),
}

impl SymDef {
    fn mentions(&self, var: &str) -> bool {
        match self {
            Self::Prod(a, b) => a == var || b == var,
            Self::RowOff { row, stride, .. } => row == var || stride == var,
            Self::Grid2D {
                row, col, stride, ..
            } => row == var || col == var || stride == var,
            Self::LenOf(k) => root_of_key(k) == var,
        }
    }
}

fn root_of_key(key: &str) -> &str {
    key.split('.').next().unwrap_or(key)
}

fn place_key(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Name(n) => Some(n.text.clone()),
        ExprKind::Field(base, f) => place_key(base).map(|b| format!("{b}.{}", f.text)),
        _ => None,
    }
}

#[derive(Clone, Default)]
struct Env {
    /// Concrete integer intervals for tracked variables.
    ranges: HashMap<String, Range>,
    /// Symbolic definitions of immutable variables.
    sym_defs: HashMap<String, SymDef>,
    /// `upper_margin[x][u] = m` (with `m >= 0`) means `x + m < u` (i.e. `x <= u - 1 - m`).
    /// Special key `#arr` denotes `arr.len()`.
    upper_margin: HashMap<String, HashMap<String, i64>>,
    /// Known exact lengths of tracked arrays (keyed by `place_key`).
    array_lens: HashMap<String, Vec<SymLen>>,
    /// Variables declared `var` or `inout`.
    mutable_vars: HashSet<String>,
}

impl Env {
    fn is_immutable(&self, name: &str) -> bool {
        !self.mutable_vars.contains(name)
    }

    fn invalidate_var(&mut self, name: &str) {
        self.ranges.remove(name);
        self.sym_defs.remove(name);
        self.sym_defs.retain(|_, def| !def.mentions(name));
        self.upper_margin.remove(name);
        let hash_prefix = format!("#{name}");
        let hash_dot = format!("#{name}.");
        for map in self.upper_margin.values_mut() {
            map.remove(name);
            map.retain(|k, _| k != &hash_prefix && !k.starts_with(&hash_dot));
        }
        let dot_prefix = format!("{name}.");
        self.array_lens
            .retain(|k, _| k != name && !k.starts_with(&dot_prefix));
        for lens in self.array_lens.values_mut() {
            lens.retain(|l| !l.mentions(name));
        }
    }

    fn add_upper_margin(&mut self, var: &str, bound: String, margin: i64) {
        if margin < 0 || bound == var {
            return;
        }
        let entry = self
            .upper_margin
            .entry(var.to_owned())
            .or_default()
            .entry(bound)
            .or_insert(margin);
        if margin > *entry {
            *entry = margin;
        }
    }

    fn tighten_upper_from_bound(&mut self, var: &str, bound: &str, margin: i64) {
        if let Some(u_range) = self.ranges.get(bound) {
            let max_v = (u_range.hi as i128 - 1 - margin as i128)
                .clamp(-MAX_INT as i128, MAX_INT as i128) as i64;
            if let Some(r) = self.ranges.get_mut(var) {
                r.hi = r.hi.min(max_v);
            }
        }
    }

    fn record_square_bound(&mut self, var: &str, span: Span) {
        if !self.is_immutable(var) {
            return;
        }
        let entry = self
            .ranges
            .entry(var.to_owned())
            .or_insert_with(|| Range::full(Vec::new()));
        let new_lo = entry.lo.max(-SQRT_MAX_INT);
        let new_hi = entry.hi.min(SQRT_MAX_INT);
        if new_lo > entry.lo || new_hi < entry.hi {
            entry.lo = new_lo;
            entry.hi = new_hi;
            entry.premises.push(Premise {
                kind: "square-bound",
                span,
            });
        }
    }
}

// Key by typed node identity. Lowering may give distinct expressions the same span.
type OutboundIntCall = (String, Vec<Option<(i64, i64)>>);

#[derive(Default)]
pub(crate) struct Proofs {
    ranges: HashMap<*const Expr, RangeProof>,
    in_bounds_sets: HashSet<*const Statement>,
    in_bounds_gets: HashSet<*const Expr>,
    div_floor_safe: HashSet<*const Expr>,
    mod_safe: HashSet<*const Expr>,
    outbound_calls: Vec<OutboundIntCall>,
}

impl Proofs {
    pub(crate) fn for_module(
        module: &Module,
        external_entry: Option<&str>,
        include_tests: bool,
    ) -> HashMap<String, Self> {
        let opaque = collect_opaque_callers(module, external_entry, include_tests);
        let mut call_arg_ranges: HashMap<String, Vec<Option<(i64, i64)>>> = HashMap::new();
        let mut call_counts: HashMap<String, usize> = HashMap::new();
        let mut result = HashMap::new();
        // `module.order` places direct callees before callers; iterating in reverse
        // visits every caller before every non-recursive private callee.
        for &idx in module.order.iter().rev() {
            let f = &module.functions[idx];
            let param_hints = if !opaque.contains(&f.name.text)
                && call_counts.get(&f.name.text).copied().unwrap_or(0) > 0
            {
                call_arg_ranges.get(&f.name.text).map(Vec::as_slice)
            } else {
                None
            };
            let mut proofs = Self::for_body_with_hints(f, &module.applied, param_hints);
            for (callee, args) in proofs.outbound_calls.drain(..) {
                *call_counts.entry(callee.clone()).or_insert(0) += 1;
                match call_arg_ranges.get_mut(&callee) {
                    None => {
                        call_arg_ranges.insert(callee, args);
                    }
                    Some(existing) => {
                        for (slot, next) in existing.iter_mut().zip(args) {
                            match (slot.as_mut(), next) {
                                (Some((lo, hi)), Some((nlo, nhi))) => {
                                    *lo = (*lo).min(nlo);
                                    *hi = (*hi).max(nhi);
                                }
                                _ => {
                                    *slot = None;
                                }
                            }
                        }
                    }
                }
            }
            result.insert(f.name.text.clone(), proofs);
        }
        result
    }

    fn for_body_with_hints(
        f: &Function,
        applied: &[Applied],
        param_hints: Option<&[Option<(i64, i64)>]>,
    ) -> Self {
        let mut proofs = Self::default();
        let mut env = Env::default();
        for (i, ((n, ty), inout)) in f.params.iter().zip(&f.inout).enumerate() {
            if *inout {
                env.mutable_vars.insert(n.text.clone());
                continue;
            }
            if *ty == Type::Int {
                let mut lo = -MAX_INT;
                let mut hi = MAX_INT;
                let mut premises = vec![Premise {
                    kind: "entry-int",
                    span: n.span,
                }];
                if let Some(Some((hlo, hhi))) = param_hints.and_then(|h| h.get(i)) {
                    if *hlo <= *hhi && (*hlo > lo || *hhi < hi) {
                        lo = lo.max(*hlo);
                        hi = hi.min(*hhi);
                        premises.push(Premise {
                            kind: "caller-range",
                            span: n.span,
                        });
                    }
                }
                env.ranges.insert(n.text.clone(), Range { lo, hi, premises });
            }
        }
        if f.checked_entry {
            for pre in &f.requires {
                narrow(&mut env, pre, true, "checked-requires");
            }
        }
        proofs.block(&f.body, &mut env, applied);
        proofs
    }

    pub(crate) fn get(&self, expr: &Expr) -> Option<&RangeProof> {
        self.ranges.get(&std::ptr::from_ref(expr))
    }

    pub(crate) fn is_set_in_bounds(&self, stmt: &Statement) -> bool {
        self.in_bounds_sets.contains(&std::ptr::from_ref(stmt))
    }

    pub(crate) fn is_get_in_bounds(&self, expr: &Expr) -> bool {
        self.in_bounds_gets.contains(&std::ptr::from_ref(expr))
    }

    pub(crate) fn is_div_floor_safe(&self, expr: &Expr) -> bool {
        self.div_floor_safe.contains(&std::ptr::from_ref(expr))
    }

    pub(crate) fn is_mod_safe(&self, expr: &Expr) -> bool {
        self.mod_safe.contains(&std::ptr::from_ref(expr))
    }

    fn block(&mut self, b: &Block, env: &mut Env, applied: &[Applied]) {
        for stmt in &b.statements {
            self.statement(stmt, env, applied);
        }
        if let Some(value) = &b.value {
            self.expr(value, env, applied);
        }
    }

    fn statement(&mut self, stmt: &Statement, env: &mut Env, applied: &[Applied]) {
        match stmt {
            Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                let is_var = matches!(stmt, Statement::Var(..));
                self.expr(e, env, applied);
                record_unconditional_squares(e, env);
                let rhs_range = if e.ty == Some(Type::Int) {
                    eval_range(e, env).or_else(|| Some(Range::full(Vec::new())))
                } else {
                    None
                };
                let rhs_sym = if !is_var && e.ty == Some(Type::Int) {
                    extract_sym_def(e, env).filter(|d| !d.mentions(&n.text))
                } else {
                    None
                };
                let rhs_uppers = if e.ty == Some(Type::Int) {
                    extract_upper_margins(e, env)
                        .into_iter()
                        .filter(|(u, _)| u != &n.text)
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                let rhs_arr_lens = extract_array_lens(e, env, applied)
                    .into_iter()
                    .filter(|l| !l.mentions(&n.text))
                    .collect::<Vec<_>>();
                let len_of_arr = match &rhs_sym {
                    Some(SymDef::LenOf(arr_k)) if root_of_key(arr_k) != n.text => {
                        Some(arr_k.clone())
                    }
                    _ => None,
                };
                env.invalidate_var(&n.text);
                if is_var {
                    env.mutable_vars.insert(n.text.clone());
                } else {
                    env.mutable_vars.remove(&n.text);
                }
                if let Some(r) = rhs_range {
                    env.ranges.insert(n.text.clone(), r);
                }
                if let Some(sym) = rhs_sym {
                    env.sym_defs.insert(n.text.clone(), sym);
                }
                for (u, m) in rhs_uppers {
                    env.add_upper_margin(&n.text, u.clone(), m);
                    env.tighten_upper_from_bound(&n.text, &u, m);
                }
                if !rhs_arr_lens.is_empty() {
                    env.array_lens.insert(n.text.clone(), rhs_arr_lens);
                }
                if let Some(arr_k) = len_of_arr {
                    env.array_lens
                        .entry(arr_k)
                        .or_default()
                        .push(SymLen::Var(n.text.clone()));
                }
            }
            Statement::LetTuple(names, e) => {
                self.expr(e, env, applied);
                record_unconditional_squares(e, env);
                for n in names {
                    if n.text != "_" {
                        env.invalidate_var(&n.text);
                        env.mutable_vars.remove(&n.text);
                    }
                }
            }
            Statement::Assign(place, e) => {
                self.expr(e, env, applied);
                record_unconditional_squares(e, env);
                if place.fields.is_empty() {
                    let rhs_range = if e.ty == Some(Type::Int) {
                        eval_range(e, env)
                    } else {
                        None
                    };
                    let rhs_uppers = if e.ty == Some(Type::Int) {
                        extract_upper_margins(e, env)
                            .into_iter()
                            .filter(|(u, _)| u != &place.root.text)
                            .collect::<Vec<_>>()
                    } else {
                        Vec::new()
                    };
                    let rhs_arr_lens = extract_array_lens(e, env, applied)
                        .into_iter()
                        .filter(|l| !l.mentions(&place.root.text))
                        .collect::<Vec<_>>();
                    env.invalidate_var(&place.root.text);
                    env.mutable_vars.insert(place.root.text.clone());
                    if let Some(r) = rhs_range {
                        env.ranges.insert(place.root.text.clone(), r);
                    }
                    for (u, m) in rhs_uppers {
                        env.add_upper_margin(&place.root.text, u.clone(), m);
                        env.tighten_upper_from_bound(&place.root.text, &u, m);
                    }
                    if !rhs_arr_lens.is_empty() {
                        env.array_lens.insert(place.root.text.clone(), rhs_arr_lens);
                    }
                } else {
                    env.invalidate_var(&place.root.text);
                }
            }
            Statement::ArraySet(place, index, value) => {
                self.expr(index, env, applied);
                self.expr(value, env, applied);
                if place.fields.is_empty()
                    && !expr_has_inout(index)
                    && !expr_has_inout(value)
                    && !matches!(
                        value.ty.and_then(|t| Applied::of(t, applied)),
                        Some(Applied::Option(_))
                    )
                    && is_in_bounds(&place.root.text, index, env)
                {
                    self.in_bounds_sets.insert(std::ptr::from_ref(stmt));
                }
            }
            Statement::IndexSet(place, index, value) => {
                self.expr(index, env, applied);
                self.expr(value, env, applied);
                env.invalidate_var(&place.root.text);
            }
            Statement::MapSet(place, k, v, _) => {
                self.expr(k, env, applied);
                self.expr(v, env, applied);
                env.invalidate_var(&place.root.text);
            }
            Statement::MapRemove(place, k, _) => {
                self.expr(k, env, applied);
                env.invalidate_var(&place.root.text);
            }
            Statement::Assert(e) => {
                self.expr(e, env, applied);
                narrow(env, e, true, "assert");
            }
            Statement::Discard(e) => {
                self.expr(e, env, applied);
                record_unconditional_squares(e, env);
            }
            Statement::If(binding, c, yes, no) => {
                self.expr(c, env, applied);
                let mut mutated = HashSet::new();
                collect_mutated_roots(yes, &mut mutated);
                collect_mutated_roots(no, &mut mutated);
                let mut yes_env = env.clone();
                if let Some(b) = binding {
                    yes_env.invalidate_var(&b.text);
                    yes_env.mutable_vars.remove(&b.text);
                } else {
                    narrow(&mut yes_env, c, true, "guard-true");
                }
                self.block(yes, &mut yes_env, applied);
                let mut no_env = env.clone();
                if binding.is_none() {
                    narrow(&mut no_env, c, false, "guard-false");
                }
                self.block(no, &mut no_env, applied);
                for m in mutated {
                    env.invalidate_var(&m);
                }
                if binding.is_none()
                    && no.statements.is_empty()
                    && no.value.is_none()
                    && block_always_exits_loop(yes)
                {
                    narrow(env, c, false, "guard-false");
                }
            }
            Statement::WhileBounded(cond, bound, body) => {
                self.expr(bound, env, applied);
                let mut cond_mutated = HashSet::new();
                collect_expr_mutated_roots(cond, &mut cond_mutated);
                let mut mutated = cond_mutated.clone();
                collect_mutated_roots(body, &mut mutated);
                let preserved_lo: Vec<(String, i64)> = mutated
                    .iter()
                    .filter_map(|m| {
                        let lo = env.ranges.get(m).filter(|r| r.is_non_empty() && r.lo >= 0)?.lo;
                        (!cond_mutated.contains(m) && is_monotone_non_decreasing(m, body, env))
                            .then(|| (m.clone(), lo))
                    })
                    .collect();
                let mut loop_env = env.clone();
                for m in &mutated {
                    loop_env.invalidate_var(m);
                    env.invalidate_var(m);
                }
                for (m, lo) in preserved_lo {
                    loop_env.ranges.insert(
                        m,
                        Range {
                            lo,
                            hi: MAX_INT,
                            premises: Vec::new(),
                        },
                    );
                }
                self.expr(cond, &mut loop_env, applied);
                narrow(&mut loop_env, cond, true, "guard-true");
                self.block(body, &mut loop_env, applied);
            }
            Statement::ForRange(n, first, end, body) => {
                self.expr(first, env, applied);
                self.expr(end, env, applied);
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                let preserved_lo: Vec<(String, i64)> = mutated
                    .iter()
                    .filter_map(|m| {
                        let lo = env.ranges.get(m).filter(|r| r.is_non_empty() && r.lo >= 0)?.lo;
                        is_monotone_non_decreasing(m, body, env).then(|| (m.clone(), lo))
                    })
                    .collect();
                let mut loop_env = env.clone();
                for m in &mutated {
                    loop_env.invalidate_var(m);
                    env.invalidate_var(m);
                }
                for (m, lo) in preserved_lo {
                    loop_env.ranges.insert(
                        m,
                        Range {
                            lo,
                            hi: MAX_INT,
                            premises: Vec::new(),
                        },
                    );
                }
                let first_r = eval_range(first, &loop_env).unwrap_or_else(|| Range::full(Vec::new()));
                let end_r = eval_range(end, &loop_env).unwrap_or_else(|| Range::full(Vec::new()));
                let end_uppers = extract_range_end_uppers(end, &loop_env);
                let end_var = match &end.kind {
                    ExprKind::Name(u) if loop_env.is_immutable(&u.text) && u.text != n.text => {
                        Some(u.text.clone())
                    }
                    _ => None,
                };
                loop_env.invalidate_var(&n.text);
                loop_env.mutable_vars.remove(&n.text);
                let hi = (end_r.hi as i128 - 1).clamp(-MAX_INT as i128, MAX_INT as i128) as i64;
                let mut premises = first_r.premises;
                premises.extend(end_r.premises);
                premises.push(Premise {
                    kind: "for-range",
                    span: n.span,
                });
                loop_env.ranges.insert(
                    n.text.clone(),
                    Range {
                        lo: first_r.lo,
                        hi,
                        premises,
                    },
                );
                for (u, m) in end_uppers {
                    if u != n.text {
                        loop_env.add_upper_margin(&n.text, u.clone(), m);
                        loop_env.tighten_upper_from_bound(&n.text, &u, m);
                    }
                }
                if let Some(u) = end_var {
                    if first_r.lo >= 0 && first_r.lo < MAX_INT {
                        let min_u = first_r.lo + 1;
                        if let Some(ur) = loop_env.ranges.get_mut(&u) {
                            ur.lo = ur.lo.max(min_u);
                        }
                    }
                }
                self.block(body, &mut loop_env, applied);
            }
            Statement::ForArray(n, src, body) | Statement::ForSet(n, src, body, _) => {
                self.expr(src, env, applied);
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                let mut loop_env = env.clone();
                for m in &mutated {
                    loop_env.invalidate_var(m);
                    env.invalidate_var(m);
                }
                loop_env.invalidate_var(&n.text);
                loop_env.mutable_vars.remove(&n.text);
                self.block(body, &mut loop_env, applied);
            }
            Statement::ForMap(k, v, src, body) => {
                self.expr(src, env, applied);
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                let mut loop_env = env.clone();
                for m in &mutated {
                    loop_env.invalidate_var(m);
                    env.invalidate_var(m);
                }
                loop_env.invalidate_var(&k.text);
                loop_env.mutable_vars.remove(&k.text);
                loop_env.invalidate_var(&v.text);
                loop_env.mutable_vars.remove(&v.text);
                self.block(body, &mut loop_env, applied);
            }
            Statement::ForReceiver(n, _, body) | Statement::ForDrained(n, _, body) => {
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                let mut loop_env = env.clone();
                for m in &mutated {
                    loop_env.invalidate_var(m);
                    env.invalidate_var(m);
                }
                loop_env.invalidate_var(&n.text);
                loop_env.mutable_vars.remove(&n.text);
                self.block(body, &mut loop_env, applied);
            }
            Statement::ForOwnerMap(k, v, _, body) => {
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                let mut loop_env = env.clone();
                for m in &mutated {
                    loop_env.invalidate_var(m);
                    env.invalidate_var(m);
                }
                if let Some(k) = k {
                    loop_env.invalidate_var(&k.text);
                    loop_env.mutable_vars.remove(&k.text);
                }
                loop_env.invalidate_var(&v.text);
                loop_env.mutable_vars.remove(&v.text);
                self.block(body, &mut loop_env, applied);
            }
            Statement::PayloadLet(n, e) => {
                self.expr(e, env, applied);
                env.invalidate_var(&n.text);
                env.mutable_vars.remove(&n.text);
            }
            Statement::Defer(_, body, _)
            | Statement::Spawn(_, body, _)
            | Statement::Branch(_, body, _) => {
                let mut sub = env.clone();
                let mutables: Vec<_> = sub.mutable_vars.iter().cloned().collect();
                for m in mutables {
                    sub.invalidate_var(&m);
                }
                self.block(body, &mut sub, applied);
                let mut mutated = HashSet::new();
                collect_mutated_roots(body, &mut mutated);
                for m in mutated {
                    env.invalidate_var(&m);
                }
            }
            Statement::Group { arms, bindings, .. } => {
                let mut mutated = HashSet::new();
                for (arm, _) in arms {
                    collect_mutated_roots(arm, &mut mutated);
                    let mut sub = env.clone();
                    let mutables: Vec<_> = sub.mutable_vars.iter().cloned().collect();
                    for m in mutables {
                        sub.invalidate_var(&m);
                    }
                    self.block(arm, &mut sub, applied);
                }
                for m in mutated {
                    env.invalidate_var(&m);
                }
                for b in bindings {
                    env.invalidate_var(&b.text);
                }
            }
            Statement::OpenScope(n, _, cleanup) => {
                if let Some((_, args)) = cleanup {
                    for a in args {
                        self.expr(a, env, applied);
                    }
                }
                env.invalidate_var(&n.text);
            }
            Statement::Channel(a, b, _, _) => {
                env.invalidate_var(&a.text);
                env.invalidate_var(&b.text);
            }
            Statement::UnpackRecord(_, fields, _) => {
                for (_, b) in fields {
                    env.invalidate_var(&b.text);
                }
            }
            Statement::MoveOwner(n, _)
            | Statement::SenderCopy(n, _)
            | Statement::MoveEndpoint(n, _)
            | Statement::DrainOwnerMap(n, _)
            | Statement::FinishQueue(n, _, _) => {
                env.invalidate_var(&n.text);
            }
            Statement::Own(..) | Statement::PassOwner(..) | Statement::Drain(..) => {}
        }
    }

    fn expr(&mut self, e: &Expr, env: &mut Env, applied: &[Applied]) {
        use ExprKind::*;
        match &e.kind {
            Inout(place) => {
                env.invalidate_var(&place.root.text);
            }
            If(c, yes, no) => {
                self.expr(c, env, applied);
                let mut mutated = HashSet::new();
                collect_mutated_roots(yes, &mut mutated);
                collect_mutated_roots(no, &mut mutated);
                let mut yes_env = env.clone();
                narrow(&mut yes_env, c, true, "guard-true");
                self.block(yes, &mut yes_env, applied);
                let mut no_env = env.clone();
                narrow(&mut no_env, c, false, "guard-false");
                self.block(no, &mut no_env, applied);
                for m in mutated {
                    env.invalidate_var(&m);
                }
            }
            IfLet(b, c, yes, no) => {
                self.expr(c, env, applied);
                let mut mutated = HashSet::new();
                collect_mutated_roots(yes, &mut mutated);
                collect_mutated_roots(no, &mut mutated);
                let mut yes_env = env.clone();
                yes_env.invalidate_var(&b.text);
                yes_env.mutable_vars.remove(&b.text);
                self.block(yes, &mut yes_env, applied);
                let mut no_env = env.clone();
                self.block(no, &mut no_env, applied);
                for m in mutated {
                    env.invalidate_var(&m);
                }
            }
            Block(b) => {
                let mut mutated = HashSet::new();
                collect_mutated_roots(b, &mut mutated);
                let mut sub = env.clone();
                self.block(b, &mut sub, applied);
                for m in mutated {
                    env.invalidate_var(&m);
                }
            }
            Match(v, arms) => {
                self.expr(v, env, applied);
                let mut mutated = HashSet::new();
                for arm in arms {
                    collect_mutated_roots(&arm.body, &mut mutated);
                    let mut arm_env = env.clone();
                    for b in &arm.bindings {
                        if b.text != "_" {
                            arm_env.invalidate_var(&b.text);
                            arm_env.mutable_vars.remove(&b.text);
                        }
                    }
                    self.block(&arm.body, &mut arm_env, applied);
                }
                for m in mutated {
                    env.invalidate_var(&m);
                }
            }
            Bin(op @ (Op::Add | Op::Sub | Op::Mul), a, b) if e.ty == Some(Type::Int) => {
                self.expr(a, env, applied);
                self.expr(b, env, applied);
                if let Some(proof) = prove_int_bin(*op, a, b, env) {
                    self.ranges.insert(std::ptr::from_ref(e), proof);
                }
            }
            Neg(x) if e.ty == Some(Type::Int) => {
                self.expr(x, env, applied);
                if let Some(r) = eval_range(x, env) {
                    let lo = -(r.hi as i128);
                    let hi = -(r.lo as i128);
                    if r.is_non_empty() && lo >= -MAX_INT as i128 && hi <= MAX_INT as i128 {
                        let input = match &x.kind {
                            Name(n) => n.text.clone(),
                            _ => "expr".into(),
                        };
                        self.ranges.insert(
                            std::ptr::from_ref(e),
                            RangeProof {
                                input,
                                input_range: [r.lo, r.hi],
                                result_range: [lo as i64, hi as i64],
                                premises: r.premises,
                                may_neg_zero: false,
                            },
                        );
                    }
                }
            }
            ArrayGet(base, index) => {
                self.expr(base, env, applied);
                self.expr(index, env, applied);
                if !expr_has_inout(index)
                    && !matches!(
                        e.ty.and_then(|t| Applied::of(t, applied)),
                        Some(Applied::Option(_))
                    )
                {
                    if let Some(arr_k) = place_key(base) {
                        if is_in_bounds(&arr_k, index, env) {
                            self.in_bounds_gets.insert(std::ptr::from_ref(e));
                        }
                    }
                }
            }
            ExprKind::Return(Some(a)) => {
                self.expr(a, env, applied);
            }
            Bin(Op::And, a, b) => {
                self.expr(a, env, applied);
                let mut rhs_env = env.clone();
                narrow(&mut rhs_env, a, true, "guard-true");
                self.expr(b, &mut rhs_env, applied);
                let mut m = HashSet::new();
                collect_expr_mutated_roots(b, &mut m);
                for v in m {
                    env.invalidate_var(&v);
                }
            }
            Bin(Op::Or, a, b) => {
                self.expr(a, env, applied);
                let mut rhs_env = env.clone();
                narrow(&mut rhs_env, a, false, "guard-false");
                self.expr(b, &mut rhs_env, applied);
                let mut m = HashSet::new();
                collect_expr_mutated_roots(b, &mut m);
                for v in m {
                    env.invalidate_var(&v);
                }
            }
            Bin(_, a, b)
            | ArrayRepeat(a, b)
            | MapGet(a, b, _)
            | MapOptionGet(a, b, _)
            | MapContains(a, b, _)
            | Default(a, b)
            | RobloxPropertyWrite(a, _, _, b)
            | ProfileScope(a, b) => {
                self.expr(a, env, applied);
                self.expr(b, env, applied);
            }
            Not(x)
            | Neg(x)
            | BitNot(x)
            | Field(x, _)
            | CheckedPayload(x)
            | ExtractOption(x)
            | NumericUnary(_, x)
            | ConstructionBound(_, _, x)
            | Try(x)
            | Rebind(x)
            | Atom(_, x)
            | Sleep(x)
            | JsonEncode(x)
            | JsonDecode(_, _, x)
            | RobloxPropertyRead(x, ..)
            | RemoteSend(_, _, x)
            | OptionBlock(x) => self.expr(x, env, applied),
            Realm(op) => match op {
                RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body) => {
                    let mut sub = env.clone();
                    let mutables: Vec<_> = sub.mutable_vars.iter().cloned().collect();
                    for m in mutables {
                        sub.invalidate_var(&m);
                    }
                    self.block(body, &mut sub, applied);
                    let mut mutated = HashSet::new();
                    collect_mutated_roots(body, &mut mutated);
                    for m in mutated {
                        env.invalidate_var(&m);
                    }
                }
                RealmExpr::Await(x) | RealmExpr::Dispose(x) => self.expr(x, env, applied),
                _ => {}
            },
            Transform(param, body) => {
                let mut sub = env.clone();
                let mutables: Vec<_> = sub.mutable_vars.iter().cloned().collect();
                for m in mutables {
                    sub.invalidate_var(&m);
                }
                sub.invalidate_var(&param.text);
                self.expr(body, &mut sub, applied);
            }
            EventHandler(params, body) | Closure(params, body) => {
                let mut sub = env.clone();
                let mutables: Vec<_> = sub.mutable_vars.iter().cloned().collect();
                for m in mutables {
                    sub.invalidate_var(&m);
                }
                for p in params {
                    sub.invalidate_var(&p.text);
                }
                self.block(body, &mut sub, applied);
            }
            Parallel(op, xs) => {
                let worker_idx = if op.has_shared() { 2 } else { 1 };
                for (i, a) in xs.iter().enumerate() {
                    if i == worker_idx {
                        if let Closure(params, body) = &a.kind {
                            let mut sub = env.clone();
                            let mutables: Vec<_> = sub.mutable_vars.iter().cloned().collect();
                            for m in mutables {
                                sub.invalidate_var(&m);
                            }
                            for p in params {
                                sub.invalidate_var(&p.text);
                            }
                            if !op.is_map() && !params.is_empty() && params[0].text != "_" {
                                let count_r = eval_range(&xs[0], env);
                                let hi = count_r
                                    .as_ref()
                                    .filter(|r| r.is_non_empty() && r.hi >= 1)
                                    .map(|r| r.hi - 1)
                                    .unwrap_or(MAX_INT - 1);
                                let mut premises = vec![Premise {
                                    kind: "parallel-range",
                                    span: params[0].span,
                                }];
                                if let Some(cr) = count_r {
                                    premises.extend(cr.premises);
                                }
                                sub.ranges
                                    .insert(params[0].text.clone(), Range { lo: 0, hi, premises });
                                if let ExprKind::Name(cn) = &xs[0].kind {
                                    if sub.is_immutable(&cn.text) {
                                        sub.add_upper_margin(&params[0].text, cn.text.clone(), 0);
                                    }
                                }
                            }
                            self.block(body, &mut sub, applied);
                            continue;
                        }
                    }
                    self.expr(a, env, applied);
                }
            }
            Call(callee, xs) | Bracket(callee, xs) => {
                let mut arg_ranges = Vec::with_capacity(xs.len());
                for a in xs {
                    self.expr(a, env, applied);
                    let r = if a.ty == Some(Type::Int) {
                        eval_range(a, env)
                            .filter(Range::is_non_empty)
                            .map(|r| (r.lo, r.hi))
                    } else {
                        None
                    };
                    arg_ranges.push(r);
                }
                self.outbound_calls.push((callee.text.clone(), arg_ranges));
            }
            Primitive(op @ (failure::Primitive::DivFloor | failure::Primitive::Mod), args)
                if args.len() == 2 =>
            {
                self.expr(&args[0], env, applied);
                let num_r = eval_range(&args[0], env);
                self.expr(&args[1], env, applied);
                if let Some(den_r) = eval_range(&args[1], env) {
                    if den_r.is_non_empty() && den_r.lo >= 1 {
                        match op {
                            failure::Primitive::DivFloor => {
                                self.div_floor_safe.insert(std::ptr::from_ref(e));
                            }
                            failure::Primitive::Mod => {
                                // Luau `a % b` computes `a - floor(a / b) * b`.
                                // Exact with +0 for all b >= 1 when a >= 0, or when
                                // |a| + (b - 1) <= MAX_INT (so floor(a / b) * b stays exact).
                                if let Some(nr) = num_r {
                                    if nr.is_non_empty()
                                        && (nr.lo >= 0
                                            || (-(nr.lo as i128)) + (den_r.hi as i128) - 1
                                                <= MAX_INT as i128)
                                    {
                                        self.mod_safe.insert(std::ptr::from_ref(e));
                                    }
                                }
                            }
                            _ => unreachable!(),
                        }
                    }
                }
            }
            Array(xs)
            | Tuple(xs)
            | Engine(_, xs)
            | Variant(_, xs)
            | Instantiate(_, _, _, xs)
            | Primitive(_, xs)
            | MathOp(_, xs)
            | StringOp(_, xs)
            | ChannelOp(_, _, xs)
            | RemoteEvent(_, _, _, xs)
            | Signal(_, _, _, xs) => {
                for a in xs {
                    self.expr(a, env, applied);
                }
            }
            Method(base, _, args) | Invoke(base, args) => {
                self.expr(base, env, applied);
                for a in args {
                    self.expr(a, env, applied);
                }
            }
            Construct(_, _, fields, base) => {
                for (_, v) in fields {
                    self.expr(v, env, applied);
                }
                if let Some(b) = base {
                    self.expr(b, env, applied);
                }
            }
            PackRecord(_, fields) => {
                for (_, v) in fields {
                    self.expr(v, env, applied);
                }
            }
            OwnerMapContains(_, k, _) => self.expr(k, env, applied),
            OwnerMapOp(_, _, k, _, input, limit) => {
                self.expr(k, env, applied);
                if let Some(v) = input {
                    self.expr(v, env, applied);
                }
                if let Some(v) = limit {
                    self.expr(v, env, applied);
                }
            }
            _ => {}
        }
    }
}

fn eval_range(e: &Expr, env: &Env) -> Option<Range> {
    if e.ty != Some(Type::Int) {
        return None;
    }
    match &e.kind {
        ExprKind::Int(k) => Some(Range::constant(*k)),
        ExprKind::Name(n) => env.ranges.get(&n.text).cloned(),
        ExprKind::Method(_, op, _) if op.text == "len" => Some(Range {
            lo: 0,
            hi: MAX_INT,
            premises: vec![Premise {
                kind: "len-nonneg",
                span: e.span,
            }],
        }),
        ExprKind::StringOp(strings::Op::ByteLen | strings::Op::BytesLen, _) => Some(Range {
            lo: 0,
            hi: MAX_INT,
            premises: vec![Premise {
                kind: "len-nonneg",
                span: e.span,
            }],
        }),
        ExprKind::MathOp(numeric::MathOp::Abs, args) => {
            let r = eval_range(&args[0], env)?;
            if !r.is_non_empty() {
                return None;
            }
            let (lo, hi) = if r.lo >= 0 {
                (r.lo, r.hi)
            } else if r.hi <= 0 {
                ((-r.hi as i128).min(MAX_INT as i128) as i64, (-r.lo as i128).min(MAX_INT as i128) as i64)
            } else {
                let m = (-(r.lo as i128)).max(r.hi as i128).min(MAX_INT as i128) as i64;
                (0, m)
            };
            Some(Range {
                lo,
                hi,
                premises: r.premises,
            })
        }
        ExprKind::MathOp(numeric::MathOp::Min, args) => {
            let a = eval_range(&args[0], env);
            let b = eval_range(&args[1], env);
            match (a, b) {
                (Some(a), Some(b)) if a.is_non_empty() && b.is_non_empty() => {
                    let mut premises = a.premises;
                    premises.extend(b.premises);
                    Some(Range {
                        lo: a.lo.min(b.lo),
                        hi: a.hi.min(b.hi),
                        premises,
                    })
                }
                (Some(a), None) if a.is_non_empty() => Some(Range {
                    lo: -MAX_INT,
                    hi: a.hi,
                    premises: a.premises,
                }),
                (None, Some(b)) if b.is_non_empty() => Some(Range {
                    lo: -MAX_INT,
                    hi: b.hi,
                    premises: b.premises,
                }),
                _ => None,
            }
        }
        ExprKind::MathOp(numeric::MathOp::Max, args) => {
            let a = eval_range(&args[0], env);
            let b = eval_range(&args[1], env);
            match (a, b) {
                (Some(a), Some(b)) if a.is_non_empty() && b.is_non_empty() => {
                    let mut premises = a.premises;
                    premises.extend(b.premises);
                    Some(Range {
                        lo: a.lo.max(b.lo),
                        hi: a.hi.max(b.hi),
                        premises,
                    })
                }
                (Some(a), None) if a.is_non_empty() => Some(Range {
                    lo: a.lo,
                    hi: MAX_INT,
                    premises: a.premises,
                }),
                (None, Some(b)) if b.is_non_empty() => Some(Range {
                    lo: b.lo,
                    hi: MAX_INT,
                    premises: b.premises,
                }),
                _ => None,
            }
        }
        ExprKind::MathOp(numeric::MathOp::Clamp, args) => {
            let lo = eval_range(&args[1], env)?;
            let hi = eval_range(&args[2], env)?;
            if lo.is_non_empty() && hi.is_non_empty() {
                let mut premises = lo.premises;
                premises.extend(hi.premises);
                Some(Range {
                    lo: lo.lo.min(hi.lo),
                    hi: hi.hi,
                    premises,
                })
            } else {
                None
            }
        }
        ExprKind::NumericUnary(numeric::Unary::U32ToInt, _) => Some(Range {
            lo: 0,
            hi: u32::MAX as i64,
            premises: vec![Premise {
                kind: "u32-range",
                span: e.span,
            }],
        }),
        ExprKind::NumericUnary(numeric::Unary::I32ToInt, _) => Some(Range {
            lo: i32::MIN as i64,
            hi: i32::MAX as i64,
            premises: vec![Premise {
                kind: "i32-range",
                span: e.span,
            }],
        }),
        ExprKind::Primitive(failure::Primitive::Mod, args) if args.len() == 2 => {
            let d = eval_range(&args[1], env)?;
            if d.is_non_empty() && d.lo >= 1 {
                Some(Range {
                    lo: 0,
                    hi: d.hi - 1,
                    premises: d.premises,
                })
            } else {
                None
            }
        }
        ExprKind::Primitive(failure::Primitive::DivFloor, args) if args.len() == 2 => {
            let num = eval_range(&args[0], env)?;
            let den = eval_range(&args[1], env)?;
            if num.is_non_empty() && den.is_non_empty() && den.lo >= 1 {
                let lo = if num.lo >= 0 {
                    num.lo.div_euclid(den.hi)
                } else {
                    num.lo.div_euclid(den.lo)
                };
                let hi = if num.hi >= 0 {
                    num.hi.div_euclid(den.lo)
                } else {
                    num.hi.div_euclid(den.hi)
                };
                let mut premises = num.premises;
                premises.extend(den.premises);
                Some(Range { lo, hi, premises })
            } else {
                None
            }
        }
        ExprKind::Default(inner, fb) => {
            let inner_r = eval_range(inner, env)?;
            // If `inner` is a single-step Mod/DivFloor with den >= 1 and pure args, it never fails.
            let infallible = match &inner.kind {
                ExprKind::Primitive(
                    failure::Primitive::Mod | failure::Primitive::DivFloor,
                    args,
                ) if args.len() == 2
                    && !crate::emit::expr_can_fail(&args[0])
                    && !crate::emit::expr_can_fail(&args[1]) =>
                {
                    eval_range(&args[1], env)
                        .is_some_and(|d| d.is_non_empty() && d.lo >= 1)
                }
                _ => false,
            };
            if infallible {
                return Some(inner_r);
            }
            let fb_r = eval_range(fb, env)?;
            let mut premises = inner_r.premises;
            premises.extend(fb_r.premises);
            Some(Range {
                lo: inner_r.lo.min(fb_r.lo),
                hi: inner_r.hi.max(fb_r.hi),
                premises,
            })
        }
        ExprKind::Neg(x) => {
            let r = eval_range(x, env)?;
            if !r.is_non_empty() {
                return None;
            }
            let lo = -(r.hi as i128);
            let hi = -(r.lo as i128);
            if lo >= -MAX_INT as i128 && hi <= MAX_INT as i128 {
                Some(Range {
                    lo: lo as i64,
                    hi: hi as i64,
                    premises: r.premises,
                })
            } else {
                None
            }
        }
        ExprKind::If(c, yes, no)
            if yes.statements.is_empty() && no.statements.is_empty() =>
        {
            let mut yes_env = env.clone();
            narrow(&mut yes_env, c, true, "guard-true");
            let mut no_env = env.clone();
            narrow(&mut no_env, c, false, "guard-false");
            let yr = eval_range(yes.value.as_deref()?, &yes_env)?;
            let nr = eval_range(no.value.as_deref()?, &no_env)?;
            if !yr.is_non_empty() || !nr.is_non_empty() {
                return None;
            }
            let mut premises = yr.premises;
            premises.extend(nr.premises);
            Some(Range {
                lo: yr.lo.min(nr.lo),
                hi: yr.hi.max(nr.hi),
                premises,
            })
        }
        ExprKind::Bin(op @ (Op::Add | Op::Sub | Op::Mul), a, b) => {
            let ar = eval_range(a, env)?;
            let br = eval_range(b, env)?;
            if !ar.is_non_empty() || !br.is_non_empty() {
                return None;
            }
            let (lo, hi) = bin_interval(*op, &ar, &br);
            let lo_c = lo.max(-MAX_INT as i128);
            let hi_c = hi.min(MAX_INT as i128);
            if lo_c <= hi_c {
                let mut premises = ar.premises;
                premises.extend(br.premises);
                Some(Range {
                    lo: lo_c as i64,
                    hi: hi_c as i64,
                    premises,
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

fn bin_interval(op: Op, a: &Range, b: &Range) -> (i128, i128) {
    let (alo, ahi) = (a.lo as i128, a.hi as i128);
    let (blo, bhi) = (b.lo as i128, b.hi as i128);
    match op {
        Op::Add => (alo + blo, ahi + bhi),
        Op::Sub => (alo - bhi, ahi - blo),
        Op::Mul => {
            let c = [alo * blo, alo * bhi, ahi * blo, ahi * bhi];
            (*c.iter().min().unwrap(), *c.iter().max().unwrap())
        }
        _ => unreachable!(),
    }
}

fn prove_int_bin(op: Op, a: &Expr, b: &Expr, env: &Env) -> Option<RangeProof> {
    // Preserve exact premise/input formatting for `Name +/- Int` (checked by `release_checks` tests).
    if matches!(op, Op::Add | Op::Sub) {
        if let (ExprKind::Name(n), ExprKind::Int(delta)) = (&a.kind, &b.kind) {
            let range = env.ranges.get(&n.text)?;
            let delta = if matches!(op, Op::Sub) { -*delta } else { *delta };
            let lo = range.lo as i128 + delta as i128;
            let hi = range.hi as i128 + delta as i128;
            if range.is_non_empty() && lo >= -MAX_INT as i128 && hi <= MAX_INT as i128 {
                return Some(RangeProof {
                    input: n.text.clone(),
                    input_range: [range.lo, range.hi],
                    result_range: [lo as i64, hi as i64],
                    premises: range.premises.clone(),
                    may_neg_zero: false,
                });
            }
            return None;
        }
    }
    let ar = eval_range(a, env)?;
    let br = eval_range(b, env)?;
    if !ar.is_non_empty() || !br.is_non_empty() {
        return None;
    }
    let (lo, hi) = bin_interval(op, &ar, &br);
    if lo >= -MAX_INT as i128 && hi <= MAX_INT as i128 {
        let (input, input_range) = match (&a.kind, &b.kind) {
            (ExprKind::Name(n), _) => (n.text.clone(), [ar.lo, ar.hi]),
            (_, ExprKind::Name(n)) => (n.text.clone(), [br.lo, br.hi]),
            _ => ("expr".into(), [ar.lo, ar.hi]),
        };
        let mut premises = ar.premises;
        premises.extend(br.premises);
        let may_neg_zero = matches!(op, Op::Mul)
            && ((ar.lo < 0 && br.lo <= 0 && br.hi >= 0)
                || (br.lo < 0 && ar.lo <= 0 && ar.hi >= 0));
        return Some(RangeProof {
            input,
            input_range,
            result_range: [lo as i64, hi as i64],
            premises,
            may_neg_zero,
        });
    }
    None
}

/// Record `|n| <= SQRT_MAX_INT` for any unconditionally-evaluated `n * n` int product
/// inside an expression that has just finished executing without trapping `R0001`.
fn record_unconditional_squares(e: &Expr, env: &mut Env) {
    match &e.kind {
        ExprKind::Bin(Op::Mul, a, b) if e.ty == Some(Type::Int) => {
            record_unconditional_squares(a, env);
            record_unconditional_squares(b, env);
            if let (ExprKind::Name(x), ExprKind::Name(y)) = (&a.kind, &b.kind) {
                if x.text == y.text {
                    env.record_square_bound(&x.text, e.span);
                }
            }
        }
        ExprKind::Bin(Op::Add | Op::Sub, a, b) | ExprKind::ArrayRepeat(a, b) => {
            record_unconditional_squares(a, env);
            record_unconditional_squares(b, env);
        }
        ExprKind::NumericUnary(_, x) | ExprKind::Neg(x) => {
            record_unconditional_squares(x, env);
        }
        _ => {}
    }
}

fn extract_sym_def(e: &Expr, env: &Env) -> Option<SymDef> {
    match &e.kind {
        ExprKind::Method(base, op, _) if op.text == "len" => {
            let k = place_key(base)?;
            if env.is_immutable(root_of_key(&k)) || env.array_lens.contains_key(&k) {
                Some(SymDef::LenOf(k))
            } else {
                None
            }
        }
        ExprKind::Bin(Op::Mul, a, b) if e.ty == Some(Type::Int) => {
            let (ExprKind::Name(x), ExprKind::Name(y)) = (&a.kind, &b.kind) else {
                return None;
            };
            if !env.is_immutable(&x.text) || !env.is_immutable(&y.text) {
                return None;
            }
            if x.text == y.text {
                return Some(SymDef::Prod(x.text.clone(), y.text.clone()));
            }
            // If x has an upper bound (e.g. loop index `j`) and y is stride `n`, record as RowOff.
            if env.upper_margin.contains_key(&x.text) {
                Some(SymDef::RowOff {
                    row: x.text.clone(),
                    row_off: 0,
                    stride: y.text.clone(),
                })
            } else if env.upper_margin.contains_key(&y.text) {
                Some(SymDef::RowOff {
                    row: y.text.clone(),
                    row_off: 0,
                    stride: x.text.clone(),
                })
            } else {
                Some(SymDef::Prod(x.text.clone(), y.text.clone()))
            }
        }
        ExprKind::Bin(Op::Add, a, b) if e.ty == Some(Type::Int) => {
            // `r1 = r0 + n` where `r0` is `RowOff { row, row_off, stride: n }`
            if let (ExprKind::Name(r), ExprKind::Name(s)) = (&a.kind, &b.kind) {
                if let Some(SymDef::RowOff {
                    row,
                    row_off,
                    stride,
                }) = env.sym_defs.get(&r.text)
                {
                    if stride == &s.text {
                        return Some(SymDef::RowOff {
                            row: row.clone(),
                            row_off: row_off + 1,
                            stride: stride.clone(),
                        });
                    }
                    if env.is_immutable(&s.text) {
                        return Some(SymDef::Grid2D {
                            row: row.clone(),
                            row_off: *row_off,
                            col: s.text.clone(),
                            col_off: 0,
                            stride: stride.clone(),
                        });
                    }
                }
            }
            if let Some((row, row_off, col, col_off, stride)) = extract_grid2d(e, env) {
                return Some(SymDef::Grid2D {
                    row,
                    row_off,
                    col,
                    col_off,
                    stride,
                });
            }
            None
        }
        _ => None,
    }
}

/// Recognize `(row + row_off) * stride + (col + col_off)`.
fn extract_grid2d(e: &Expr, env: &Env) -> Option<(String, i64, String, i64, String)> {
    match &e.kind {
        ExprKind::Name(n) => {
            if let Some(SymDef::Grid2D {
                row,
                row_off,
                col,
                col_off,
                stride,
            }) = env.sym_defs.get(&n.text)
            {
                return Some((row.clone(), *row_off, col.clone(), *col_off, stride.clone()));
            }
            None
        }
        ExprKind::Bin(Op::Add, a, b) => {
            if let ExprKind::Int(k) = b.kind {
                let (row, row_off, col, col_off, stride) = extract_grid2d(a, env)?;
                return Some((row, row_off, col, col_off + k, stride));
            }
            if let Some((row, row_off, stride)) = extract_row_off(a, env) {
                if let Some((col, col_off)) = extract_var_plus_const(b, env) {
                    return Some((row, row_off, col, col_off, stride));
                }
            }
            if let Some((row, row_off, stride)) = extract_row_off(b, env) {
                if let Some((col, col_off)) = extract_var_plus_const(a, env) {
                    return Some((row, row_off, col, col_off, stride));
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_row_off(e: &Expr, env: &Env) -> Option<(String, i64, String)> {
    match &e.kind {
        ExprKind::Name(n) => {
            if let Some(SymDef::RowOff {
                row,
                row_off,
                stride,
            }) = env.sym_defs.get(&n.text)
            {
                return Some((row.clone(), *row_off, stride.clone()));
            }
            None
        }
        ExprKind::Bin(Op::Mul, a, b) => {
            let (ExprKind::Name(x), ExprKind::Name(y)) = (&a.kind, &b.kind) else {
                return None;
            };
            if env.is_immutable(&x.text) && env.is_immutable(&y.text) {
                Some((x.text.clone(), 0, y.text.clone()))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn extract_var_plus_const(e: &Expr, env: &Env) -> Option<(String, i64)> {
    match &e.kind {
        ExprKind::Name(n) if env.is_immutable(&n.text) => Some((n.text.clone(), 0)),
        ExprKind::Bin(Op::Add, a, b) => {
            if let (ExprKind::Name(n), ExprKind::Int(k)) = (&a.kind, &b.kind) {
                if env.is_immutable(&n.text) {
                    return Some((n.text.clone(), *k));
                }
            }
            None
        }
        ExprKind::Bin(Op::Sub, a, b) => {
            if let (ExprKind::Name(n), ExprKind::Int(k)) = (&a.kind, &b.kind) {
                if env.is_immutable(&n.text) {
                    return Some((n.text.clone(), -*k));
                }
            }
            None
        }
        _ => None,
    }
}

/// Extract upper-bound relations `expr + m < u` (`m >= 0`) for a value expression.
fn extract_upper_margins(e: &Expr, env: &Env) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    match &e.kind {
        ExprKind::Name(n) => {
            if let Some(map) = env.upper_margin.get(&n.text) {
                for (u, &m) in map {
                    out.push((u.clone(), m));
                }
            }
        }
        ExprKind::Bin(Op::Sub, a, b) => {
            if let (ExprKind::Name(u), ExprKind::Int(k)) = (&a.kind, &b.kind) {
                if env.is_immutable(&u.text) && *k >= 1 {
                    out.push((u.text.clone(), *k - 1));
                }
            }
        }
        ExprKind::MathOp(numeric::MathOp::Min, args) => {
            out.extend(extract_upper_margins(&args[0], env));
            out.extend(extract_upper_margins(&args[1], env));
        }
        ExprKind::MathOp(numeric::MathOp::Clamp, args) => {
            out.extend(extract_upper_margins(&args[2], env));
        }
        ExprKind::Default(inner, fb) => {
            if let ExprKind::Primitive(failure::Primitive::Mod, args) = &inner.kind {
                if let (ExprKind::Name(u), ExprKind::Int(0)) = (&args[1].kind, &fb.kind) {
                    if env.is_immutable(&u.text)
                        && env.ranges.get(&u.text).is_some_and(|r| r.lo > 0)
                    {
                        out.push((u.text.clone(), 0));
                    }
                }
            }
        }
        _ => {}
    }
    out
}

/// Given `for i in range(_, end)`, return `(u, m)` such that `i + m < u` inside the loop.
fn extract_range_end_uppers(end: &Expr, env: &Env) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    match &end.kind {
        ExprKind::Name(u) if env.is_immutable(&u.text) => {
            out.push((u.text.clone(), 0));
            if let Some(map) = env.upper_margin.get(&u.text) {
                for (w, &m) in map {
                    out.push((w.clone(), m + 1));
                }
            }
        }
        ExprKind::Method(arr, op, _) if op.text == "len" => {
            if let Some(k) = place_key(arr) {
                if env.is_immutable(root_of_key(&k)) || env.array_lens.contains_key(&k) {
                    out.push((format!("#{k}"), 0));
                }
            }
        }
        ExprKind::Bin(Op::Sub, a, b) => {
            if let (ExprKind::Name(u), ExprKind::Int(k)) = (&a.kind, &b.kind) {
                if env.is_immutable(&u.text) && *k >= 0 {
                    out.push((u.text.clone(), *k));
                }
            }
        }
        ExprKind::Bin(Op::Add, a, b) => {
            // `for i in range(_, b + 1)` => `i <= b` => any `b + m < u` gives `i + m < u`.
            if let (ExprKind::Name(b_var), ExprKind::Int(1)) = (&a.kind, &b.kind) {
                if let Some(map) = env.upper_margin.get(&b_var.text) {
                    for (u, &m) in map {
                        out.push((u.clone(), m));
                    }
                }
            }
        }
        _ => {}
    }
    out
}

fn extract_array_lens(e: &Expr, env: &Env, applied: &[Applied]) -> Vec<SymLen> {
    let mut out = Vec::new();
    let Some(Applied::Array(elem)) = e.ty.and_then(|t| Applied::of(t, applied)) else {
        return out;
    };
    if matches!(Applied::of(elem, applied), Some(Applied::Option(_))) {
        return out;
    }
    match &e.kind {
        ExprKind::Array(items) => {
            out.push(SymLen::Const(items.len() as i64));
        }
        ExprKind::ArrayRepeat(_, count) => match &count.kind {
            ExprKind::Int(k) if *k >= 0 => out.push(SymLen::Const(*k)),
            ExprKind::Name(v) if env.is_immutable(&v.text) => {
                out.push(SymLen::Var(v.text.clone()));
                if let Some(SymDef::Prod(a, b)) = env.sym_defs.get(&v.text) {
                    out.push(SymLen::Prod(a.clone(), b.clone()));
                }
            }
            ExprKind::Bin(Op::Mul, a, b) => {
                if let (ExprKind::Name(x), ExprKind::Name(y)) = (&a.kind, &b.kind) {
                    if env.is_immutable(&x.text) && env.is_immutable(&y.text) {
                        out.push(SymLen::Prod(x.text.clone(), y.text.clone()));
                    }
                }
            }
            ExprKind::Bin(Op::Add, a, b) => {
                if let (ExprKind::Name(v), ExprKind::Int(k)) = (&a.kind, &b.kind) {
                    if env.is_immutable(&v.text) && *k >= 0 {
                        out.push(SymLen::VarPlus(v.text.clone(), *k));
                    }
                }
            }
            _ => {}
        },
        _ => {}
    }
    out
}

fn is_in_bounds(arr_key: &str, index: &Expr, env: &Env) -> bool {
    let lens = env.array_lens.get(arr_key);
    // 1. Concrete constant/interval check against constant or lower-bounded length.
    if let Some(ir) = eval_range(index, env) {
        if ir.is_non_empty() && ir.lo >= 0 {
            if let Some(lens) = lens {
                for l in lens {
                    match l {
                        SymLen::Const(k) if ir.hi < *k => return true,
                        SymLen::Var(u)
                            if env.ranges.get(u).is_some_and(|ur| ur.lo > ir.hi) =>
                        {
                            return true;
                        }
                        SymLen::VarPlus(u, c)
                            if env
                                .ranges
                                .get(u)
                                .is_some_and(|ur| ur.lo >= 0 && ur.lo as i128 + *c as i128 > ir.hi as i128) =>
                        {
                            return true;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    // 2. 1D symbolic check: `0 <= v + off < len`.
    if let Some((v, off)) = extract_var_plus_const(index, env) {
        let non_neg = env
            .ranges
            .get(&v)
            .is_some_and(|r| r.is_non_empty() && r.lo as i128 + off as i128 >= 0);
        if non_neg {
            if let Some(map) = env.upper_margin.get(&v) {
                let hash_key = format!("#{arr_key}");
                if let Some(&m) = map.get(&hash_key) {
                    if off <= m {
                        return true;
                    }
                }
                if let Some(lens) = lens {
                    for l in lens {
                        match l {
                            SymLen::Var(u) => {
                                if let Some(&m) = map.get(u) {
                                    if off <= m {
                                        return true;
                                    }
                                }
                            }
                            SymLen::VarPlus(u, c)
                                if env.ranges.get(u).is_some_and(|ur| ur.lo >= 0) =>
                            {
                                if let Some(&m) = map.get(u) {
                                    if off <= m + *c {
                                        return true;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    // 3. 2D flattened grid check: `0 <= (row + row_off) * stride + (col + col_off) < rows * stride`.
    if let Some((row, row_off, col, col_off, stride)) = extract_grid2d(index, env) {
        let row_non_neg = env
            .ranges
            .get(&row)
            .is_some_and(|r| r.is_non_empty() && r.lo as i128 + row_off as i128 >= 0);
        let col_non_neg = env
            .ranges
            .get(&col)
            .is_some_and(|r| r.is_non_empty() && r.lo as i128 + col_off as i128 >= 0);
        if row_non_neg && col_non_neg {
            let col_ok = env
                .upper_margin
                .get(&col)
                .and_then(|m| m.get(&stride))
                .is_some_and(|&m| col_off <= m);
            if col_ok {
                if let Some(lens) = lens {
                    for l in lens {
                        if let SymLen::Prod(rows, cols) = l {
                            if cols == &stride {
                                let row_ok = env
                                    .upper_margin
                                    .get(&row)
                                    .and_then(|m| m.get(rows))
                                    .is_some_and(|&m| row_off <= m);
                                if row_ok {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

fn narrow(env: &mut Env, c: &Expr, truth: bool, kind: &'static str) {
    match &c.kind {
        ExprKind::Not(inner) => {
            narrow(env, inner, !truth, kind);
        }
        ExprKind::Bin(Op::And, a, b) if truth => {
            narrow(env, a, true, kind);
            narrow(env, b, true, kind);
        }
        ExprKind::Bin(Op::Or, a, b) if !truth => {
            narrow(env, a, false, kind);
            narrow(env, b, false, kind);
        }
        ExprKind::Bin(op, a, b) => {
            // Normalize `Int op Name` -> `Name flipped_op Int`.
            let (op, a, b) = if matches!((&a.kind, &b.kind), (ExprKind::Int(_), ExprKind::Name(_)))
            {
                let flipped = match op {
                    Op::Lt => Op::Gt,
                    Op::Le => Op::Ge,
                    Op::Gt => Op::Lt,
                    Op::Ge => Op::Le,
                    other => *other,
                };
                (flipped, b.as_ref(), a.as_ref())
            } else {
                (*op, a.as_ref(), b.as_ref())
            };
            if let (ExprKind::Name(n), ExprKind::Int(limit)) = (&a.kind, &b.kind) {
                let Some(range) = env.ranges.get_mut(&n.text) else {
                    return;
                };
                match (op, truth) {
                    (Op::Lt, true) | (Op::Ge, false) => range.hi = range.hi.min(limit - 1),
                    (Op::Le, true) | (Op::Gt, false) => range.hi = range.hi.min(*limit),
                    (Op::Ge, true) | (Op::Lt, false) => range.lo = range.lo.max(*limit),
                    (Op::Gt, true) | (Op::Le, false) => range.lo = range.lo.max(limit + 1),
                    (Op::Eq, true) => {
                        range.lo = range.lo.max(*limit);
                        range.hi = range.hi.min(*limit);
                    }
                    _ => return,
                }
                range.premises.push(Premise { kind, span: c.span });
                return;
            }
            if let (ExprKind::Name(x), ExprKind::Name(y)) = (&a.kind, &b.kind) {
                let Some(xr) = env.ranges.get(&x.text).cloned() else {
                    return;
                };
                let Some(yr) = env.ranges.get(&y.text).cloned() else {
                    return;
                };
                match (op, truth) {
                    (Op::Lt, true) | (Op::Ge, false) => {
                        // x < y
                        if let Some(r) = env.ranges.get_mut(&x.text) {
                            r.hi = r.hi.min((yr.hi as i128 - 1).max(-MAX_INT as i128) as i64);
                            r.premises.push(Premise { kind, span: c.span });
                        }
                        if let Some(r) = env.ranges.get_mut(&y.text) {
                            r.lo = r.lo.max((xr.lo as i128 + 1).min(MAX_INT as i128) as i64);
                            r.premises.push(Premise { kind, span: c.span });
                        }
                        if env.is_immutable(&y.text) {
                            env.add_upper_margin(&x.text, y.text.clone(), 0);
                        }
                    }
                    (Op::Le, true) | (Op::Gt, false) => {
                        // x <= y
                        if let Some(r) = env.ranges.get_mut(&x.text) {
                            r.hi = r.hi.min(yr.hi);
                            r.premises.push(Premise { kind, span: c.span });
                        }
                        if let Some(r) = env.ranges.get_mut(&y.text) {
                            r.lo = r.lo.max(xr.lo);
                            r.premises.push(Premise { kind, span: c.span });
                        }
                        if let Some(ymap) = env.upper_margin.get(&y.text).cloned() {
                            for (u, m) in ymap {
                                env.add_upper_margin(&x.text, u, m);
                            }
                        }
                    }
                    (Op::Gt, true) | (Op::Le, false) => {
                        // x > y <=> y < x
                        if let Some(r) = env.ranges.get_mut(&y.text) {
                            r.hi = r.hi.min((xr.hi as i128 - 1).max(-MAX_INT as i128) as i64);
                            r.premises.push(Premise { kind, span: c.span });
                        }
                        if let Some(r) = env.ranges.get_mut(&x.text) {
                            r.lo = r.lo.max((yr.lo as i128 + 1).min(MAX_INT as i128) as i64);
                            r.premises.push(Premise { kind, span: c.span });
                        }
                        if env.is_immutable(&x.text) {
                            env.add_upper_margin(&y.text, x.text.clone(), 0);
                        }
                    }
                    (Op::Ge, true) | (Op::Lt, false) => {
                        // x >= y <=> y <= x
                        if let Some(r) = env.ranges.get_mut(&y.text) {
                            r.hi = r.hi.min(xr.hi);
                            r.premises.push(Premise { kind, span: c.span });
                        }
                        if let Some(r) = env.ranges.get_mut(&x.text) {
                            r.lo = r.lo.max(yr.lo);
                            r.premises.push(Premise { kind, span: c.span });
                        }
                        if let Some(xmap) = env.upper_margin.get(&x.text).cloned() {
                            for (u, m) in xmap {
                                env.add_upper_margin(&y.text, u, m);
                            }
                        }
                    }
                    _ => {}
                }
                return;
            }
            if matches!((op, truth), (Op::Lt, true) | (Op::Ge, false)) {
                if let (ExprKind::Bin(Op::Add, x, y), ExprKind::Name(u)) = (&a.kind, &b.kind) {
                    if let (ExprKind::Name(xn), ExprKind::Name(yn)) = (&x.kind, &y.kind) {
                        if let (Some(xr), Some(yr), Some(ur)) = (
                            env.ranges.get(&xn.text).cloned(),
                            env.ranges.get(&yn.text).cloned(),
                            env.ranges.get(&u.text).cloned(),
                        ) {
                            if xr.is_non_empty()
                                && yr.is_non_empty()
                                && ur.is_non_empty()
                                && xr.lo >= 0
                                && yr.lo >= 0
                            {
                                let max_x = (ur.hi as i128 - 1 - yr.lo as i128)
                                    .clamp(-MAX_INT as i128, MAX_INT as i128)
                                    as i64;
                                let max_y = (ur.hi as i128 - 1 - xr.lo as i128)
                                    .clamp(-MAX_INT as i128, MAX_INT as i128)
                                    as i64;
                                if let Some(r) = env.ranges.get_mut(&xn.text) {
                                    r.hi = r.hi.min(max_x);
                                    r.premises.push(Premise { kind, span: c.span });
                                }
                                if let Some(r) = env.ranges.get_mut(&yn.text) {
                                    r.hi = r.hi.min(max_y);
                                    r.premises.push(Premise { kind, span: c.span });
                                }
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn is_monotone_non_decreasing(var: &str, b: &Block, env: &Env) -> bool {
    let mut inout_roots = HashSet::new();
    collect_inout_roots(b, &mut inout_roots);
    if inout_roots.contains(var) {
        return false;
    }
    block_assigns_monotone(var, b, env)
}

fn expr_mutates_var(e: &Expr, var: &str) -> bool {
    let mut mutated = HashSet::new();
    collect_expr_mutated_roots(e, &mut mutated);
    mutated.contains(var)
}

fn block_assigns_monotone(var: &str, b: &Block, env: &Env) -> bool {
    for s in &b.statements {
        match s {
            Statement::Assign(p, e) if p.root.text == var => {
                if !p.fields.is_empty() || expr_mutates_var(e, var) {
                    return false;
                }
                let ok = match &e.kind {
                    ExprKind::Bin(Op::Add, a, rhs) => {
                        matches!(&a.kind, ExprKind::Name(n) if n.text == var)
                            && match &rhs.kind {
                                ExprKind::Int(k) => *k >= 0,
                                ExprKind::Name(rn) => env.is_immutable(&rn.text)
                                    && env.ranges.get(&rn.text).is_some_and(|r| r.lo >= 0),
                                _ => false,
                            }
                    }
                    _ => false,
                };
                if !ok {
                    return false;
                }
            }
            Statement::Assign(_, e)
            | Statement::Discard(e)
            | Statement::Assert(e)
            | Statement::PayloadLet(_, e) => {
                if expr_mutates_var(e, var) {
                    return false;
                }
            }
            Statement::Var(n, _, e) | Statement::Let(n, _, e) => {
                if n.text == var || expr_mutates_var(e, var) {
                    return false;
                }
            }
            Statement::LetTuple(names, e) => {
                if names.iter().any(|n| n.text == var) || expr_mutates_var(e, var) {
                    return false;
                }
            }
            Statement::MapSet(p, k, v, _)
            | Statement::ArraySet(p, k, v)
            | Statement::IndexSet(p, k, v) => {
                if p.root.text == var || expr_mutates_var(k, var) || expr_mutates_var(v, var) {
                    return false;
                }
            }
            Statement::MapRemove(p, k, _) => {
                if p.root.text == var || expr_mutates_var(k, var) {
                    return false;
                }
            }
            Statement::If(_, c, yes, no) => {
                if expr_mutates_var(c, var)
                    || !block_assigns_monotone(var, yes, env)
                    || !block_assigns_monotone(var, no, env)
                {
                    return false;
                }
            }
            Statement::ForArray(_, src, body)
            | Statement::ForSet(_, src, body, _)
            | Statement::ForMap(_, _, src, body) => {
                if expr_mutates_var(src, var) || !block_assigns_monotone(var, body, env) {
                    return false;
                }
            }
            Statement::ForRange(_, a, b_e, body) | Statement::WhileBounded(a, b_e, body) => {
                if expr_mutates_var(a, var)
                    || expr_mutates_var(b_e, var)
                    || !block_assigns_monotone(var, body, env)
                {
                    return false;
                }
            }
            Statement::ForReceiver(_, _, body)
            | Statement::ForDrained(_, _, body)
            | Statement::ForOwnerMap(_, _, _, body)
            | Statement::Defer(_, body, _)
            | Statement::Spawn(_, body, _)
            | Statement::Branch(_, body, _) => {
                if !block_assigns_monotone(var, body, env) {
                    return false;
                }
            }
            Statement::Group { arms, .. } => {
                for (arm, _) in arms {
                    if !block_assigns_monotone(var, arm, env) {
                        return false;
                    }
                }
            }
            Statement::OpenScope(_, _, Some((_, args)))
                if args.iter().any(|a| expr_mutates_var(a, var)) =>
            {
                return false;
            }
            _ => {}
        }
    }
    if let Some(v) = &b.value {
        if expr_mutates_var(v, var) {
            return false;
        }
    }
    true
}

fn collect_inout_roots(b: &Block, out: &mut HashSet<String>) {
    for s in &b.statements {
        match s {
            Statement::Assign(_, e)
            | Statement::Let(_, _, e)
            | Statement::Var(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Discard(e)
            | Statement::Assert(e)
            | Statement::PayloadLet(_, e) => collect_expr_inout_roots(e, out),
            Statement::MapSet(_, k, v, _)
            | Statement::ArraySet(_, k, v)
            | Statement::IndexSet(_, k, v) => {
                collect_expr_inout_roots(k, out);
                collect_expr_inout_roots(v, out);
            }
            Statement::MapRemove(_, k, _) => collect_expr_inout_roots(k, out),
            Statement::If(_, c, a, b) => {
                collect_expr_inout_roots(c, out);
                collect_inout_roots(a, out);
                collect_inout_roots(b, out);
            }
            Statement::ForArray(_, s, body)
            | Statement::ForSet(_, s, body, _)
            | Statement::ForMap(_, _, s, body) => {
                collect_expr_inout_roots(s, out);
                collect_inout_roots(body, out);
            }
            Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                collect_expr_inout_roots(a, out);
                collect_expr_inout_roots(b, out);
                collect_inout_roots(body, out);
            }
            Statement::ForReceiver(_, _, body)
            | Statement::ForDrained(_, _, body)
            | Statement::ForOwnerMap(_, _, _, body)
            | Statement::Defer(_, body, _)
            | Statement::Spawn(_, body, _)
            | Statement::Branch(_, body, _) => collect_inout_roots(body, out),
            Statement::Group { arms, .. } => {
                for (arm, _) in arms {
                    collect_inout_roots(arm, out);
                }
            }
            Statement::OpenScope(_, _, Some((_, args))) => {
                for a in args {
                    collect_expr_inout_roots(a, out);
                }
            }
            _ => {}
        }
    }
    if let Some(e) = &b.value {
        collect_expr_inout_roots(e, out);
    }
}

fn collect_expr_inout_roots(e: &Expr, out: &mut HashSet<String>) {
    use ExprKind::*;
    match &e.kind {
        Inout(p) => {
            out.insert(p.root.text.clone());
        }
        Not(x)
        | Neg(x)
        | BitNot(x)
        | Field(x, _)
        | CheckedPayload(x)
        | ExtractOption(x)
        | NumericUnary(_, x)
        | ConstructionBound(_, _, x)
        | Try(x)
        | Rebind(x)
        | Atom(_, x)
        | Sleep(x)
        | JsonEncode(x)
        | JsonDecode(_, _, x)
        | RobloxPropertyRead(x, ..)
        | RemoteSend(_, _, x)
        | OptionBlock(x)
        | Transform(_, x) => collect_expr_inout_roots(x, out),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b)
        | RobloxPropertyWrite(a, _, _, b)
        | ProfileScope(a, b) => {
            collect_expr_inout_roots(a, out);
            collect_expr_inout_roots(b, out);
        }
        Array(xs)
        | Tuple(xs)
        | Call(_, xs)
        | Bracket(_, xs)
        | Engine(_, xs)
        | Parallel(_, xs)
        | Variant(_, xs)
        | Instantiate(_, _, _, xs)
        | Primitive(_, xs)
        | MathOp(_, xs)
        | StringOp(_, xs)
        | ChannelOp(_, _, xs)
        | RemoteEvent(_, _, _, xs)
        | Signal(_, _, _, xs) => {
            for a in xs {
                collect_expr_inout_roots(a, out);
            }
        }
        Method(base, _, args) | Invoke(base, args) => {
            collect_expr_inout_roots(base, out);
            for a in args {
                collect_expr_inout_roots(a, out);
            }
        }
        Construct(_, _, fields, base) => {
            for (_, v) in fields {
                collect_expr_inout_roots(v, out);
            }
            if let Some(b) = base {
                collect_expr_inout_roots(b, out);
            }
        }
        PackRecord(_, fields) => {
            for (_, v) in fields {
                collect_expr_inout_roots(v, out);
            }
        }
        OwnerMapContains(_, k, _) => collect_expr_inout_roots(k, out),
        OwnerMapOp(_, _, k, _, input, limit) => {
            collect_expr_inout_roots(k, out);
            if let Some(v) = input {
                collect_expr_inout_roots(v, out);
            }
            if let Some(v) = limit {
                collect_expr_inout_roots(v, out);
            }
        }
        If(c, a, b) | IfLet(_, c, a, b) => {
            collect_expr_inout_roots(c, out);
            collect_inout_roots(a, out);
            collect_inout_roots(b, out);
        }
        Block(b) | EventHandler(_, b) | Closure(_, b) => collect_inout_roots(b, out),
        Match(v, arms) => {
            collect_expr_inout_roots(v, out);
            for arm in arms {
                collect_inout_roots(&arm.body, out);
            }
        }
        Return(Some(x)) => collect_expr_inout_roots(x, out),
        Realm(RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body)) => {
            collect_inout_roots(body, out);
        }
        Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => collect_expr_inout_roots(x, out),
        _ => {}
    }
}

fn block_always_exits_loop(b: &Block) -> bool {
    if matches!(
        b.value.as_deref().map(|e| &e.kind),
        Some(ExprKind::LoopExit(_) | ExprKind::Return(_))
    ) {
        return true;
    }
    matches!(
        b.statements.last(),
        Some(Statement::Discard(Expr {
            kind: ExprKind::LoopExit(_) | ExprKind::Return(_),
            ..
        }))
    )
}

fn collect_mutated_roots(b: &Block, out: &mut HashSet<String>) {
    for s in &b.statements {
        match s {
            Statement::Assign(p, e) => {
                out.insert(p.root.text.clone());
                collect_expr_mutated_roots(e, out);
            }
            Statement::MapSet(p, k, v, _) => {
                out.insert(p.root.text.clone());
                collect_expr_mutated_roots(k, out);
                collect_expr_mutated_roots(v, out);
            }
            Statement::MapRemove(p, k, _) => {
                out.insert(p.root.text.clone());
                collect_expr_mutated_roots(k, out);
            }
            Statement::IndexSet(p, i, v) => {
                out.insert(p.root.text.clone());
                collect_expr_mutated_roots(i, out);
                collect_expr_mutated_roots(v, out);
            }
            // ArraySet preserves array length and does not rebind the root variable.
            Statement::ArraySet(_, i, v) => {
                collect_expr_mutated_roots(i, out);
                collect_expr_mutated_roots(v, out);
            }
            Statement::Let(_, _, e)
            | Statement::Var(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Discard(e)
            | Statement::Assert(e)
            | Statement::PayloadLet(_, e) => collect_expr_mutated_roots(e, out),
            Statement::If(_, c, a, b) => {
                collect_expr_mutated_roots(c, out);
                collect_mutated_roots(a, out);
                collect_mutated_roots(b, out);
            }
            Statement::ForArray(_, s, body)
            | Statement::ForSet(_, s, body, _)
            | Statement::ForMap(_, _, s, body) => {
                collect_expr_mutated_roots(s, out);
                collect_mutated_roots(body, out);
            }
            Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                collect_expr_mutated_roots(a, out);
                collect_expr_mutated_roots(b, out);
                collect_mutated_roots(body, out);
            }
            Statement::ForReceiver(_, _, body)
            | Statement::ForDrained(_, _, body)
            | Statement::ForOwnerMap(_, _, _, body)
            | Statement::Defer(_, body, _)
            | Statement::Spawn(_, body, _)
            | Statement::Branch(_, body, _) => collect_mutated_roots(body, out),
            Statement::Group { arms, .. } => {
                for (arm, _) in arms {
                    collect_mutated_roots(arm, out);
                }
            }
            Statement::OpenScope(_, _, Some((_, args))) => {
                for a in args {
                    collect_expr_mutated_roots(a, out);
                }
            }
            _ => {}
        }
    }
    if let Some(e) = &b.value {
        collect_expr_mutated_roots(e, out);
    }
}

fn collect_expr_mutated_roots(e: &Expr, out: &mut HashSet<String>) {
    use ExprKind::*;
    match &e.kind {
        Inout(p) => {
            out.insert(p.root.text.clone());
        }
        Not(x)
        | Neg(x)
        | BitNot(x)
        | Field(x, _)
        | CheckedPayload(x)
        | ExtractOption(x)
        | NumericUnary(_, x)
        | ConstructionBound(_, _, x)
        | Try(x)
        | Rebind(x)
        | Atom(_, x)
        | Sleep(x)
        | JsonEncode(x)
        | JsonDecode(_, _, x)
        | RobloxPropertyRead(x, ..)
        | RemoteSend(_, _, x)
        | OptionBlock(x)
        | Transform(_, x) => collect_expr_mutated_roots(x, out),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b)
        | RobloxPropertyWrite(a, _, _, b)
        | ProfileScope(a, b) => {
            collect_expr_mutated_roots(a, out);
            collect_expr_mutated_roots(b, out);
        }
        Array(xs)
        | Tuple(xs)
        | Call(_, xs)
        | Bracket(_, xs)
        | Engine(_, xs)
        | Parallel(_, xs)
        | Variant(_, xs)
        | Instantiate(_, _, _, xs)
        | Primitive(_, xs)
        | MathOp(_, xs)
        | StringOp(_, xs)
        | ChannelOp(_, _, xs)
        | RemoteEvent(_, _, _, xs)
        | Signal(_, _, _, xs) => {
            for a in xs {
                collect_expr_mutated_roots(a, out);
            }
        }
        Method(base, _, args) | Invoke(base, args) => {
            collect_expr_mutated_roots(base, out);
            for a in args {
                collect_expr_mutated_roots(a, out);
            }
        }
        Construct(_, _, fields, base) => {
            for (_, v) in fields {
                collect_expr_mutated_roots(v, out);
            }
            if let Some(b) = base {
                collect_expr_mutated_roots(b, out);
            }
        }
        PackRecord(_, fields) => {
            for (_, v) in fields {
                collect_expr_mutated_roots(v, out);
            }
        }
        OwnerMapContains(_, k, _) => collect_expr_mutated_roots(k, out),
        OwnerMapOp(_, _, k, _, input, limit) => {
            collect_expr_mutated_roots(k, out);
            if let Some(v) = input {
                collect_expr_mutated_roots(v, out);
            }
            if let Some(v) = limit {
                collect_expr_mutated_roots(v, out);
            }
        }
        If(c, a, b) | IfLet(_, c, a, b) => {
            collect_expr_mutated_roots(c, out);
            collect_mutated_roots(a, out);
            collect_mutated_roots(b, out);
        }
        Block(b) | EventHandler(_, b) | Closure(_, b) => collect_mutated_roots(b, out),
        Match(v, arms) => {
            collect_expr_mutated_roots(v, out);
            for arm in arms {
                collect_mutated_roots(&arm.body, out);
            }
        }
        Return(Some(x)) => collect_expr_mutated_roots(x, out),
        Realm(RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body)) => {
            collect_mutated_roots(body, out);
        }
        Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => collect_expr_mutated_roots(x, out),
        _ => {}
    }
}

/// Functions that may be invoked externally, indirectly, recursively, or outside the
/// normal reverse-topological call order must not specialize on observed internal call-site ranges.
pub(crate) fn collect_opaque_callers(
    module: &Module,
    external_entry: Option<&str>,
    include_tests: bool,
) -> HashSet<String> {
    let mut opaque = HashSet::new();
    if let Some(entry) = external_entry {
        opaque.insert(entry.to_owned());
    }
    for init in module.initializers.values() {
        opaque.insert(init.clone());
    }
    for c in &module.constants {
        collect_expr_all_fn_refs(&c.value, &mut opaque);
    }
    if include_tests {
        for t in &module.tests {
            collect_block_all_fn_refs(&t.body, &mut opaque);
        }
    }
    let mut seen = HashSet::new();
    for &idx in &module.order {
        let f = &module.functions[idx];
        if f.public || f.guard_arguments || f.type_params > 0 {
            opaque.insert(f.name.text.clone());
        }
        for pre in &f.requires {
            collect_expr_all_fn_refs(pre, &mut opaque);
        }
        for post in &f.ensures {
            collect_expr_all_fn_refs(post, &mut opaque);
        }
        let mut direct_calls = HashSet::new();
        collect_block_call_shapes(&f.body, &mut direct_calls, &mut opaque);
        if f.type_params > 0 {
            opaque.extend(direct_calls);
        } else {
            for callee in direct_calls {
                // Self-recursive or forward-called functions cannot rely on single-pass reverse order.
                if callee == f.name.text || !seen.contains(&callee) {
                    opaque.insert(callee);
                }
            }
        }
        seen.insert(f.name.text.clone());
    }
    opaque
}

fn collect_block_all_fn_refs(b: &Block, out: &mut HashSet<String>) {
    let mut calls = HashSet::new();
    collect_block_call_shapes(b, &mut calls, out);
    out.extend(calls);
}

fn collect_expr_all_fn_refs(e: &Expr, out: &mut HashSet<String>) {
    let mut calls = HashSet::new();
    collect_expr_call_shapes(e, &mut calls, out);
    out.extend(calls);
}

fn collect_block_call_shapes(
    b: &Block,
    direct: &mut HashSet<String>,
    indirect: &mut HashSet<String>,
) {
    for s in &b.statements {
        match s {
            Statement::Let(_, _, e)
            | Statement::Var(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Assign(_, e)
            | Statement::Discard(e)
            | Statement::Assert(e)
            | Statement::PayloadLet(_, e) => collect_expr_call_shapes(e, direct, indirect),
            Statement::MapSet(_, k, v, _) => {
                collect_expr_call_shapes(k, direct, indirect);
                collect_expr_call_shapes(v, direct, indirect);
            }
            Statement::MapRemove(_, k, _) => collect_expr_call_shapes(k, direct, indirect),
            Statement::ArraySet(_, i, v) | Statement::IndexSet(_, i, v) => {
                collect_expr_call_shapes(i, direct, indirect);
                collect_expr_call_shapes(v, direct, indirect);
            }
            Statement::If(_, c, a, b) => {
                collect_expr_call_shapes(c, direct, indirect);
                collect_block_call_shapes(a, direct, indirect);
                collect_block_call_shapes(b, direct, indirect);
            }
            Statement::ForArray(_, s, body)
            | Statement::ForSet(_, s, body, _)
            | Statement::ForMap(_, _, s, body) => {
                collect_expr_call_shapes(s, direct, indirect);
                collect_block_call_shapes(body, direct, indirect);
            }
            Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                collect_expr_call_shapes(a, direct, indirect);
                collect_expr_call_shapes(b, direct, indirect);
                collect_block_call_shapes(body, direct, indirect);
            }
            Statement::ForReceiver(_, _, body)
            | Statement::ForDrained(_, _, body)
            | Statement::ForOwnerMap(_, _, _, body)
            | Statement::Defer(_, body, _)
            | Statement::Spawn(_, body, _)
            | Statement::Branch(_, body, _) => collect_block_call_shapes(body, direct, indirect),
            Statement::Group { arms, .. } => {
                for (arm, _) in arms {
                    collect_block_call_shapes(arm, direct, indirect);
                }
            }
            Statement::PassOwner(op, _) => {
                if op.text != "dispose" {
                    indirect.insert(op.text.clone());
                }
            }
            Statement::OpenScope(_, _, Some((op, args))) => {
                indirect.insert(op.text.clone());
                for a in args {
                    collect_expr_call_shapes(a, direct, indirect);
                }
            }
            _ => {}
        }
    }
    if let Some(v) = &b.value {
        collect_expr_call_shapes(v, direct, indirect);
    }
}

fn collect_expr_call_shapes(
    e: &Expr,
    direct: &mut HashSet<String>,
    indirect: &mut HashSet<String>,
) {
    use ExprKind::*;
    match &e.kind {
        FunctionValue(n) | InoutTransform(n) => {
            indirect.insert(n.text.clone());
        }
        Call(n, xs) | Bracket(n, xs) => {
            direct.insert(n.text.clone());
            for a in xs {
                collect_expr_call_shapes(a, direct, indirect);
            }
        }
        Not(x)
        | Neg(x)
        | BitNot(x)
        | Field(x, _)
        | CheckedPayload(x)
        | ExtractOption(x)
        | NumericUnary(_, x)
        | ConstructionBound(_, _, x)
        | Try(x)
        | Rebind(x)
        | Atom(_, x)
        | Sleep(x)
        | JsonEncode(x)
        | JsonDecode(_, _, x)
        | RobloxPropertyRead(x, ..)
        | RemoteSend(_, _, x)
        | OptionBlock(x)
        | Transform(_, x) => collect_expr_call_shapes(x, direct, indirect),
        Return(Some(x)) => collect_expr_call_shapes(x, direct, indirect),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b)
        | RobloxPropertyWrite(a, _, _, b)
        | ProfileScope(a, b) => {
            collect_expr_call_shapes(a, direct, indirect);
            collect_expr_call_shapes(b, direct, indirect);
        }
        Array(xs)
        | Tuple(xs)
        | Engine(_, xs)
        | Parallel(_, xs)
        | Variant(_, xs)
        | Instantiate(_, _, _, xs)
        | Primitive(_, xs)
        | MathOp(_, xs)
        | StringOp(_, xs)
        | ChannelOp(_, _, xs)
        | RemoteEvent(_, _, _, xs)
        | Signal(_, _, _, xs) => {
            for a in xs {
                collect_expr_call_shapes(a, direct, indirect);
            }
        }
        Method(base, _, args) | Invoke(base, args) => {
            collect_expr_call_shapes(base, direct, indirect);
            for a in args {
                collect_expr_call_shapes(a, direct, indirect);
            }
        }
        Construct(_, _, fields, base) => {
            for (_, v) in fields {
                collect_expr_call_shapes(v, direct, indirect);
            }
            if let Some(b) = base {
                collect_expr_call_shapes(b, direct, indirect);
            }
        }
        PackRecord(_, fields) => {
            for (_, v) in fields {
                collect_expr_call_shapes(v, direct, indirect);
            }
        }
        OwnerMapContains(_, k, _) => collect_expr_call_shapes(k, direct, indirect),
        OwnerMapOp(_, _, k, _, input, limit) => {
            collect_expr_call_shapes(k, direct, indirect);
            if let Some(v) = input {
                collect_expr_call_shapes(v, direct, indirect);
            }
            if let Some(v) = limit {
                collect_expr_call_shapes(v, direct, indirect);
            }
        }
        If(c, a, b) | IfLet(_, c, a, b) => {
            collect_expr_call_shapes(c, direct, indirect);
            collect_block_call_shapes(a, direct, indirect);
            collect_block_call_shapes(b, direct, indirect);
        }
        Block(b) | EventHandler(_, b) | Closure(_, b) => {
            collect_block_call_shapes(b, direct, indirect);
        }
        Match(v, arms) => {
            collect_expr_call_shapes(v, direct, indirect);
            for arm in arms {
                collect_block_call_shapes(&arm.body, direct, indirect);
            }
        }
        Realm(RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body)) => {
            collect_block_call_shapes(body, direct, indirect);
        }
        Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => {
            collect_expr_call_shapes(x, direct, indirect);
        }
        _ => {}
    }
}
