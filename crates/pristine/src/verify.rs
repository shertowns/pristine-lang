//! Scalar verification over the checked compiler AST. Predicate parameters are
//! positional entry values. Postconditions take the return value last.
use super::*;
use std::collections::HashMap;
use std::fmt::Write;

mod accounts;
mod aggregate;
pub(crate) mod cache;
mod collections;
mod float;
mod report;
mod solver;
pub use report::{model_json, Report, ReturnAssumption};

#[derive(Clone, Copy, Default)]
pub struct Contract<'a> {
    /// Names of checked bool functions over the target's entry parameters.
    pub requires: &'a [&'a str],
    /// Names of checked bool functions over the entry parameters and result.
    pub ensures: &'a [&'a str],
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Proved,
    Refuted {
        args: Vec<Value>,
        function: String,
        span: Span,
        reason: String,
        also_false: Vec<Span>,
    },
    Unknown(String),
    Unsupported(String),
    ToolError(String),
    InvalidConfiguration(&'static str),
    Timeout,
}

type Check<T> = std::result::Result<T, Outcome>;
type Locals = HashMap<String, String>;

fn unsupported(feature: impl std::fmt::Display) -> Outcome {
    Outcome::Unsupported(format!("unsupported {feature}"))
}

fn unknown(message: impl Into<String>) -> Outcome {
    Outcome::Unknown(message.into())
}

fn range(term: &str) -> String {
    format!("(<= (- {MAX_INT}) {term} {MAX_INT})")
}

fn smt_int(n: i64) -> String {
    if n < 0 {
        format!("(- {})", n.unsigned_abs())
    } else {
        n.to_string()
    }
}

fn smt_binop(op: Op) -> Option<&'static str> {
    Some(match op {
        Op::Add => "+",
        Op::Sub => "-",
        Op::Mul => "*",
        Op::And => "and",
        Op::Or => "or",
        Op::Eq => "=",
        Op::Ne => "distinct",
        Op::Lt => "<",
        Op::Le => "<=",
        Op::Gt => ">",
        Op::Ge => ">=",
        _ => return None,
    })
}

fn unit_enum_variants(decl: &Declaration) -> Option<&[(Name, Fields)]> {
    match &decl.shape {
        Shape::Enum(vs) if !vs.is_empty() && vs.iter().all(|(_, fs)| fs.is_empty()) => Some(vs),
        _ => None,
    }
}

fn enum_tag_index(decl: &Declaration, variant: &str) -> Option<usize> {
    let Shape::Enum(vs) = &decl.shape else {
        return None;
    };
    vs.iter().position(|(v, _)| v.text == variant)
}

fn sort(ty: Type) -> Check<&'static str> {
    match ty {
        Type::Int => Ok("Int"),
        Type::Bool => Ok("Bool"),
        _ => Err(unsupported(format!("scalar type {ty:?}"))),
    }
}

// A value outside its defined path is unconstrained by language semantics.
// Its use is always accompanied by a separate, path-guarded obligation.
#[derive(Clone)]
struct ReturnState {
    ty: Type,
    returned: String,
    value: Option<String>,
}

#[derive(Default)]
struct Encoding<'a> {
    // Only the scalar verifier expands same-package helpers. Never assume a
    // postcondition just because the source declares one.
    helpers: HashMap<&'a str, &'a Function>,
    call_depth: usize,
    binary64: bool,
    interval_products: bool,
    product_zero_paths: Vec<String>,
    intervals: HashMap<String, (f64, f64)>,
    // Binary64 terms whose values have an exact, order-preserving Int form.
    exact_integers: HashMap<String, String>,
    sin_terms: Vec<String>,
    var_types: HashMap<String, Type>,
    ret: Option<ReturnState>,
    script: String,
    symbols: usize,
    nodes: usize,
    failures: Vec<String>,
}

impl Encoding<'_> {
    fn sort(&self, ty: Type) -> Check<&'static str> {
        if self.binary64 && ty.is_number() {
            Ok(float::SORT)
        } else {
            sort(ty)
        }
    }

    fn bind(&mut self, ty: Type, term: String) -> Check<String> {
        let name = format!("t{}", self.symbols);
        self.symbols += 1;
        writeln!(
            self.script,
            "(declare-const {name} {})\n(assert (= {name} {term}))",
            self.sort(ty)?
        )
        .unwrap();
        Ok(name)
    }

    fn guard(&mut self, path: &str, cond: &str) -> Check<String> {
        self.bind(Type::Bool, format!("(and {path} {cond})"))
    }

    fn require(&mut self, path: &str, cond: &str) {
        self.failures.push(format!("(and {path} (not {cond}))"));
    }

    fn violation(&self) -> String {
        format!("(or false {})", self.failures.join(" "))
    }

    fn declare_scalar(&mut self, symbol: &str, ty: Type) -> Check<String> {
        if self.binary64 && ty.is_number() {
            return Ok(float::parameter(self, symbol, ty));
        }
        writeln!(self.script, "(declare-const {symbol} {})", sort(ty)?).unwrap();
        if ty == Type::Int {
            writeln!(self.script, "(assert {})", range(symbol)).unwrap();
        }
        Ok(symbol.to_owned())
    }

    fn active_path(&mut self, path: &str) -> Check<String> {
        if let Some(ret) = &self.ret {
            if ret.returned != "false" {
                let not_ret = format!("(not {})", ret.returned);
                return self.guard(path, &not_ret);
            }
        }
        Ok(path.to_owned())
    }

    fn record_return(&mut self, active: &str, val: String) -> Check<()> {
        let Some(mut ret) = self.ret.take() else {
            return Err(unknown("early return outside function body"));
        };
        let effective = if ret.returned == "false" {
            active.to_owned()
        } else {
            let not_prev = format!("(not {})", ret.returned);
            self.guard(active, &not_prev)?
        };
        let new_val = match ret.value.take() {
            None => val,
            Some(prev) => self.bind(ret.ty, format!("(ite {effective} {val} {prev})"))?,
        };
        let new_ret = if ret.returned == "false" {
            effective
        } else {
            self.bind(Type::Bool, format!("(or {} {effective})", ret.returned))?
        };
        ret.returned = new_ret;
        ret.value = Some(new_val);
        self.ret = Some(ret);
        Ok(())
    }

    fn dummy_value(&self, ty: Type) -> Check<String> {
        if self.binary64 && ty.is_number() {
            return Ok(float::literal(0.0));
        }
        match ty {
            Type::Int => Ok("0".into()),
            Type::Bool => Ok("false".into()),
            _ => Err(unsupported(format!("scalar type {ty:?}"))),
        }
    }

    fn merge_env(&mut self, base: &mut Locals, cond: &str, yes: &Locals, no: &Locals) -> Check<()> {
        let mut keys: Vec<String> = base.keys().cloned().collect();
        keys.sort_unstable();
        for name in keys {
            let orig = &base[&name];
            let sy = &yes[&name];
            let sn = &no[&name];
            if sy != orig || sn != orig {
                let ty = *self
                    .var_types
                    .get(&name)
                    .ok_or_else(|| unknown("missing mutated variable type"))?;
                let merged = self.bind(ty, format!("(ite {cond} {sy} {sn})"))?;
                base.insert(name, merged);
            }
        }
        Ok(())
    }

    fn if_discard(
        &mut self,
        cond: &Expr,
        yes: &Block,
        no: &Block,
        env: &mut Locals,
        cur: &str,
        path: &str,
    ) -> Check<()> {
        let c = self.expr(cond, env, cur)?;
        let cur = self.active_path(path)?;
        let p_yes = self.guard(&cur, &c)?;
        let p_no = self.guard(&cur, &format!("(not {c})"))?;
        let saved_types = self.var_types.clone();
        let env_yes = self.block_discard(yes, env.clone(), &p_yes)?;
        self.var_types = saved_types.clone();
        let env_no = self.block_discard(no, env.clone(), &p_no)?;
        self.var_types = saved_types;
        self.merge_env(env, &c, &env_yes, &env_no)
    }

    fn discard_expr(
        &mut self,
        val: &Expr,
        env: &mut Locals,
        cur: &str,
        path: &str,
        allow_other: bool,
    ) -> Check<()> {
        match &val.kind {
            ExprKind::Unit => {}
            ExprKind::Return(Some(arg)) => {
                let v = self.expr(arg, env, cur)?;
                self.record_return(cur, v)?;
            }
            ExprKind::If(cond, yes, no) => self.if_discard(cond, yes, no, env, cur, path)?,
            ExprKind::Block(b) => {
                let outer_keys: Vec<String> = env.keys().cloned().collect();
                let saved_types = self.var_types.clone();
                let inner = self.block_discard(b, std::mem::take(env), cur)?;
                self.var_types = saved_types;
                *env = outer_keys
                    .into_iter()
                    .filter_map(|k| inner.get(&k).cloned().map(|v| (k, v)))
                    .collect();
            }
            _ if allow_other => {
                let _ = self.expr(val, env, cur)?;
            }
            _ => return Err(unsupported("statement")),
        }
        Ok(())
    }

    fn block_discard(&mut self, block: &Block, env: Locals, path: &str) -> Check<Locals> {
        let mut env = self.block_env(block, env, path)?;
        if let Some(val) = &block.value {
            let cur = self.active_path(path)?;
            self.discard_expr(val, &mut env, &cur, path, true)?;
        }
        Ok(env)
    }

    fn block_env(&mut self, block: &Block, mut env: Locals, path: &str) -> Check<Locals> {
        for stmt in &block.statements {
            let cur = self.active_path(path)?;
            match stmt {
                Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                    let v = self.expr(e, &env, &cur)?;
                    if let Some(ty) = e.ty {
                        self.var_types.insert(n.text.clone(), ty);
                    }
                    env.insert(n.text.clone(), v);
                }
                Statement::Assign(place, e) if place.fields.is_empty() => {
                    let v = self.expr(e, &env, &cur)?;
                    if let Some(ty) = e.ty {
                        self.var_types.insert(place.root.text.clone(), ty);
                    }
                    env.insert(place.root.text.clone(), v);
                }
                Statement::Assert(e) => {
                    let v = self.expr(e, &env, &cur)?;
                    let post = self.active_path(path)?;
                    self.require(&post, &v);
                }
                Statement::If(None, cond, yes, no) => {
                    self.if_discard(cond, yes, no, &mut env, &cur, path)?;
                }
                Statement::ForRange(n, start, end, body) => {
                    let (Some(lo), Some(hi)) = (const_int(start), const_int(end)) else {
                        return Err(unknown("for range loop requires constant integer bounds"));
                    };
                    if hi.saturating_sub(lo) > 32 || has_break_or_continue(body) {
                        return Err(unknown(
                            "for range loop exceeds unroll budget or uses break/continue",
                        ));
                    }
                    let outer_keys: Vec<String> = env.keys().cloned().collect();
                    let saved_types = self.var_types.clone();
                    let prev_val = env.get(&n.text).cloned();
                    for k in lo..hi {
                        self.var_types = saved_types.clone();
                        self.var_types.insert(n.text.clone(), Type::Int);
                        let iter_path = self.active_path(&cur)?;
                        env.insert(n.text.clone(), smt_int(k));
                        let inner = self.block_discard(body, env, &iter_path)?;
                        env = outer_keys
                            .iter()
                            .filter_map(|key| inner.get(key).cloned().map(|v| (key.clone(), v)))
                            .collect();
                    }
                    match prev_val {
                        Some(v) => {
                            env.insert(n.text.clone(), v);
                        }
                        None => {
                            env.remove(&n.text);
                        }
                    }
                    self.var_types = saved_types;
                }
                Statement::WhileBounded(cond, bound, body) => {
                    let Some(limit) = const_int(bound) else {
                        return Err(unknown(
                            "bounded while loop requires constant integer bound",
                        ));
                    };
                    if limit > 32 || has_break_or_continue(body) {
                        return Err(unknown(
                            "bounded while loop exceeds unroll budget or uses break/continue",
                        ));
                    }
                    let saved_types = self.var_types.clone();
                    let mut still_running = cur.clone();
                    for _ in 0..limit.max(0) {
                        self.var_types = saved_types.clone();
                        let step_path = self.active_path(&still_running)?;
                        let c = self.expr(cond, &env, &step_path)?;
                        let step_path = self.active_path(&step_path)?;
                        let iter_path = self.guard(&step_path, &c)?;
                        let env_after = self.block_discard(body, env.clone(), &iter_path)?;
                        self.var_types = saved_types.clone();
                        let orig_env = env.clone();
                        self.merge_env(&mut env, &iter_path, &env_after, &orig_env)?;
                        still_running = iter_path;
                    }
                    self.var_types = saved_types;
                }
                Statement::Discard(e) => self.discard_expr(e, &mut env, &cur, path, false)?,
                _ => return Err(unsupported("statement")),
            }
        }
        Ok(env)
    }

    fn block(
        &mut self,
        block: &Block,
        env: Locals,
        path: &str,
        expected_ty: Option<Type>,
        allow_outer_mut: bool,
    ) -> Check<String> {
        let before = (!allow_outer_mut).then(|| env.clone());
        let env = self.block_env(block, env, path)?;
        if let Some(orig) = before {
            for (k, v) in &orig {
                if env.get(k) != Some(v) {
                    return Err(unknown("mutation inside value expression"));
                }
            }
        }
        let cur = self.active_path(path)?;
        if let Some(val) = &block.value {
            if let ExprKind::Return(Some(arg)) = &val.kind {
                let v = self.expr(arg, &env, &cur)?;
                self.record_return(&cur, v)?;
                let dummy_ty = expected_ty
                    .or_else(|| self.ret.as_ref().map(|r| r.ty))
                    .ok_or_else(|| unknown("expected scalar block result"))?;
                return self.dummy_value(dummy_ty);
            }
            self.expr(val, &env, &cur)
        } else if self.ret.as_ref().is_some_and(|r| r.value.is_some()) {
            let dummy_ty = expected_ty
                .or_else(|| self.ret.as_ref().map(|r| r.ty))
                .ok_or_else(|| unknown("expected scalar block result"))?;
            self.dummy_value(dummy_ty)
        } else {
            Err(unknown("expected scalar block result"))
        }
    }

    fn expr(&mut self, e: &Expr, env: &Locals, path: &str) -> Check<String> {
        self.nodes += 1;
        if self.nodes > 4096 {
            return Err(unknown("scalar expression budget exceeded"));
        }
        if let ExprKind::Return(Some(arg)) = &e.kind {
            let cur = self.active_path(path)?;
            let v = self.expr(arg, env, &cur)?;
            self.record_return(&cur, v)?;
            let dummy_ty =
                e.ty.filter(|t| self.sort(*t).is_ok())
                    .or_else(|| self.ret.as_ref().map(|r| r.ty))
                    .ok_or_else(|| unsupported("return type"))?;
            return self.dummy_value(dummy_ty);
        }
        let ty = e.ty.ok_or_else(|| unknown("expected checked expression"))?;
        self.sort(ty)?;
        if self.binary64 {
            if let Some(term) = float::expression(self, e, env, path)? {
                return Ok(term);
            }
        }
        let term = match &e.kind {
            ExprKind::Int(n) => return Ok(smt_int(*n)),
            ExprKind::Bool(b) => return Ok(b.to_string()),
            ExprKind::Name(n) => {
                return env
                    .get(&n.text)
                    .cloned()
                    .ok_or_else(|| unknown("missing checked binding"))
            }
            ExprKind::Field(base, field) => {
                let place = Place::from_expr(base).ok_or_else(|| unsupported("projection"))?;
                return env
                    .get(&format!("{}.{}", place.key(), field.text))
                    .cloned()
                    .ok_or_else(|| unsupported("record field"));
            }
            ExprKind::Block(b) => return self.block(b, env.clone(), path, Some(ty), false),
            ExprKind::Call(n, args) => return self.scalar_call(n, args, env, path),
            ExprKind::Not(x) => format!("(not {})", self.expr(x, env, path)?),
            ExprKind::Neg(x) => format!("(- {})", self.expr(x, env, path)?),
            ExprKind::If(c, a, b) => {
                let c = self.expr(c, env, path)?;
                let yes = self.guard(path, &c)?;
                let no = self.guard(path, &format!("(not {c})"))?;
                let a = self.block(a, env.clone(), &yes, Some(ty), false)?;
                let b = self.block(b, env.clone(), &no, Some(ty), false)?;
                format!("(ite {c} {a} {b})")
            }
            ExprKind::Bin(op, a, b) => {
                let x = self.expr(a, env, path)?;
                let mid = self.active_path(path)?;
                let rhs_path = match op {
                    Op::And => self.guard(&mid, &x)?,
                    Op::Or => self.guard(&mid, &format!("(not {x})"))?,
                    _ => mid,
                };
                let y = self.expr(b, env, &rhs_path)?;
                let smt = smt_binop(*op).ok_or_else(|| unsupported("binary operator"))?;
                format!("({smt} {x} {y})")
            }
            ExprKind::MathOp(op, args) if ty == Type::Int => match (op, args.as_slice()) {
                (numeric::MathOp::Abs, [x]) => {
                    let x = self.expr(x, env, path)?;
                    format!("(ite (< {x} 0) (- {x}) {x})")
                }
                (numeric::MathOp::Sign, [x]) => {
                    let x = self.expr(x, env, path)?;
                    format!("(ite (< {x} 0) (- 1) (ite (> {x} 0) 1 0))")
                }
                (numeric::MathOp::Min, [a, b]) => {
                    let a = self.expr(a, env, path)?;
                    let b = self.expr(b, env, path)?;
                    format!("(ite (<= {a} {b}) {a} {b})")
                }
                (numeric::MathOp::Max, [a, b]) => {
                    let a = self.expr(a, env, path)?;
                    let b = self.expr(b, env, path)?;
                    format!("(ite (>= {a} {b}) {a} {b})")
                }
                (numeric::MathOp::Clamp, [x, lo, hi]) => {
                    let x = self.expr(x, env, path)?;
                    let lo = self.expr(lo, env, path)?;
                    let hi = self.expr(hi, env, path)?;
                    let above = self.bind(Type::Int, format!("(ite (>= {x} {lo}) {x} {lo})"))?;
                    format!("(ite (<= {above} {hi}) {above} {hi})")
                }
                _ => return Err(unsupported("math operation")),
            },
            _ => return Err(unsupported("expression")),
        };
        let v = self.bind(ty, term)?;
        if matches!(e.kind, ExprKind::Bin(Op::Add | Op::Sub | Op::Mul, ..)) {
            let post = self.active_path(path)?;
            self.require(&post, &range(&v));
        }
        Ok(v)
    }

    fn scalar_call(&mut self, n: &Name, args: &[Expr], env: &Locals, path: &str) -> Check<String> {
        let Some(&callee) = self.helpers.get(n.text.as_str()) else {
            return Err(unsupported(format!("call '{}'", n.text)));
        };
        if self.call_depth >= 8 {
            return Err(unknown("recursive or deep scalar call"));
        }
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            let active = self.active_path(path)?;
            values.push(self.expr(arg, env, &active)?);
        }
        let active = self.active_path(path)?;
        let caller_types = std::mem::take(&mut self.var_types);
        self.call_depth += 1;
        // Check the argument obligations in the caller's path, then encode
        // the actual body, including its arithmetic and assertion failures.
        if !callee.requires.is_empty() {
            let params = bindings(callee, &values);
            for pre in &callee.requires {
                let condition = self.expr(pre, &params, &active)?;
                self.require(&active, &condition);
            }
        }
        let result = self.function(callee, &values, &active);
        self.call_depth -= 1;
        self.var_types = caller_types;
        result
    }

    fn function(&mut self, f: &Function, args: &[String], path: &str) -> Check<String> {
        if f.effects.invocation.contains(&Effect::Fails) {
            return Err(unsupported("failable function"));
        }
        if !f.effects.invocation.is_empty() {
            return Err(unsupported("effectful function"));
        }
        let mut env = Locals::new();
        for ((n, ty), v) in f.params.iter().zip(args) {
            self.var_types.insert(n.text.clone(), *ty);
            env.insert(n.text.clone(), v.clone());
        }
        let saved_ret = self.ret.replace(ReturnState {
            ty: f.result,
            returned: "false".into(),
            value: None,
        });
        let tail = self.block(&f.body, env, path, Some(f.result), true);
        let ret = self.ret.take().unwrap();
        self.ret = saved_ret;
        let tail = tail?;
        if let Some(rv) = ret.value {
            if f.body.value.is_none() {
                Ok(rv)
            } else {
                self.bind(f.result, format!("(ite {} {rv} {tail})", ret.returned))
            }
        } else {
            Ok(tail)
        }
    }
}

pub(super) fn const_int(e: &Expr) -> Option<i64> {
    match &e.kind {
        ExprKind::Int(n) => Some(*n),
        ExprKind::Neg(inner) => const_int(inner).and_then(i64::checked_neg),
        _ => None,
    }
}

pub(super) fn has_break_or_continue(block: &Block) -> bool {
    use std::ops::ControlFlow;
    fn visit_expr(e: &Expr) -> ControlFlow<()> {
        match &e.kind {
            ExprKind::LoopExit(_) => ControlFlow::Break(()),
            ExprKind::Closure(..)
            | ExprKind::EventHandler(..)
            | ExprKind::Transform(..)
            | ExprKind::Realm(RealmExpr::Submit(..) | RealmExpr::Register(..)) => {
                ControlFlow::Continue(())
            }
            _ => e.try_for_each_child(visit_child),
        }
    }
    fn visit_child(c: AstChild<'_>) -> ControlFlow<()> {
        match c {
            AstChild::Expr(e) => visit_expr(e),
            AstChild::Block(b) => visit_block(b),
        }
    }
    fn visit_block(b: &Block) -> ControlFlow<()> {
        b.try_for_each_child(|n| match n {
            AstNode::Expr(e) => visit_expr(e),
            AstNode::Stmt(
                Statement::Spawn(..) | Statement::Branch(..) | Statement::Group { .. },
            ) => ControlFlow::Continue(()),
            AstNode::Stmt(s) => s.try_for_each_child(visit_child),
        })
    }
    visit_block(block).is_break()
}

/// Prove defined execution and every postcondition for all admitted inputs.
/// Requires clauses are evaluated left to right and must be defined whenever
/// earlier clauses hold. An empty input domain yields Unknown.
pub fn verify(module: &Module, target: &str, contract: Contract<'_>) -> Outcome {
    // Keep the original programmatic verification API's unknown category.
    // Source reports retain finer reasons for machine consumers.
    match check(module, target, contract).unwrap_or_else(|outcome| outcome) {
        Outcome::Unsupported(why) | Outcome::ToolError(why) => Outcome::Unknown(why),
        Outcome::InvalidConfiguration(why) => Outcome::Unknown(why.into()),
        other => other,
    }
}

fn check(module: &Module, target: &str, contract: Contract<'_>) -> Check<Outcome> {
    let lookup = |name: &str| {
        module
            .functions
            .iter()
            .find(|f| f.name.text == name)
            .ok_or_else(|| unknown(format!("unknown function '{name}'")))
    };
    let f = lookup(target)?;
    if f.checked_entry && !f.requires.is_empty() {
        return Err(unknown("use source contracts to verify an enforced entry"));
    }
    let predicates = |names: &[&str], post: bool| -> Check<Vec<Predicate>> {
        names
            .iter()
            .map(|name| {
                let p = lookup(name)?;
                if p.checked_entry && !p.requires.is_empty() {
                    return Err(unknown("predicate has its own enforced preconditions"));
                }
                let types = f
                    .params
                    .iter()
                    .map(|(_, ty)| *ty)
                    .chain(post.then_some(f.result));
                if p.result != Type::Bool || !p.params.iter().map(|(_, ty)| *ty).eq(types) {
                    return Err(unknown(format!("invalid predicate signature '{name}'")));
                }
                Ok(Predicate::Named(p))
            })
            .collect()
    };
    prove(
        module,
        f,
        &predicates(contract.requires, false)?,
        &predicates(contract.ensures, true)?,
    )
}

// A source clause never occupies a callable name in the user's module.
enum Predicate<'a> {
    Named(&'a Function),
    Clause(&'a Expr),
}

fn bindings<T: Clone>(f: &Function, args: &[T]) -> HashMap<String, T> {
    let names = f
        .params
        .iter()
        .map(|(p, _)| p.text.as_str())
        .chain(["result"]);
    names
        .zip(args)
        .map(|(name, v)| (name.to_owned(), v.clone()))
        .collect()
}

impl Predicate<'_> {
    fn encode(
        &self,
        enc: &mut Encoding,
        f: &Function,
        args: &[String],
        path: &str,
    ) -> Check<String> {
        match self {
            Self::Named(p) => enc.function(p, args, path),
            Self::Clause(e) => enc.expr(e, &bindings(f, args), path),
        }
    }

    fn evaluate(&self, module: &Module, f: &Function, args: &[Value]) -> Result<Value> {
        match self {
            Self::Named(p) => module.replay_call(p, args).map(|(value, _)| value),
            Self::Clause(e) => module.eval_clause(e, bindings(f, args)),
        }
    }

    fn location<'a>(&'a self, f: &'a Function) -> (&'a str, Span) {
        match self {
            Self::Named(p) => (&p.name.text, p.body.span),
            Self::Clause(e) => (&f.name.text, e.span),
        }
    }
}

fn declared(module: &Module, f: &Function) -> Outcome {
    if f.inout.contains(&true) {
        if collections::applies(module, f) {
            return collections::prove(module, f).unwrap_or_else(|o| o);
        }
        return accounts::prove(module, f).unwrap_or_else(|o| o);
    }
    let requires: Vec<_> = f.requires.iter().map(Predicate::Clause).collect();
    let ensures: Vec<_> = f.ensures.iter().map(Predicate::Clause).collect();
    prove(module, f, &requires, &ensures).unwrap_or_else(|o| o)
}

fn prove(
    module: &Module,
    f: &Function,
    requires: &[Predicate],
    ensures: &[Predicate],
) -> Check<Outcome> {
    if f.type_params > 0 {
        return Err(unknown("generic functions require instantiation"));
    }
    if f.inout.contains(&true) {
        return Err(unknown("inout verification requires source clauses"));
    }
    if aggregate::applies(module, f) {
        return aggregate::prove(module, f, requires, ensures);
    }
    let mut enc = Encoding {
        binary64: true,
        helpers: module
            .functions
            .iter()
            .filter(|g| {
                let same_package = match (&f.source, &g.source) {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                same_package
                    && !g.ensures.is_empty()
                    && g.type_params == 0
                    && !g.checked_return
                    && !g.inout.contains(&true)
                    && g.effects.invocation.is_empty()
                    && matches!(g.result, Type::Int | Type::Bool)
                    && g.params
                        .iter()
                        .all(|(_, t)| matches!(t, Type::Int | Type::Bool))
            })
            .map(|g| (g.name.text.as_str(), g))
            .collect(),
        ..Encoding::default()
    };
    enc.sort(f.result)?;
    if f.params.len() > 64 || requires.len() + ensures.len() > 64 {
        return Err(unknown("scalar signature or clause budget exceeded"));
    }
    let mut args = Vec::new();
    let mut types = Vec::new();
    for (i, (_, ty)) in f.params.iter().enumerate() {
        args.push(enc.declare_scalar(&format!("p{i}"), *ty)?);
        types.push(*ty);
    }
    let mut admitted = "true".to_string();
    for pre in requires {
        let v = pre.encode(&mut enc, f, &args, &admitted)?;
        admitted = enc.guard(&admitted, &v)?;
    }
    let abstract_pre = !enc.sin_terms.is_empty();
    let result = enc.function(f, &args, &admitted)?;
    let mut post_args = args.clone();
    post_args.push(result);
    for post in ensures {
        let v = post.encode(&mut enc, f, &post_args, &admitted)?;
        enc.require(&admitted, &v);
    }

    // A panic terminates execution. Encoding later expressions even on a
    // panicking path preserves this disjunction: the earlier failure already
    // violates totality. Replay identifies the first actual failure.
    let violation = enc.violation();
    if let Some(outcome) = float::counterexample(&mut enc, &violation, &types, |values| {
        replay(module, f, requires, ensures, values)
    })? {
        return Ok(outcome);
    }
    if !solver::sat(&enc.script, &admitted)? {
        return Err(unknown("unsatisfiable preconditions"));
    }
    if abstract_pre {
        let witness = solver::model(&enc.script, &admitted, &types)?;
        if !requires
            .iter()
            .all(|p| matches!(p.evaluate(module, f, &witness), Ok(Value::Bool(true))))
        {
            return Err(unknown("abstract precondition witness did not reproduce"));
        }
    }
    Ok(Outcome::Proved)
}

fn replay_declared(module: &Module, f: &Function, args: Vec<Value>) -> Outcome {
    let requires: Vec<_> = f.requires.iter().map(Predicate::Clause).collect();
    let ensures: Vec<_> = f.ensures.iter().map(Predicate::Clause).collect();
    replay(module, f, &requires, &ensures, args)
}

fn replay(
    module: &Module,
    f: &Function,
    requires: &[Predicate],
    ensures: &[Predicate],
    args: Vec<Value>,
) -> Outcome {
    let failed = |name: &str, d: Diagnostic| {
        if d.code == "V0002" {
            return unknown(d.message);
        }
        if !matches!(d.code, "R0001" | "R0002" | "R0003" | "V0001") {
            return unknown(format!(
                "counterexample replay failed: {} {}",
                d.code, d.message
            ));
        }
        Outcome::Refuted {
            args: args.clone(),
            function: name.into(),
            span: d.span,
            also_false: Vec::new(),
            reason: format!("{} {}", d.code, d.message),
        }
    };
    for pre in requires {
        let (name, _) = pre.location(f);
        match pre.evaluate(module, f, &args) {
            Ok(Value::Bool(true)) => (),
            Err(d) => return failed(name, d),
            _ => return unknown("counterexample excluded by precondition during replay"),
        }
    }
    let mut post_args = args.clone();
    let post_env = match module.replay_call(f, &args) {
        Ok((v, env)) => {
            post_args.push(v);
            env
        }
        Err(d) => return failed(&f.name.text, d),
    };
    for (index, post) in ensures.iter().enumerate() {
        let (name, span) = post.location(f);
        let value = match post {
            Predicate::Clause(e) => module.eval_clause(e, post_env.clone()),
            _ => post.evaluate(module, f, &post_args),
        };
        match value {
            Ok(Value::Bool(false)) => {
                let mut outcome = failed(name, error("V0001", span, "postcondition false"));
                if let Outcome::Refuted { also_false, .. } = &mut outcome {
                    for later in &ensures[index + 1..] {
                        if let Predicate::Clause(e) = later {
                            if matches!(
                                module.eval_clause(e, post_env.clone()),
                                Ok(Value::Bool(false))
                            ) {
                                also_false.push(e.span);
                            }
                        }
                    }
                }
                return outcome;
            }
            Ok(Value::Bool(true)) => (),
            Err(d) => return failed(name, d),
            _ => return unknown("predicate returned a non-boolean during replay"),
        }
    }
    unknown("solver counterexample did not reproduce")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unreproduced_model_is_unknown() {
        let m = compile("fn f(x:int)->int { x + 1 }").unwrap();
        let outcome = replay(&m, &m.functions[0], &[], &[], vec![Value::Int(7)]);
        assert!(
            matches!(outcome, Outcome::Unknown(reason) if reason.contains("did not reproduce"))
        );
    }
}
