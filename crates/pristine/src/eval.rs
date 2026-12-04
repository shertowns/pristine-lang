use super::*;
use std::collections::HashMap;
use std::fmt;
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Array(Vec<Value>),
    Map(Arc<maps::MapValue>),
    Aggregate(Arc<Aggregate>),
    Int(i64),
    Number(f64),
    U32(u32),
    I32(i32),
    Bool(bool),
    String(String),
}
#[derive(Debug, Clone)]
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
            Self::Map(v) => write!(f, "Map(len = {})", v.entries.len()),
            Self::Array(v) => write!(
                f,
                "[{}]",
                v.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Int(v) => v.fmt(f),
            Self::Number(v) => v.fmt(f),
            Self::U32(v) => v.fmt(f),
            Self::I32(v) => v.fmt(f),
            Self::Bool(v) => v.fmt(f),
            Self::String(v) => v.fmt(f),
            Self::Aggregate(v) => {
                if v.name == "tuple" && matches!(v.ty, Type::Applied(_)) {
                    return write!(
                        f,
                        "({})",
                        v.fields
                            .iter()
                            .map(|(_, x)| x.to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                if let Some(tag) = &v.tag {
                    if !v.name.is_empty() {
                        write!(f, "{}.", v.name)?;
                    }
                    write!(f, "{tag}")?;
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
    pub(super) fn luau_literal(&self, types: &[Applied]) -> String {
        match self {
            Self::Map(v) => {
                let Type::Applied(id) = v.ty else {
                    unreachable!()
                };
                let mut code = format!("map_new(-{})", id + 1);
                for (key, value) in &v.entries {
                    code = format!(
                        "map_set({code}, {{{}}}, {})",
                        key.iter().map(|k| k.luau()).collect::<Vec<_>>().join(", "),
                        value.luau_literal(types)
                    );
                }
                code
            }
            Self::Array(items) => format!(
                "{{{}}}",
                items
                    .iter()
                    .map(|x| x.luau_literal(types))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::String(s) => strings::luau_literal(s),
            Self::Number(n) => format!("{n:e}"),
            Self::Aggregate(v) => {
                if let Type::Applied(id) = v.ty {
                    if matches!(types[id], Applied::Tuple(_)) {
                        let fields = v
                            .fields
                            .iter()
                            .map(|(i, x)| format!("f_{i} = {}", x.luau_literal(types)))
                            .collect::<Vec<_>>()
                            .join(", ");
                        return format!("seal(-{}, {{{fields}}})", id + 1);
                    }
                    let tag = v.tag.as_deref().unwrap();
                    if tag == "None" {
                        return "nil".into();
                    }
                    let payload = v.fields[0].1.luau_literal(types);
                    if tag == "Some" {
                        return if types[id].boxed(types) {
                            format!("seal(-{}, {{p_0 = {payload}}})", id + 1)
                        } else {
                            payload
                        };
                    }
                    return format!(
                        "seal(-{}, {{tag = '{tag}', p_0 = {payload}}} :: G_{id})",
                        id + 1
                    );
                }
                let mut fields = Vec::new();
                if let Some(tag) = &v.tag {
                    fields.push(format!("tag = '{tag}'"));
                }
                let prefix = if v.tag.is_some() { "p_" } else { "f_" };
                for (n, x) in &v.fields {
                    fields.push(format!("{prefix}{n} = {}", x.luau_literal(types)));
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
            _ if arg.starts_with('"') => Self::parse_typed(arg, Type::String),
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
            Self::String(_)
            | Self::Array(_)
            | Self::Bool(_)
            | Self::Aggregate(_)
            | Self::Map(_) => unreachable!(),
        }
    }

    fn valid(&self, ty: Type, module: &Module) -> bool {
        match (self, ty) {
            (Self::Array(items), Type::Applied(id)) => {
                matches!(module.applied[id],Applied::Array(t) if items.iter().all(|v|v.valid(t,module)))
            }
            (Self::Map(v), _) => v.ty == ty && Arc::ptr_eq(&v.module, &module.identity),
            (Self::Aggregate(v), Type::Nominal(_) | Type::Applied(_)) => {
                v.ty == ty && Arc::ptr_eq(&module.identity, &v.module)
            }
            (Self::Int(n), Type::Int) => (-MAX_INT..=MAX_INT).contains(n),
            (Self::Number(n), Type::Number) => n.is_finite(),
            (Self::String(_), Type::String)
            | (Self::Bool(_), Type::Bool)
            | (Self::I32(_), Type::I32)
            | (Self::U32(_), Type::U32) => true,
            _ => false,
        }
    }

    fn parse_typed(arg: &str, ty: Type) -> Option<Self> {
        if ty == Type::String {
            if !arg.starts_with('"') {
                return None;
            }
            let (s, end) = strings::literal(arg, 0).ok()?;
            return (end == arg.len()).then_some(Self::String(s));
        }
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
// Block scopes share existing places. New bindings remain local to the clone.
#[derive(Clone, Default)]
struct Env(HashMap<String, Slot>);

#[derive(Clone)]
struct Slot {
    root: std::rc::Rc<std::cell::RefCell<Value>>,
    fields: Vec<String>,
}
impl Slot {
    fn new(value: Value) -> Self {
        Self {
            root: std::rc::Rc::new(std::cell::RefCell::new(value)),
            fields: Vec::new(),
        }
    }
    fn read(&self) -> Value {
        let root = self.root.borrow();
        let mut current = &*root;
        for name in &self.fields {
            let Value::Aggregate(v) = current else {
                unreachable!()
            };
            current = &v.fields.iter().find(|f| f.0 == *name).unwrap().1;
        }
        current.clone()
    }
    fn write(&self, value: Value) {
        let mut root = self.root.borrow_mut();
        let mut current = &mut *root;
        for name in &self.fields {
            let Value::Aggregate(v) = current else {
                unreachable!()
            };
            current = &mut Arc::make_mut(v)
                .fields
                .iter_mut()
                .find(|f| f.0 == *name)
                .unwrap()
                .1;
        }
        *current = value;
    }
}
impl Env {
    fn slot(&self, place: &Place) -> Slot {
        let mut slot = self.0[&place.root.text].clone();
        slot.fields
            .extend(place.fields.iter().map(|n| n.text.clone()));
        slot
    }
    fn insert(&mut self, name: String, value: Value) {
        self.0.insert(name, Slot::new(value));
    }
}
impl FromIterator<(String, Value)> for Env {
    fn from_iter<I: IntoIterator<Item = (String, Value)>>(iter: I) -> Self {
        let mut env = Self::default();
        for (name, value) in iter {
            env.insert(name, value);
        }
        env
    }
}
enum Exit {
    Failure(Diagnostic),
    Diagnostic(Diagnostic),
    Propagate(Value),
}
impl From<Diagnostic> for Exit {
    fn from(d: Diagnostic) -> Self {
        Self::Diagnostic(d)
    }
}
impl Exit {
    fn diagnostic(self) -> Diagnostic {
        match self {
            Self::Diagnostic(d) | Self::Failure(d) => d,
            Self::Propagate(_) => unreachable!("checked try outside function"),
        }
    }
}
type Eval<T> = std::result::Result<T, Exit>;

impl Module {
    fn variant_value(&self, ty: Type, tag: &str, payload: Option<Value>) -> Value {
        Value::Aggregate(Arc::new(Aggregate {
            module: self.identity.clone(),
            name: String::new(),
            ty,
            tag: Some(tag.into()),
            fields: payload.map(|v| ("0".into(), v)).into_iter().collect(),
        }))
    }
    fn option_value(&self, ty: Type, payload: Option<Value>) -> Value {
        self.variant_value(ty, if payload.is_some() { "Some" } else { "None" }, payload)
    }
    pub fn test_count(&self) -> usize {
        self.tests.len()
    }
    pub fn run_tests(&self) -> Result<()> {
        for t in &self.tests {
            self.eval_block(&t.body, Env::default()).map_err(|exit| {
                let mut d = exit.diagnostic();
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
    fn parse_argument(&self, input: &str, ty: Type) -> Option<Value> {
        let input = input.trim();
        let Some(shape) = Applied::of(ty, &self.applied) else {
            return Value::parse_typed(input, ty);
        };
        if let Applied::Array(t) = shape {
            return generic::array_arguments(input)?
                .into_iter()
                .map(|s| self.parse_argument(s, t))
                .collect::<Option<Vec<_>>>()
                .map(Value::Array);
        }
        if matches!(shape, Applied::Option(_)) && input == "None" {
            return Some(self.option_value(ty, None));
        }
        let (tag, rest) = input.split_once('(')?;
        let payload = rest.strip_suffix(')')?;
        let inner = match (shape, tag) {
            (Applied::Option(t), "Some")
            | (Applied::Result(t, _), "Ok")
            | (Applied::Result(_, t), "Err") => t,
            _ => return None,
        };
        Some(self.variant_value(ty, tag, Some(self.parse_argument(payload, inner)?)))
    }

    pub fn parse_args(&self, name: &str, args: &[String]) -> Result<Vec<Value>> {
        let f = self.function(name, args.len())?;
        f.params
            .iter()
            .zip(args)
            .map(|((p, ty), text)| {
                self.parse_argument(text, *ty).ok_or_else(|| {
                    error("E0301", p.span, format!("invalid {ty:?} argument {text:?}"))
                        .at(&f.source)
                })
            })
            .collect()
    }
    fn entry(&self, name: &str, args: &[Value]) -> Result<&Function> {
        let f = self.function(name, args.len())?;
        if f.effects.invocation.contains(&Effect::Awaits) {
            return Err(error(
                "E0222",
                f.name.span,
                "awaits requires a BindToClose handler",
            )
            .at(&f.source));
        }
        if f.generic {
            return Err(
                error("E0301", f.name.span, "entry requires a concrete function").at(&f.source),
            );
        }
        for ((p, ty), v) in f.params.iter().zip(args) {
            if !v.valid(*ty, self) {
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
        self.call(f, args).map_err(Exit::diagnostic)
    }
    fn call(&self, f: &Function, args: &[Value]) -> Eval<Value> {
        let env = f
            .params
            .iter()
            .zip(args)
            .map(|((n, _), v)| (n.text.clone(), v.clone()))
            .collect();
        self.call_env(f, env)
    }
    fn call_env(&self, f: &Function, env: Env) -> Eval<Value> {
        if f.checked_entry {
            for clause in &f.requires {
                if self
                    .eval(clause, &env)
                    .map_err(|exit| exit.diagnostic().at(&f.source))?
                    != Value::Bool(true)
                {
                    return Err(error("R0003", clause.span, "precondition false")
                        .at(&f.source)
                        .into());
                }
            }
        }
        match self.eval_block(&f.body, env) {
            Ok(value) => Ok(value.unwrap()),
            Err(Exit::Propagate(payload)) => Ok(self.variant_value(f.result, "Err", Some(payload))),
            Err(Exit::Diagnostic(d)) => Err(d.at(&f.source).into()),
            Err(Exit::Failure(d)) => Err(Exit::Failure(d.at(&f.source))),
        }
    }
    fn map_key(
        &self,
        expr: &Expr,
        paths: &maps::KeyPaths,
        env: &Env,
    ) -> Eval<Vec<maps::Component>> {
        let key = self.eval(expr, env)?;
        let mut components = Vec::new();
        for (fields, tag) in paths.leaves() {
            let mut value = &key;
            for field in fields {
                let Value::Aggregate(v) = value else {
                    unreachable!()
                };
                value = &v.fields.iter().find(|f| f.0 == *field).unwrap().1;
            }
            components.push(match value {
                Value::Aggregate(v) if tag => maps::Component::Tag(v.tag.clone().unwrap()),
                Value::Int(n) => maps::Component::Integer(*n),
                Value::I32(n) => maps::Component::Integer((*n).into()),
                Value::U32(n) => maps::Component::Integer((*n).into()),
                Value::String(s) => maps::Component::Text(s.clone()),
                Value::Bool(b) => maps::Component::Bool(*b),
                _ => unreachable!(),
            });
        }
        if components.is_empty() {
            components.push(maps::Component::Bool(true));
        }
        Ok(components)
    }

    fn eval_block(&self, b: &Block, mut env: Env) -> Eval<Option<Value>> {
        for stmt in &b.statements {
            match stmt {
                Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                    let v = self.eval(e, &env)?;
                    env.insert(n.text.clone(), v);
                }
                Statement::MapSet(place, key, value, paths) => {
                    let k = self.map_key(key, paths, &env)?;
                    let v = self.eval(value, &env)?;
                    let slot = env.slot(place);
                    let Value::Map(mut m) = slot.read() else {
                        unreachable!()
                    };
                    Arc::make_mut(&mut m).entries.insert(k, v);
                    slot.write(Value::Map(m));
                }
                Statement::If(binding, c, a, b) => {
                    let (success, scope) = self.select(binding.as_ref(), c, &env)?;
                    self.eval_block(if success { a } else { b }, scope)?;
                }
                Statement::Assign(n, e) => {
                    let v = self.eval(e, &env)?;
                    env.slot(n).write(v);
                }
                Statement::Discard(e) => {
                    self.eval(e, &env)?;
                }
                Statement::Assert(e) => {
                    if self.eval(e, &env)? == Value::Bool(false) {
                        return Err(error("R0002", e.span, "assertion failed").into());
                    }
                }
            }
        }
        b.value.as_ref().map(|e| self.eval(e, &env)).transpose()
    }
    pub(super) fn eval_clause(&self, e: &Expr, bindings: HashMap<String, Value>) -> Result<Value> {
        self.eval(e, &bindings.into_iter().collect())
            .map_err(Exit::diagnostic)
    }

    fn select(&self, binding: Option<&Name>, c: &Expr, env: &Env) -> Eval<(bool, Env)> {
        let mut scope = env.clone();
        let yes = if let Some(n) = binding {
            if let Some(v) = self.attempt(c, env)? {
                scope.insert(n.text.clone(), v);
                true
            } else {
                false
            }
        } else {
            self.eval(c, env)? == Value::Bool(true)
        };
        Ok((yes, scope))
    }

    fn attempt(&self, e: &Expr, env: &Env) -> Eval<Option<Value>> {
        match self.eval(e, env) {
            Ok(v) => Ok(Some(v)),
            Err(Exit::Failure(_)) => Ok(None),
            Err(d) => Err(d),
        }
    }

    fn eval(&self, e: &Expr, env: &Env) -> Eval<Value> {
        use Value::{Bool, Int};
        Ok(match &e.kind {
            ExprKind::ExtractOption(base) => {
                let Value::Aggregate(v) = self.eval(base, env)? else {
                    unreachable!()
                };
                v.fields
                    .first()
                    .map(|(_, x)| x.clone())
                    .ok_or_else(|| Exit::Failure(error(failure::FAILED, e.span, "absent option")))?
            }
            ExprKind::EmptyMap => Value::Map(Arc::new(maps::MapValue {
                ty: e.ty.unwrap(),
                module: self.identity.clone(),
                entries: Default::default(),
            })),
            ExprKind::MapGet(base, key, paths) => {
                let Value::Map(m) = self.eval(base, env)? else {
                    unreachable!()
                };
                let k = self.map_key(key, paths, env)?;
                m.entries.get(&k).cloned().ok_or_else(|| {
                    Exit::Failure(error(failure::FAILED, e.span, "missing map key"))
                })?
            }
            ExprKind::Tuple(items) => Value::Aggregate(Arc::new(Aggregate {
                module: self.identity.clone(),
                ty: e.ty.unwrap(),
                name: "tuple".into(),
                tag: None,
                fields: items
                    .iter()
                    .enumerate()
                    .map(|(i, x)| Ok((i.to_string(), self.eval(x, env)?)))
                    .collect::<Eval<_>>()?,
            })),
            ExprKind::Variant(n, args) => {
                let payload = args.first().map(|arg| self.eval(arg, env)).transpose()?;
                if matches!(n.text.as_str(), "None" | "Some") {
                    self.option_value(e.ty.unwrap(), payload)
                } else {
                    self.variant_value(e.ty.unwrap(), &n.text, payload)
                }
            }
            ExprKind::Try(arg) => {
                let Value::Aggregate(v) = self.eval(arg, env)? else {
                    unreachable!()
                };
                let payload = v.fields[0].1.clone();
                if v.tag.as_deref() == Some("Err") {
                    return Err(Exit::Propagate(payload));
                }
                payload
            }
            ExprKind::Int(n) => match e.ty.unwrap() {
                Type::Int => Int(*n),
                Type::Number => Value::Number(*n as f64),
                Type::U32 => Value::U32(*n as u32),
                Type::I32 => Value::I32(*n as i32),
                Type::String | Type::Param | Type::Bool | Type::Nominal(_) | Type::Applied(_) => {
                    unreachable!()
                }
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
                        .collect::<Eval<Vec<_>>>()?;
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
            ExprKind::Instantiate(..) => unreachable!(),
            ExprKind::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|x| self.eval(x, env))
                    .collect::<Eval<_>>()?,
            ),
            ExprKind::String(s) => Value::String(s.clone()),
            ExprKind::Bool(b) => Bool(*b),
            ExprKind::Name(n) => env.0[&n.text].read(),
            ExprKind::Inout(_) => unreachable!("checked only as call arguments"),
            ExprKind::Block(b) => self.eval_block(b, env.clone())?.unwrap(),
            ExprKind::OptionBlock(body) => {
                self.option_value(e.ty.unwrap(), self.attempt(body, env)?)
            }
            ExprKind::Default(a, b) => match self.attempt(a, env)? {
                Some(v) => v,
                None => self.eval(b, env)?,
            },
            ExprKind::IfLet(n, init, a, b) => {
                let (yes, scope) = self.select(Some(n), init, env)?;
                self.eval_block(if yes { a } else { b }, scope)?.unwrap()
            }
            ExprKind::Primitive(op, args) => {
                let args = args
                    .iter()
                    .map(|arg| self.eval(arg, env))
                    .collect::<Eval<Vec<_>>>()?;
                Int(op.apply(&args).ok_or_else(|| {
                    Exit::Failure(error(failure::FAILED, e.span, "operation failed"))
                })?)
            }
            ExprKind::Call(n, args) | ExprKind::Bracket(n, args) => {
                let f = self
                    .functions
                    .iter()
                    .find(|f| f.name.text == n.text)
                    .unwrap();
                let mut frame = Env::default();
                for ((param, _), arg) in f.params.iter().zip(args) {
                    let slot = if let ExprKind::Inout(place) = &arg.kind {
                        env.slot(place)
                    } else {
                        Slot::new(self.eval(arg, env)?)
                    };
                    frame.0.insert(param.text.clone(), slot);
                }
                self.call_env(f, frame)?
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
                Value::String(_)
                | Value::Map(_)
                | Value::Array(_)
                | Bool(_)
                | Value::Aggregate(_) => unreachable!(),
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

#[cfg(test)]
mod mutation_tests {
    use super::*;

    #[test]
    fn caller_slot_survives_interpreter_unwind() {
        let module = compile(include_str!("../tests/fixtures/inout.pr")).unwrap();
        let caller = Slot::new(Value::Int(0));
        for (name, value, code) in [("panic_after", 1, "R0002"), ("fail_after", 2, "R0004")] {
            let f = module
                .functions
                .iter()
                .find(|f| f.name.text == name)
                .unwrap();
            let frame = Env(HashMap::from([("n".into(), caller.clone())]));
            assert_eq!(
                module.call_env(f, frame).unwrap_err().diagnostic().code,
                code
            );
            assert_eq!(caller.read(), Value::Int(value));
        }
    }
}
