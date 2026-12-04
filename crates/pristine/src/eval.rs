use super::*;
use std::collections::HashMap;
use std::fmt;
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Aggregate(Arc<Aggregate>),
    Int(i64),
    Number(f64),
    U32(u32),
    I32(i32),
    Bool(bool),
}
#[derive(Debug)]
pub struct Aggregate {
    module: Arc<()>,
    name: String,
    ty: Type,
    tag: Option<String>,
    fields: Vec<(String, Value)>,
}
impl PartialEq for Aggregate {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.module, &other.module)
            && self.ty == other.ty
            && self.tag == other.tag
            && self.fields == other.fields
    }
}
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(v) => v.fmt(f),
            Self::Number(v) => v.fmt(f),
            Self::U32(v) => v.fmt(f),
            Self::I32(v) => v.fmt(f),
            Self::Bool(v) => v.fmt(f),
            Self::Aggregate(v) => {
                if let Some(tag) = &v.tag {
                    write!(f, "{}.{}", v.name, tag)?;
                    if !v.fields.is_empty() {
                        write!(
                            f,
                            "({})",
                            v.fields
                                .iter()
                                .map(|(_, x)| x.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )?;
                    }
                    Ok(())
                } else {
                    write!(
                        f,
                        "{} {{ {} }}",
                        v.name,
                        v.fields
                            .iter()
                            .map(|(n, x)| format!("{n}: {x}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
        }
    }
}
impl Value {
    pub(super) fn luau_literal(&self) -> String {
        match self {
            Self::Number(n) => format!("{n:e}"),
            Self::Aggregate(v) => {
                let mut fields = Vec::new();
                if let Some(tag) = &v.tag {
                    fields.push(format!("tag = '{tag}'"));
                }
                let prefix = if v.tag.is_some() { "p_" } else { "f_" };
                for (n, x) in &v.fields {
                    fields.push(format!("{prefix}{n} = {}", x.luau_literal()));
                }
                let Type::Nominal(id) = v.ty else {
                    unreachable!()
                };
                format!("seal({id}, {{{}}})", fields.join(", "))
            }
            _ => self.to_string(),
        }
    }
    pub fn parse(arg: &str) -> Option<Self> {
        match arg {
            "true" => Some(Self::Bool(true)),
            "false" => Some(Self::Bool(false)),
            _ => arg
                .parse::<i64>()
                .ok()
                .filter(|v| (-MAX_INT..=MAX_INT).contains(v))
                .map(Self::Int),
        }
    }
    fn as_number(self) -> f64 {
        match self {
            Self::Int(n) => n as f64,
            Self::Number(n) => n,
            Self::U32(n) => n.into(),
            Self::I32(n) => n.into(),
            Self::Bool(_) | Self::Aggregate(_) => unreachable!(),
        }
    }

    fn valid(&self, ty: Type, module: &Arc<()>) -> bool {
        match (self, ty) {
            (Self::Aggregate(v), Type::Nominal(_)) => v.ty == ty && Arc::ptr_eq(module, &v.module),
            (Self::Int(n), Type::Int) => (-MAX_INT..=MAX_INT).contains(n),
            (Self::Number(n), Type::Number) => n.is_finite(),
            (Self::Bool(_), Type::Bool) | (Self::I32(_), Type::I32) | (Self::U32(_), Type::U32) => {
                true
            }
            _ => false,
        }
    }

    fn parse_typed(arg: &str, ty: Type) -> Option<Self> {
        if ty == Type::Number {
            return arg.parse().ok().and_then(numeric::finite).map(Self::Number);
        }
        if ty == Type::Bool {
            return arg.parse().ok().map(Self::Bool);
        }
        let digits = arg.strip_prefix('-').unwrap_or(arg);
        let value: i64 = if let Some(hex) = digits.strip_prefix("0x") {
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let magnitude = i64::from_str_radix(hex, 16).ok()?;
            if arg.starts_with('-') {
                -magnitude
            } else {
                magnitude
            }
        } else {
            arg.parse().ok()?
        };
        match ty {
            Type::Int if (-MAX_INT..=MAX_INT).contains(&value) => Some(Self::Int(value)),
            Type::I32 => i32::try_from(value).ok().map(Self::I32),
            Type::U32 => u32::try_from(value).ok().map(Self::U32),
            _ => None,
        }
    }

    fn arithmetic(self, op: Op, rhs: Value, span: Span) -> Result<Value> {
        use numeric::*;
        use Value::*;
        let is_int = matches!(self, Int(_));
        let result = match (self, rhs) {
            (a, b) if matches!(op, Op::Div) => number_div(a.as_number(), b.as_number()).map(Number),
            (Int(a), Int(b)) => match op {
                Op::Add => int_add(a, b),
                Op::Sub => int_sub(a, b),
                Op::Mul => int_mul(a, b),
                _ => unreachable!(),
            }
            .map(Int),
            (Number(a), Number(b)) => match op {
                Op::Add => number_add(a, b),
                Op::Sub => number_sub(a, b),
                Op::Mul => number_mul(a, b),
                _ => unreachable!(),
            }
            .map(Number),
            (U32(a), U32(b)) => Some(U32(match op {
                Op::Add => u32_add(a, b),
                Op::Sub => u32_sub(a, b),
                Op::Mul => u32_mul(a, b),
                _ => unreachable!(),
            })),
            (I32(a), I32(b)) => Some(I32(match op {
                Op::Add => i32_add(a, b),
                Op::Sub => i32_sub(a, b),
                Op::Mul => i32_mul(a, b),
                _ => unreachable!(),
            })),
            _ => unreachable!(),
        };
        result.ok_or_else(|| {
            error(
                "R0001",
                span,
                if is_int && !matches!(op, Op::Div) {
                    "integer overflow"
                } else {
                    "non-finite numeric result"
                },
            )
        })
    }
}
type Env = HashMap<String, Value>;
impl Module {
    pub fn test_count(&self) -> usize {
        self.tests.len()
    }
    pub fn run_tests(&self) -> Result<()> {
        for t in &self.tests {
            self.eval_block(&t.body, Env::new()).map_err(|mut d| {
                d.message = format!("test {:?}: {}", t.name.text, d.message);
                d.at(&t.source)
            })?;
        }
        Ok(())
    }
    fn function(&self, name: &str, arity: usize) -> Result<&Function> {
        let f = self
            .functions
            .iter()
            .find(|f| f.name.text == name && (!self.project || f.public))
            .ok_or_else(|| {
                error(
                    "E0301",
                    Span { start: 0, end: 0 },
                    format!("unknown entry function '{name}'"),
                )
            })?;
        if f.params.len() != arity {
            return Err(error(
                "E0301",
                f.name.span,
                format!("expected {} arguments", f.params.len()),
            )
            .at(&f.source));
        }
        Ok(f)
    }
    pub fn parse_args(&self, name: &str, args: &[String]) -> Result<Vec<Value>> {
        let f = self.function(name, args.len())?;
        f.params
            .iter()
            .zip(args)
            .map(|((p, ty), text)| {
                Value::parse_typed(text, *ty).ok_or_else(|| {
                    error("E0301", p.span, format!("invalid {ty:?} argument {text:?}"))
                        .at(&f.source)
                })
            })
            .collect()
    }
    fn entry(&self, name: &str, args: &[Value]) -> Result<&Function> {
        let f = self.function(name, args.len())?;
        for ((p, ty), v) in f.params.iter().zip(args) {
            if !v.valid(*ty, &self.identity) {
                return Err(error(
                    "E0301",
                    p.span,
                    format!("argument '{}' requires {ty:?}", p.text),
                )
                .at(&f.source));
            }
        }
        Ok(f)
    }
    pub fn run(&self, name: &str, args: &[Value]) -> Result<Value> {
        self.invoke(self.entry(name, args)?, args)
    }
    pub(super) fn invoke(&self, f: &Function, args: &[Value]) -> Result<Value> {
        let env = f
            .params
            .iter()
            .zip(args)
            .map(|((n, _), v)| (n.text.clone(), v.clone()))
            .collect();
        if f.checked_entry {
            for clause in &f.requires {
                if self.eval(clause, &env).map_err(|d| d.at(&f.source))? != Value::Bool(true) {
                    return Err(error("R0003", clause.span, "precondition false").at(&f.source));
                }
            }
        }
        Ok(self
            .eval_block(&f.body, env)
            .map_err(|d| d.at(&f.source))?
            .unwrap())
    }
    fn eval_block(&self, b: &Block, mut env: Env) -> Result<Option<Value>> {
        for stmt in &b.statements {
            match stmt {
                Statement::Let(n, _, e) => {
                    let v = self.eval(e, &env)?;
                    env.insert(n.text.clone(), v);
                }
                Statement::Assert(e) => {
                    if self.eval(e, &env)? == Value::Bool(false) {
                        return Err(error("R0002", e.span, "assertion failed"));
                    }
                }
            }
        }
        b.value.as_ref().map(|e| self.eval(e, &env)).transpose()
    }
    pub(super) fn eval(&self, e: &Expr, env: &Env) -> Result<Value> {
        use Value::{Bool, Int};
        Ok(match &e.kind {
            ExprKind::Int(n) => match e.ty.unwrap() {
                Type::Int => Int(*n),
                Type::Number => Value::Number(*n as f64),
                Type::U32 => Value::U32(*n as u32),
                Type::I32 => Value::I32(*n as i32),
                Type::Bool | Type::Nominal(_) => unreachable!(),
            },
            ExprKind::Construct(t, v, args, base) => Value::Aggregate(Arc::new(Aggregate {
                module: self.identity.clone(),
                name: if let Type::Nominal(id) = t {
                    self.declarations[*id].name.text.clone()
                } else {
                    unreachable!()
                },
                ty: *t,
                tag: v.as_ref().map(|n| n.text.clone()),
                fields: {
                    let mut fields = args
                        .iter()
                        .enumerate()
                        .map(|(i, (n, e))| {
                            Ok((
                                n.as_ref()
                                    .map(|n| n.text.clone())
                                    .unwrap_or_else(|| i.to_string()),
                                self.eval(e, env)?,
                            ))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    if let Some(b) = base {
                        let Value::Aggregate(prior) = self.eval(b, env)? else {
                            unreachable!()
                        };
                        for f in &prior.fields {
                            if !fields.iter().any(|(name, _)| name == &f.0) {
                                fields.push(f.clone());
                            }
                        }
                    }
                    if v.is_none() {
                        fields.sort_by(|a, b| a.0.cmp(&b.0));
                    }
                    fields
                },
            })),
            ExprKind::Field(base, n) => {
                let Value::Aggregate(v) = self.eval(base, env)? else {
                    unreachable!()
                };
                v.fields.iter().find(|f| f.0 == n.text).unwrap().1.clone()
            }
            ExprKind::Match(value, arms) => {
                let Value::Aggregate(v) = self.eval(value, env)? else {
                    unreachable!()
                };
                let arm = arms
                    .iter()
                    .find(|a| Some(&a.variant.text) == v.tag.as_ref())
                    .unwrap();
                let mut scope = env.clone();
                for (n, (_, val)) in arm.bindings.iter().zip(&v.fields) {
                    scope.insert(n.text.clone(), val.clone());
                }
                self.eval_block(&arm.body, scope)?.unwrap()
            }
            ExprKind::Number(n) => Value::Number(*n),
            ExprKind::Bool(b) => Bool(*b),
            ExprKind::Name(n) => env[&n.text].clone(),
            ExprKind::Call(n, args) => {
                let values = args
                    .iter()
                    .map(|a| self.eval(a, env))
                    .collect::<Result<Vec<_>>>()?;
                let f = self
                    .functions
                    .iter()
                    .find(|f| f.name.text == n.text)
                    .unwrap();
                self.invoke(f, &values)?
            }
            ExprKind::If(c, a, b) => self
                .eval_block(
                    if self.eval(c, env)? == Bool(true) {
                        a
                    } else {
                        b
                    },
                    env.clone(),
                )?
                .unwrap(),
            ExprKind::Neg(a) => match self.eval(a, env)? {
                Int(n) => Int(-n),
                Value::Number(n) => Value::Number(-n),
                Value::U32(n) => Value::U32(numeric::u32_sub(0, n)),
                Value::I32(n) => Value::I32(numeric::i32_sub(0, n)),
                Bool(_) | Value::Aggregate(_) => unreachable!(),
            },
            ExprKind::Not(a) => Bool(self.eval(a, env)? == Bool(false)),
            ExprKind::Bin(op, a, b) => {
                let x = self.eval(a, env)?;
                if matches!(op, Op::And) && x == Bool(false)
                    || matches!(op, Op::Or) && x == Bool(true)
                {
                    return Ok(x);
                }
                let y = self.eval(b, env)?;
                match op {
                    Op::And | Op::Or => y,
                    Op::Eq => Bool(x == y),
                    Op::Ne => Bool(x != y),
                    Op::Lt => Bool(x.as_number() < y.as_number()),
                    Op::Le => Bool(x.as_number() <= y.as_number()),
                    Op::Gt => Bool(x.as_number() > y.as_number()),
                    Op::Ge => Bool(x.as_number() >= y.as_number()),
                    Op::Add | Op::Sub | Op::Mul | Op::Div => x.arithmetic(*op, y, e.span)?,
                }
            }
        })
    }
    pub(super) fn check_entry(&self, name: &str, args: &[Value]) -> Result<()> {
        self.entry(name, args).map(|_| ())
    }
}
