//! Extensional collection proofs over checked bodies. Map cells distinguish a
//! missing binding from every integer, including zero. Tuple keys use the SMT
//! product constructor (injective in both components).
use super::*;
use std::collections::HashSet;

mod witness;

pub(super) fn applies(m: &Module, f: &Function) -> bool {
    let collection = |t| {
        matches!(
            Applied::of(t, &m.applied),
            Some(Applied::Map(..) | Applied::Set(_))
        )
    };
    f.params.iter().any(|(_,t)| collection(*t) || matches!(t, Type::Nominal(id) if matches!(&m.declarations[*id].shape, Shape::Record(fs) if fs.iter().any(|(_,t)| collection(*t)))))
}

type Frame = HashMap<String, (Type, String)>;
struct Machine<'a> {
    m: &'a Module,
    enc: Encoding<'a>,
    declared: HashSet<String>,
    stack: Vec<String>,
    returns: String,
    // Consecutive labels represent explicit source literals. Replay chooses
    // fresh, collision-free strings for every other equivalence class.
    literals: Vec<String>,
}

fn app(head: &str, terms: &[String]) -> String {
    if terms.is_empty() {
        head.into()
    } else {
        format!("({head} {})", terms.join(" "))
    }
}
fn ite(c: &str, a: &str, b: &str) -> String {
    format!("(ite {c} {a} {b})")
}
fn supported_key(m: &Module, t: Type) -> bool {
    matches!(t, Type::Int | Type::String)
        || matches!(Applied::of(t,&m.applied),Some(Applied::Tuple(ts)) if ts == [Type::Int,Type::Int] || ts == [Type::Int,Type::String])
}
impl Machine<'_> {
    fn require(&mut self, path: &str, condition: &str) {
        self.enc
            .require(&format!("(and {} {path})", self.returns), condition);
    }
    fn assume(&mut self, condition: &str) -> Check<()> {
        self.returns = self.enc.guard(&self.returns, condition)?;
        Ok(())
    }
    fn sort(&mut self, t: Type) -> Check<String> {
        let (id, variants) = match t {
            Type::String => return Ok("Text".into()),
            Type::Int => return Ok("Int".into()),
            Type::Bool => return Ok("Bool".into()),
            Type::Unit => return Ok("Unit".into()),
            Type::Nominal(i) => {
                let d = &self.m.declarations[i];
                if d.resource {
                    return Err(unknown("resource or opaque contract type"));
                }
                let variants = match &d.shape {
                    Shape::Record(fs) => vec![(
                        format!("mkN{i}"),
                        fs.iter()
                            .enumerate()
                            .map(|(j, (_, t))| (format!("fieldN{i}_{j}"), *t))
                            .collect::<Vec<_>>(),
                    )],
                    Shape::Enum(vs) if vs.iter().all(|(_, fs)| fs.is_empty()) => vs
                        .iter()
                        .enumerate()
                        .map(|(j, _)| (format!("tagN{i}_{j}"), vec![]))
                        .collect(),
                    _ => return Err(unsupported("enum payload")),
                };
                (format!("N{i}"), variants)
            }
            Type::Applied(i) => match &self.m.applied[i] {
                Applied::Map(k, Type::Int) if supported_key(self.m, *k) => {
                    return Ok(format!("(Array {} Cell)", self.sort(*k)?))
                }
                Applied::Set(k) if supported_key(self.m, *k) => {
                    return Ok(format!("(Array {} Bool)", self.sort(*k)?))
                }
                Applied::Option(Type::Int) => return Ok("Cell".into()),
                Applied::Tuple(ts) if ts == &[Type::Int, Type::Int] => return Ok("Pair".into()),
                Applied::Tuple(ts) if ts == &[Type::Int, Type::String] => {
                    return Ok("TextPair".into())
                }
                Applied::Result(ok, err) => (
                    format!("R{i}"),
                    vec![
                        (format!("ok{i}"), vec![(format!("good{i}"), *ok)]),
                        (format!("err{i}"), vec![(format!("bad{i}"), *err)]),
                    ],
                ),
                _ => return Err(unsupported("collection type")),
            },
            _ => return Err(unsupported("collection scalar")),
        };
        if self.declared.insert(id.clone()) {
            let mut cases = Vec::new();
            for (ctor, fields) in variants {
                let mut args = vec![ctor];
                for (field, ty) in fields {
                    args.push(format!("({field} {})", self.sort(ty)?));
                }
                cases.push(format!("({})", args.join(" ")));
            }
            writeln!(
                self.enc.script,
                "(declare-datatypes () (({id} {})))",
                cases.join(" ")
            )
            .unwrap();
        }
        Ok(id)
    }
    fn bind(&mut self, t: Type, term: String) -> Check<String> {
        let sort = self.sort(t)?;
        let name = format!("v{}", self.enc.symbols);
        self.enc.symbols += 1;
        writeln!(self.enc.script, "(define-fun {name} () {sort} {term})").unwrap();
        Ok(name)
    }
    fn field(&self, t: Type, n: &Name) -> Check<(usize, usize, Type)> {
        if let Type::Nominal(i) = t {
            if let Shape::Record(fs) = &self.m.declarations[i].shape {
                if let Some((j, (_, ty))) =
                    fs.iter().enumerate().find(|(_, (f, _))| f.text == n.text)
                {
                    return Ok((i, j, *ty));
                }
            }
        }
        Err(unsupported("record projection"))
    }
    fn read(&self, p: &Place, env: &Frame) -> Check<(Type, String)> {
        let (mut t, mut v) = env
            .get(&p.root.text)
            .ok_or_else(|| unknown("missing place"))?
            .clone();
        for f in &p.fields {
            let (i, j, next) = self.field(t, f)?;
            v = format!("(fieldN{i}_{j} {v})");
            t = next;
        }
        Ok((t, v))
    }
    fn write(&mut self, p: &Place, v: String, env: &mut Frame) -> Check<()> {
        let (ty, root) = env
            .get(&p.root.text)
            .ok_or_else(|| unknown("missing write target"))?
            .clone();
        let term = match p.fields.as_slice() {
            [] => v,
            [f] => {
                let (i, index, _) = self.field(ty, f)?;
                let Shape::Record(fs) = &self.m.declarations[i].shape else {
                    unreachable!()
                };
                let args = (0..fs.len())
                    .map(|j| {
                        if j == index {
                            v.clone()
                        } else {
                            format!("(fieldN{i}_{j} {root})")
                        }
                    })
                    .collect::<Vec<_>>();
                app(&format!("mkN{i}"), &args)
            }
            _ => return Err(unknown("nested collection write")),
        };
        env.insert(p.root.text.clone(), (ty, self.bind(ty, term)?));
        Ok(())
    }
    fn lookup(&mut self, e: &Expr, env: &Frame, path: &str) -> Check<String> {
        match &e.kind {
            ExprKind::MapGet(base, key, _) => self.select(base, key, env, path),
            ExprKind::ExtractOption(value)
                if matches!(
                    value.ty.and_then(|t| Applied::of(t, &self.m.applied)),
                    Some(Applied::Option(Type::Int))
                ) =>
            {
                self.expr(value, env, path)
            }
            _ => Err(unsupported("collection lookup failure context")),
        }
    }
    fn select(&mut self, base: &Expr, key: &Expr, env: &Frame, path: &str) -> Check<String> {
        let m = self.expr(base, env, path)?;
        let k = self.expr(key, env, path)?;
        Ok(format!("(select {m} {k})"))
    }
    fn expr(&mut self, e: &Expr, env: &Frame, path: &str) -> Check<String> {
        self.enc.nodes += 1;
        if self.enc.nodes > 4096 {
            return Err(unknown("collection expression budget exceeded"));
        }
        let ty =
            e.ty.ok_or_else(|| unknown("unchecked collection expression"))?;
        self.sort(ty)?;
        let term = match &e.kind {
            ExprKind::Int(n) if ty == Type::Int => smt_int(*n),
            ExprKind::String(s) => {
                let id = self
                    .literals
                    .iter()
                    .position(|v| v == s)
                    .unwrap_or_else(|| {
                        self.literals.push(s.clone());
                        self.literals.len() - 1
                    });
                format!("(text {id})")
            }
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Unit => "unit".into(),
            ExprKind::Name(n) => {
                return env
                    .get(&n.text)
                    .map(|p| p.1.clone())
                    .ok_or_else(|| unknown("missing collection binding"))
            }
            ExprKind::Field(e, n) => {
                let (i, j, _) = self.field(e.ty.unwrap(), n)?;
                format!("(fieldN{i}_{j} {})", self.expr(e, env, path)?)
            }
            ExprKind::Tuple(es) => {
                let ctor = if self.sort(ty)? == "TextPair" {
                    "textPair"
                } else {
                    "pair"
                };
                app(ctor, &self.args(es, env, path)?)
            }
            ExprKind::Construct(Type::Nominal(i), None, fs, None) => {
                let mut args = Vec::new();
                for (n, x) in fs {
                    let (_, j, _) =
                        self.field(ty, n.as_ref().ok_or_else(|| unknown("unnamed field"))?)?;
                    args.push((j, self.expr(x, env, path)?));
                }
                args.sort_by_key(|(j, _)| *j);
                app(
                    &format!("mkN{i}"),
                    &args.into_iter().map(|(_, x)| x).collect::<Vec<_>>(),
                )
            }
            ExprKind::Construct(Type::Nominal(i), Some(n), fs, None) if fs.is_empty() => {
                let j = enum_tag_index(&self.m.declarations[*i], &n.text)
                    .ok_or_else(|| unknown("unknown enum tag"))?;
                format!("tagN{i}_{j}")
            }
            ExprKind::Variant(n, args) => {
                let Type::Applied(i) = ty else {
                    return Err(unknown("expected result"));
                };
                let ctor = match n.text.as_str() {
                    "Ok" => "ok",
                    "Err" => "err",
                    "None" => return Ok("absent".into()),
                    "Some" => {
                        let term = self.expr(&args[0], env, path)?;
                        return self.bind(ty, format!("(present {term})"));
                    }
                    _ => return Err(unsupported("variant")),
                };
                app(&format!("{ctor}{i}"), &self.args(args, env, path)?)
            }
            ExprKind::EmptySet => format!("((as const {}) false)", self.sort(ty)?),
            ExprKind::EmptyMap => format!("((as const {}) absent)", self.sort(ty)?),
            ExprKind::MapOptionGet(base, key, _) => self.select(base, key, env, path)?,
            ExprKind::MapContains(base, key, _) => {
                format!("((_ is present) {})", self.select(base, key, env, path)?)
            }
            ExprKind::Default(a, b) => {
                let cell = self.lookup(a, env, path)?;
                let absent = self.enc.guard(path, &format!("((_ is absent) {cell})"))?;
                ite(
                    &format!("((_ is present) {cell})"),
                    &format!("(amount {cell})"),
                    &self.expr(b, env, &absent)?,
                )
            }
            ExprKind::If(c, a, b) => {
                let c = self.expr(c, env, path)?;
                self.branch(&c, a, b, env, env, path)?
            }
            ExprKind::IfLet(n, x, a, b) => {
                let cell = self.lookup(x, env, path)?;
                let mut yes = env.clone();
                yes.insert(n.text.clone(), (Type::Int, format!("(amount {cell})")));
                self.branch(&format!("((_ is present) {cell})"), a, b, &yes, env, path)?
            }
            ExprKind::Match(scrut, arms) => {
                let scrut_ty = scrut
                    .ty
                    .ok_or_else(|| unknown("expected checked scrutinee"))?;
                let sv = self.expr(scrut, env, path)?;
                let mut remaining = path.to_owned();
                let mut cases: Vec<(Option<String>, String)> = Vec::new();
                for arm in arms {
                    let mut arm_env = env.clone();
                    let cond = if arm.variant.text == "_" {
                        None
                    } else if let Type::Nominal(i) = scrut_ty {
                        let decl = &self.m.declarations[i];
                        if unit_enum_variants(decl).is_none() {
                            return Err(unsupported("enum payload in match"));
                        }
                        let j = enum_tag_index(decl, &arm.variant.text)
                            .ok_or_else(|| unknown("unknown enum arm"))?;
                        Some(format!("(= {sv} tagN{i}_{j})"))
                    } else if let Type::Applied(i) = scrut_ty {
                        let Applied::Result(ok_ty, err_ty) = self.m.applied[i] else {
                            return Err(unsupported("match scrutinee"));
                        };
                        match arm.variant.text.as_str() {
                            "Ok" => {
                                if let Some(b) = arm.bindings.first() {
                                    if b.text != "_" {
                                        arm_env.insert(
                                            b.text.clone(),
                                            (ok_ty, format!("(good{i} {sv})")),
                                        );
                                    }
                                }
                                Some(format!("((_ is ok{i}) {sv})"))
                            }
                            "Err" => {
                                if let Some(b) = arm.bindings.first() {
                                    if b.text != "_" {
                                        arm_env.insert(
                                            b.text.clone(),
                                            (err_ty, format!("(bad{i} {sv})")),
                                        );
                                    }
                                }
                                Some(format!("((_ is err{i}) {sv})"))
                            }
                            _ => return Err(unknown("unknown result arm")),
                        }
                    } else {
                        return Err(unsupported("match scrutinee"));
                    };
                    let arm_path = match &cond {
                        Some(c) => {
                            let p = self.enc.guard(&remaining, c)?;
                            remaining = self.enc.guard(&remaining, &format!("(not {c})"))?;
                            p
                        }
                        None => remaining.clone(),
                    };
                    let arm_val = self.pure_block(
                        &arm.body,
                        &mut arm_env,
                        &arm_path,
                        "statement in collection match arm",
                        "expected collection match arm result",
                    )?;
                    cases.push((cond, arm_val));
                    if arm.variant.text == "_" {
                        break;
                    }
                }
                let Some((_, last_val)) = cases.pop() else {
                    return Err(unknown("empty match"));
                };
                let mut acc = last_val;
                for (cond, val) in cases.into_iter().rev() {
                    if let Some(c) = cond {
                        acc = ite(&c, &val, &acc);
                    }
                }
                acc
            }
            ExprKind::Method(base, n, args)
                if matches!(
                    Applied::of(base.ty.unwrap(), &self.m.applied),
                    Some(Applied::Set(_))
                ) =>
            {
                let [key] = args.as_slice() else {
                    return Err(unsupported("set operation"));
                };
                let s = self.expr(base, env, path)?;
                let k = self.expr(key, env, path)?;
                match n.text.as_str() {
                    "contains" => format!("(select {s} {k})"),
                    "insert" => format!("(store {s} {k} true)"),
                    "remove" => format!("(store {s} {k} false)"),
                    _ => return Err(unsupported("set operation")),
                }
            }
            ExprKind::Not(x) => format!("(not {})", self.expr(x, env, path)?),
            ExprKind::Neg(x) if ty == Type::Int => format!("(- {})", self.expr(x, env, path)?),
            ExprKind::Bin(op, a, b) => {
                let x = self.expr(a, env, path)?;
                let rhs = match op {
                    Op::And => self.enc.guard(path, &x)?,
                    Op::Or => self.enc.guard(path, &format!("(not {x})"))?,
                    _ => path.into(),
                };
                let y = self.expr(b, env, &rhs)?;
                let smt = (!matches!(op, Op::Mul))
                    .then(|| smt_binop(*op))
                    .flatten()
                    .ok_or_else(|| unsupported("collection operator"))?;
                let v = format!("({smt} {x} {y})");
                if matches!(op, Op::Add | Op::Sub) {
                    self.require(path, &range(&v));
                }
                v
            }
            ExprKind::Call(n, args)
                if !args.iter().any(|a| matches!(a.kind, ExprKind::Inout(_))) =>
            {
                self.call(n, args, &mut env.clone(), path)?
            }
            _ => {
                return Err(unsupported(format!(
                    "collection expression at byte {}",
                    e.span.start
                )))
            }
        };
        self.bind(ty, term)
    }
    fn args(&mut self, es: &[Expr], env: &Frame, path: &str) -> Check<Vec<String>> {
        es.iter().map(|e| self.expr(e, env, path)).collect()
    }
    fn pure_block(
        &mut self,
        block: &Block,
        env: &mut Frame,
        path: &str,
        stmt_err: &str,
        val_err: &str,
    ) -> Check<String> {
        for s in &block.statements {
            match s {
                Statement::Let(n, _, e) => {
                    let v = self.expr(e, env, path)?;
                    env.insert(n.text.clone(), (e.ty.unwrap(), v));
                }
                Statement::Assert(e) => {
                    let v = self.expr(e, env, path)?;
                    self.require(path, &v);
                }
                _ => return Err(unsupported(stmt_err)),
            }
        }
        self.expr(
            block.value.as_ref().ok_or_else(|| unknown(val_err))?,
            env,
            path,
        )
    }
    fn branch(
        &mut self,
        c: &str,
        a: &Block,
        b: &Block,
        yes: &Frame,
        no: &Frame,
        path: &str,
    ) -> Check<String> {
        let p = self.enc.guard(path, c)?;
        let q = self.enc.guard(path, &format!("(not {c})"))?;
        // These expression branches cannot mutate an enclosing place.
        let mut yes_env = yes.clone();
        let v_yes = self.pure_block(
            a,
            &mut yes_env,
            &p,
            "statement in collection expression branch",
            "expected branch value",
        )?;
        let mut no_env = no.clone();
        let v_no = self.pure_block(
            b,
            &mut no_env,
            &q,
            "statement in collection expression branch",
            "expected branch value",
        )?;
        Ok(ite(c, &v_yes, &v_no))
    }

    // At a statement or return boundary the whole frame is available to
    // the caller. Expression subtrees continue to reject outer writes.
    fn update_arm(&mut self, b: &Block, frame: &mut Frame, path: &str) -> Check<String> {
        for stmt in &b.statements {
            match stmt {
                Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                    let value = self.expr(e, frame, path)?;
                    frame.insert(n.text.clone(), (e.ty.unwrap(), value));
                }
                Statement::Assert(e) => {
                    let check = self.expr(e, frame, path)?;
                    self.require(path, &check);
                }
                Statement::Assign(place, value) => {
                    let term = self.expr(value, frame, path)?;
                    self.write(place, term, frame)?;
                }
                Statement::MapSet(place, key, value, _) => {
                    self.map_set(place, key, value, frame, path)?;
                }
                Statement::Discard(e) if matches!(e.kind, ExprKind::Unit) => {}
                _ => return Err(unsupported("statement in guarded collection update")),
            }
        }
        match b.value.as_deref() {
            Some(e) => self.expr(e, frame, path),
            None => Ok("unit".into()),
        }
    }

    fn guarded(
        &mut self,
        cond: &Expr,
        yes: &Block,
        no: &Block,
        env: &mut Frame,
        path: &str,
    ) -> Check<String> {
        let c = self.expr(cond, env, path)?;
        let p = self.enc.guard(path, &c)?;
        let q = self.enc.guard(path, &format!("(not {c})"))?;
        let mut a = env.clone();
        let mut b = env.clone();
        let x = self.update_arm(yes, &mut a, &p)?;
        let y = self.update_arm(no, &mut b, &q)?;
        let mut names = env.keys().collect::<Vec<_>>();
        names.sort_unstable();
        let mut changes = Vec::new();
        for name in names {
            let (ty, v) = &a[name];
            let (_, w) = &b[name];
            if v != &env[name].1 || w != &env[name].1 {
                changes.push((name.clone(), (*ty, self.bind(*ty, ite(&c, v, w))?)));
            }
        }
        env.extend(changes);
        Ok(ite(&c, &x, &y))
    }
    fn call(&mut self, n: &Name, args: &[Expr], env: &mut Frame, path: &str) -> Check<String> {
        let f = self
            .m
            .functions
            .iter()
            .find(|f| f.name.text == n.text)
            .ok_or_else(|| unknown("missing callee"))?;
        if self.stack.contains(&n.text) || self.stack.len() > 16 {
            return Err(unknown("recursive or deep collection call"));
        }
        let mut frame = Frame::new();
        let mut loans = Vec::new();
        for ((param, t), arg) in f.params.iter().zip(args) {
            let v = if let ExprKind::Inout(p) = &arg.kind {
                loans.push((param.text.clone(), p));
                self.read(p, env)?.1
            } else {
                self.expr(arg, env, path)?
            };
            frame.insert(param.text.clone(), (*t, v));
        }
        self.stack.push(n.text.clone());
        self.capture(f, &mut frame)?;
        for pre in &f.requires {
            let term = self.expr(pre, &frame, path)?;
            self.require(path, &term);
        }
        let result = if f.checked_return && !f.checked_entry {
            if self.stack.len() != 2
                || !self
                    .stack
                    .first()
                    .and_then(|n| self.m.functions.iter().find(|f| &f.name.text == n))
                    .is_some_and(|f| {
                        f.checked_entry && accounts::body_calls(f).any(|s| s == n.text)
                    })
                || !accounts::boundary(f)
            {
                return Err(unsupported("checked return assumption"));
            }
            for (name, _) in &loans {
                let ty = frame[name].0;
                let v = self.fresh(ty)?;
                frame.insert(name.clone(), (ty, v));
            }
            let v = self.fresh(f.result)?;
            frame.insert("result".into(), (f.result, v.clone()));
            for post in &f.ensures {
                let previous = self.enc.failures.len();
                let check = self.expr(post, &frame, path)?;
                for failure in self.enc.failures.split_off(previous) {
                    self.assume(&format!("(not {failure})"))?;
                }
                self.assume(&format!("(=> {path} {check})"))?;
            }
            v
        } else {
            self.body(f, &mut frame, path)?
        };
        self.stack.pop();
        for (name, p) in loans {
            self.write(p, frame[&name].1.clone(), env)?;
        }
        Ok(result)
    }
    fn capture(&self, f: &Function, env: &mut Frame) -> Check<()> {
        for (i, p) in f.snapshots.iter().enumerate() {
            let v = self.read(p, env)?;
            env.insert(format!("$old{i}"), v);
        }
        Ok(())
    }
    fn fresh(&mut self, t: Type) -> Check<String> {
        let sort = self.sort(t)?;
        let v = format!("input{}", self.enc.symbols);
        self.enc.symbols += 1;
        writeln!(self.enc.script, "(declare-const {v} {sort})").unwrap();
        // A checked return replaces each loan and the result with an
        // independent typed value, just like a fresh entry parameter.
        self.typed_input(t, &v)?;
        Ok(v)
    }
    fn body(&mut self, f: &Function, env: &mut Frame, entry: &str) -> Check<String> {
        if f.type_params > 0 || !f.effects.invocation.is_empty() {
            return Err(unsupported("effectful or generic collection body"));
        }
        let mut path = entry.to_owned();
        let mut exits = Vec::new();
        for s in &f.body.statements {
            match s {
                Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                    let v = if let ExprKind::Try(x) = &e.kind {
                        let Type::Applied(i) = x.ty.unwrap() else {
                            return Err(unknown("expected Result"));
                        };
                        let Type::Applied(j) = f.result else {
                            return Err(unknown("expected Result return"));
                        };
                        let term = self.expr(x, env, &path)?;
                        let ok = format!("((_ is ok{i}) {term})");
                        exits.push((
                            format!("(not {ok})"),
                            env.clone(),
                            format!("(err{j} (bad{i} {term}))"),
                        ));
                        path = self.enc.guard(&path, &ok)?;
                        format!("(good{i} {term})")
                    } else {
                        self.statement_value(e, env, &path)?
                    };
                    env.insert(n.text.clone(), (e.ty.unwrap(), v));
                }
                Statement::Assign(p, e) => {
                    let v = self.statement_value(e, env, &path)?;
                    self.write(p, v, env)?;
                }
                Statement::MapSet(p, k, v, _) => self.map_set(p, k, v, env, &path)?,
                Statement::If(None, cond, yes, no) => {
                    self.guarded(cond, yes, no, env, &path)?;
                }
                Statement::Discard(e) => {
                    self.statement_value(e, env, &path)?;
                }
                Statement::Assert(e) => {
                    let v = self.expr(e, env, &path)?;
                    self.require(&path, &v);
                }
                _ => return Err(unsupported("collection body statement")),
            }
        }
        let mut result = match f.body.value.as_deref() {
            Some(Expr {
                kind: ExprKind::If(cond, yes, no),
                ..
            }) => {
                let term = self.guarded(cond, yes, no, env, &path)?;
                self.bind(f.result, term)?
            }
            Some(e) => self.statement_value(e, env, &path)?,
            None if f.result == Type::Unit => "unit".into(),
            None => return Err(unknown("missing return")),
        };
        for (cond, frame, value) in exits.into_iter().rev() {
            result = self.bind(f.result, ite(&cond, &value, &result))?;
            for ((p, t), loan) in f.params.iter().zip(&f.inout) {
                if *loan {
                    let term = self.bind(*t, ite(&cond, &frame[&p.text].1, &env[&p.text].1))?;
                    env.insert(p.text.clone(), (*t, term));
                }
            }
        }
        Ok(result)
    }
    fn map_set(&mut self, p: &Place, k: &Expr, v: &Expr, env: &mut Frame, path: &str) -> Check<()> {
        let m = self.read(p, env)?.1;
        let key = self.expr(k, env, path)?;
        let value = self.expr(v, env, path)?;
        self.write(p, format!("(store {m} {key} (present {value}))"), env)
    }
    fn statement_value(&mut self, e: &Expr, env: &mut Frame, path: &str) -> Check<String> {
        if let ExprKind::Block(b) = &e.kind {
            if let (
                [Statement::MapSet(p, k, v, _)],
                Some(Expr {
                    kind: ExprKind::Unit,
                    ..
                }),
            ) = (&b.statements[..], b.value.as_deref())
            {
                self.map_set(p, k, v, env, path)?;
                return Ok("unit".into());
            }
            Err(unsupported("collection block"))
        } else if let ExprKind::Call(n, args) = &e.kind {
            self.call(n, args, env, path)
        } else {
            self.expr(e, env, path)
        }
    }
}

impl Machine<'_> {
    fn typed_input(&mut self, ty: Type, v: &str) -> Check<()> {
        self.enc.nodes += 1;
        if self.enc.nodes > 4096 || v.len() > 2048 {
            return Err(unknown("collection input budget exceeded"));
        }

        match ty {
            Type::Int => writeln!(self.enc.script, "(assert {})", range(v)).unwrap(),
            Type::Bool | Type::Unit | Type::String => (),
            Type::Nominal(i) => {
                let Shape::Record(fields) = &self.m.declarations[i].shape else {
                    return Err(unsupported("input enum"));
                };
                for (j, (_, t)) in fields.iter().enumerate() {
                    self.typed_input(*t, &format!("(fieldN{i}_{j} {v})"))?;
                }
            }
            Type::Applied(i) => match self.m.applied[i] {
                Applied::Tuple(ref ts) if ts == &[Type::Int, Type::Int] => {
                    self.typed_input(Type::Int, &format!("(first {v})"))?;
                    self.typed_input(Type::Int, &format!("(second {v})"))?;
                }
                Applied::Tuple(ref ts) if ts == &[Type::Int, Type::String] => {
                    self.typed_input(Type::Int, &format!("(user {v})"))?;
                }
                Applied::Map(k, Type::Int) => {
                    let sort = self.sort(k)?;
                    let cell = format!("(select {v} key)");
                    writeln!(
                        self.enc.script,
                        "(assert (forall ((key {sort})) (=> ((_ is present) {cell}) {})))",
                        range(&format!("(amount {cell})"))
                    )
                    .unwrap();
                }
                Applied::Set(_) => (),
                _ => return Err(unsupported("input collection")),
            },
            _ => return Err(unsupported("input scalar")),
        }
        Ok(())
    }
}

pub(super) fn prove(m: &Module, f: &Function) -> Check<Outcome> {
    let mut machine = Machine {
        m,
        enc: Encoding::default(),
        declared: HashSet::new(),
        stack: vec![f.name.text.clone()],
        returns: "true".into(),
        literals: Vec::new(),
    };
    // Text is opaque here: equality and membership are its only supported operations.
    // Distinct integer labels give replayable representatives for text equivalence classes.
    machine.enc.script.push_str(concat!(
        "(declare-datatypes () ((Unit unit)))\n",
        "(declare-datatypes () ((Text (text (textId Int)))))\n",
        "(declare-datatypes () ((TextPair (textPair (user Int) (id Text)))))\n",
        "(declare-datatypes () ((Cell absent (present (amount Int))) (Pair (pair (first Int) (second Int)))))\n",
    ));
    let mut env = Frame::new();
    let mut inputs = Vec::new();
    for (p, t) in &f.params {
        let v = machine.fresh(*t)?;
        env.insert(p.text.clone(), (*t, v.clone()));
        inputs.push((*t, v));
    }
    machine.capture(f, &mut env)?;
    let mut path = "true".to_owned();
    for pre in &f.requires {
        let term = machine.expr(pre, &env, &path)?;
        path = machine.enc.guard(&path, &term)?;
    }
    if !solver::sat(&machine.enc.script, &path)? {
        return Err(unknown("unsatisfiable collection preconditions"));
    }
    let result = machine.body(f, &mut env, &path)?;
    env.insert("result".into(), (f.result, result));
    for clause in &f.ensures {
        let term = machine.expr(clause, &env, &path)?;
        machine.require(&path, &term);
    }
    let violation = machine.enc.violation();
    if !solver::sat(&machine.enc.script, &violation)? {
        if !solver::sat(
            &machine.enc.script,
            &format!("(and {path} {})", machine.returns),
        )? {
            return Err(unknown("unsatisfiable return assumptions"));
        }
        return Ok(Outcome::Proved);
    }
    // A finite-support *additional* query is only for materializing a witness.
    // Failure to obtain a replayable model can never establish a proof.
    witness::counterexample(&mut machine, f, inputs, &violation)
}
