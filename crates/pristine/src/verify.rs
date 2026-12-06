//! Scalar verification over the checked compiler AST. Predicate parameters are
//! positional entry values. Postconditions take the return value last.
use super::*;
use std::collections::HashMap;
use std::fmt::Write;

mod accounts;
mod collections;
pub(crate) mod cache;
mod aggregate;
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
    Timeout,
}

type Check<T> = std::result::Result<T, Outcome>;
type Locals = HashMap<String, String>;

fn unknown(message: impl Into<String>) -> Outcome {
    Outcome::Unknown(message.into())
}

fn range(term: &str) -> String {
    format!("(<= (- {MAX_INT}) {term} {MAX_INT})")
}

fn sort(ty: Type) -> Check<&'static str> {
    #[allow(unreachable_patterns)]
    match ty {
        Type::Int => Ok("Int"),
        Type::Bool => Ok("Bool"),
        _ => Err(unknown(format!("unsupported scalar type {ty:?}"))),
    }
}

// A value outside its defined path is unconstrained by language semantics.
// Its use is always accompanied by a separate, path-guarded obligation.
#[derive(Default)]
struct Encoding {
    binary64: bool,
    interval_products: bool,
    product_zero_paths: Vec<String>,
    intervals: HashMap<String, (f64,f64)>,
    sin_terms: Vec<String>,
    var_types: HashMap<String, Type>,
    script: String,
    symbols: usize,
    nodes: usize,
    failures: Vec<String>,
}

impl Encoding {
    fn sort(&self, ty: Type) -> Check<&'static str> {
        if self.binary64 && ty.dimension().is_some() {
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

    fn block_env(&mut self, block: &Block, mut env: Locals, path: &str) -> Check<Locals> {
        for stmt in &block.statements {
            #[allow(unreachable_patterns)]
            match stmt {
                Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                    let v = self.expr(e, &env, path)?;
                    if let Some(ty) = e.ty {
                        self.var_types.insert(n.text.clone(), ty);
                    }
                    env.insert(n.text.clone(), v);
                }
                Statement::Assign(place, e) if place.fields.is_empty() => {
                    let v = self.expr(e, &env, path)?;
                    if let Some(ty) = e.ty {
                        self.var_types.insert(place.root.text.clone(), ty);
                    }
                    env.insert(place.root.text.clone(), v);
                }
                Statement::Assert(e) => {
                    let v = self.expr(e, &env, path)?;
                    self.require(path, &v);
                }
                Statement::If(None, cond, yes, no) => {
                    let c = self.expr(cond, &env, path)?;
                    let p_yes = self.guard(path, &c)?;
                    let p_no = self.guard(path, &format!("(not {c})"))?;
                    let env_yes = self.block_env(yes, env.clone(), &p_yes)?;
                    let env_no = self.block_env(no, env.clone(), &p_no)?;
                    let keys: Vec<String> = env.keys().cloned().collect();
                    for name in keys {
                        let orig = &env[&name];
                        let sy = &env_yes[&name];
                        let sn = &env_no[&name];
                        if sy != orig || sn != orig {
                            let ty = *self
                                .var_types
                                .get(&name)
                                .ok_or_else(|| unknown("missing mutated variable type"))?;
                            let merged = self.bind(ty, format!("(ite {c} {sy} {sn})"))?;
                            env.insert(name, merged);
                        }
                    }
                }
                Statement::ForRange(n, start, end, body) => {
                    let (Some(lo), Some(hi)) = (const_int(start), const_int(end)) else {
                        return Err(unknown("for range loop requires constant integer bounds"));
                    };
                    if hi.saturating_sub(lo) > 32 || has_loop_exit(body) {
                        return Err(unknown("for range loop exceeds unroll budget or uses break/continue"));
                    }
                    let prev_val = env.get(&n.text).cloned();
                    let prev_ty = self.var_types.get(&n.text).copied();
                    self.var_types.insert(n.text.clone(), Type::Int);
                    for k in lo..hi {
                        let lit = if k < 0 {
                            format!("(- {})", k.unsigned_abs())
                        } else {
                            k.to_string()
                        };
                        env.insert(n.text.clone(), lit);
                        env = self.block_env(body, env, path)?;
                    }
                    match prev_val {
                        Some(v) => {
                            env.insert(n.text.clone(), v);
                        }
                        None => {
                            env.remove(&n.text);
                        }
                    }
                    match prev_ty {
                        Some(t) => {
                            self.var_types.insert(n.text.clone(), t);
                        }
                        None => {
                            self.var_types.remove(&n.text);
                        }
                    }
                }
                Statement::Discard(e) if matches!(e.kind, ExprKind::Unit) => {}
                _ => return Err(unknown("unsupported statement")),
            }
        }
        Ok(env)
    }

    fn block(&mut self, block: &Block, env: Locals, path: &str) -> Check<String> {
        let env = self.block_env(block, env, path)?;
        self.expr(
            block
                .value
                .as_ref()
                .ok_or_else(|| unknown("expected scalar block result"))?,
            &env,
            path,
        )
    }

    fn expr(&mut self, e: &Expr, env: &Locals, path: &str) -> Check<String> {
        self.nodes += 1;
        if self.nodes > 4096 {
            return Err(unknown("scalar expression budget exceeded"));
        }
        let ty = e.ty.ok_or_else(|| unknown("expected checked expression"))?;
        self.sort(ty)?;
        if self.binary64 {
            if let Some(term) = float::expression(self, e, env, path)? {
                return Ok(term);
            }
        }
        #[allow(unreachable_patterns)]
        let term = match &e.kind {
            ExprKind::Int(n) => {
                return Ok(if *n < 0 {
                    format!("(- {})", n.unsigned_abs())
                } else {
                    n.to_string()
                })
            }
            ExprKind::Bool(b) => return Ok(b.to_string()),
            ExprKind::Name(n) => {
                return env
                    .get(&n.text)
                    .cloned()
                    .ok_or_else(|| unknown("missing checked binding"))
            }
            ExprKind::Field(base, field) => {
                let place = Place::from_expr(base).ok_or_else(|| unknown("unsupported projection"))?;
                let mut key = place.root.text;
                for n in place.fields { write!(key, ".{}", n.text).unwrap(); }
                return env
                    .get(&format!("{key}.{}", field.text))
                    .cloned()
                    .ok_or_else(|| unknown("unsupported record field"));
            }
            ExprKind::Call(n, _) => return Err(unknown(format!("unsupported call '{}'", n.text))),
            ExprKind::Not(x) => format!("(not {})", self.expr(x, env, path)?),
            ExprKind::Neg(x) => format!("(- {})", self.expr(x, env, path)?),
            ExprKind::If(c, a, b) => {
                let c = self.expr(c, env, path)?;
                let yes = self.guard(path, &c)?;
                let no = self.guard(path, &format!("(not {c})"))?;
                let a = self.block(a, env.clone(), &yes)?;
                let b = self.block(b, env.clone(), &no)?;
                format!("(ite {c} {a} {b})")
            }
            ExprKind::Bin(op, a, b) => {
                let x = self.expr(a, env, path)?;
                let rhs_path = match op {
                    Op::And => self.guard(path, &x)?,
                    Op::Or => self.guard(path, &format!("(not {x})"))?,
                    _ => path.to_owned(),
                };
                let y = self.expr(b, env, &rhs_path)?;
                let smt = match op {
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
                    _ => return Err(unknown("unsupported binary operator")),
                };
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
                _ => return Err(unknown("unsupported math operation")),
            },
            _ => return Err(unknown("unsupported expression")),
        };
        let v = self.bind(ty, term)?;
        if matches!(e.kind, ExprKind::Bin(Op::Add | Op::Sub | Op::Mul, ..)) {
            self.require(path, &range(&v));
        }
        Ok(v)
    }

    fn function(&mut self, f: &Function, args: &[String], path: &str) -> Check<String> {
        if f.native {
            return Err(unknown("native implementation requires trusted semantics"));
        }
        if f.effects.invocation.contains(&Effect::Fails) {
            return Err(unknown("unsupported failable function"));
        }
        if !f.effects.invocation.is_empty() {
            return Err(unknown("unsupported effectful function"));
        }
        let mut env = Locals::new();
        for ((n, ty), v) in f.params.iter().zip(args) {
            self.var_types.insert(n.text.clone(), *ty);
            env.insert(n.text.clone(), v.clone());
        }
        self.block(&f.body, env, path)
    }
}

pub(super) fn const_int(e: &Expr) -> Option<i64> {
    match &e.kind {
        ExprKind::Int(n) => Some(*n),
        ExprKind::Neg(inner) => const_int(inner).and_then(i64::checked_neg),
        _ => None,
    }
}

pub(super) fn has_loop_exit(block: &Block) -> bool {
    fn in_expr(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::LoopExit(_) => true,
            ExprKind::Block(b) => has_loop_exit(b),
            ExprKind::If(_, a, b) | ExprKind::IfLet(_, _, a, b) => has_loop_exit(a) || has_loop_exit(b),
            ExprKind::Match(_, arms) => arms.iter().any(|arm| has_loop_exit(&arm.body)),
            _ => false,
        }
    }
    block.value.as_deref().is_some_and(in_expr)
        || block.statements.iter().any(|s| match s {
            Statement::Discard(e) => in_expr(e),
            Statement::If(_, _, a, b) => has_loop_exit(a) || has_loop_exit(b),
            Statement::ForRange(_, _, _, b) | Statement::ForArray(_, _, b) => has_loop_exit(b),
            _ => false,
        })
}

/// Prove defined execution and every postcondition for all admitted inputs.
/// Requires clauses are evaluated left to right and must be defined whenever
/// earlier clauses hold. An empty input domain yields Unknown.
pub fn verify(module: &Module, target: &str, contract: Contract<'_>) -> Outcome {
    check(module, target, contract).unwrap_or_else(|outcome| outcome)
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
            Self::Named(p) => module.invoke(p, args),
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
    if f.generic {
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
        ..Encoding::default()
    };
    enc.sort(f.result)?;
    if f.params.len() > 64 || requires.len() + ensures.len() > 64 {
        return Err(unknown("scalar signature or clause budget exceeded"));
    }
    let mut args = Vec::new();
    let mut types = Vec::new();
    for (i, (_, ty)) in f.params.iter().enumerate() {
        let p = format!("p{i}");
        if ty.dimension().is_some() {
            args.push(float::parameter(&mut enc, &p, *ty));
            types.push(*ty);
            continue;
        }
        writeln!(enc.script, "(declare-const {p} {})", sort(*ty)?).unwrap();
        if *ty == Type::Int {
            writeln!(enc.script, "(assert {})", range(&p)).unwrap();
        }
        args.push(p);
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
    let violation = format!("(or false {})", enc.failures.join(" "));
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
        if !matches!(d.code, "R0001" | "R0002" | "V0001") {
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

pub(crate) mod compatibility;
