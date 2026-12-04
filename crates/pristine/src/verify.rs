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

    fn block(&mut self, block: &Block, mut env: Locals, path: &str) -> Check<String> {
        for stmt in &block.statements {
            #[allow(unreachable_patterns)]
            match stmt {
                Statement::Let(n, _, e) => {
                    let v = self.expr(e, &env, path)?;
                    env.insert(n.text.clone(), v);
                }
                Statement::Assert(e) => {
                    let v = self.expr(e, &env, path)?;
                    self.require(path, &v);
                }
                _ => return Err(unknown("unsupported statement")),
            }
        }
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
        let env = f
            .params
            .iter()
            .zip(args)
            .map(|((n, _), v)| (n.text.clone(), v.clone()))
            .collect();
        self.block(&f.body, env, path)
    }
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
