#[path = "eval/callable.rs"]
pub(crate) mod callables;
pub(crate) mod players;
pub(crate) mod camera;
mod scheduler;
mod shared;
mod channel;
use super::*;
use scheduler::{Actions, Scope, Task};
use std::collections::HashMap;
use std::fmt;

fn compare<T: PartialOrd>(op: Op, a: T, b: T) -> bool {
    match op {
        Op::Lt => a < b,
        Op::Le => a <= b,
        Op::Gt => a > b,
        Op::Ge => a >= b,
        _ => unreachable!(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    SourceTask(scheduler::SourceTaskValue),
    Deque(shared::Deque),
    Atom(shared::Atom),
    Set(shared::Set),
    Sender(channel::Sender),
    ChannelToken(channel::Token),
    Engine(ModelInstance),
    Spatial(spatial::SpatialValue),
    Callable(Arc<FunctionValue>),
    Unit,
    Array(Vec<Value>),
    Map(Arc<maps::MapValue>),
    Aggregate(Arc<Aggregate>),
    Int(i64),
    Number(f64),
    U32(u32),
    I32(i32),
    Bool(bool),
    String(String),
    Bytes(Vec<u8>),
}
#[derive(Debug, Clone)]
pub struct FunctionValue {
    module: Arc<()>,
    symbol: String,
    ty: Type,
}
impl PartialEq for FunctionValue {
    fn eq(&self, rhs: &Self) -> bool {
        Arc::ptr_eq(&self.module, &rhs.module) && self.symbol == rhs.symbol && self.ty == rhs.ty
    }
}
#[derive(Debug, Clone)]
pub struct Aggregate {
    module: Arc<()>,
    name: String,
    ty: Type,
    tag: Option<String>,
    fields: Vec<(String, Value)>,
}
impl Aggregate {
    pub(super) fn tag(&self) -> Option<&str> { self.tag.as_deref() }
    pub(super) fn is_tuple(&self) -> bool { matches!(self.ty, Type::Applied(_)) && self.name == "tuple" }
    pub(super) fn name(&self) -> &str { &self.name }
    pub fn fields(&self) -> &[(String, Value)] { &self.fields }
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
            Self::SourceTask(_) => f.write_str("<task handle>"),
            Self::Sender(_) => f.write_str("<endpoint>"),
            Self::ChannelToken(_) => f.write_str("<resource>"),
            Self::Spatial(_) => f.write_str("<SpatialValue>"),
            Self::Engine(_) => f.write_str("<Instance>"),
            Self::Unit => f.write_str("()"),
            Self::Callable(_) => f.write_str("<function>"),
            Self::Deque(_) => f.write_str("<deque>"),
            Self::Atom(_) => f.write_str("<atom>"),
            Self::Set(v) => write!(f, "Set(len = {})", v.len()),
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
            Self::Bytes(bytes) => {
                f.write_str("0x")?;
                for b in bytes { write!(f, "{b:02x}")?; }
                Ok(())
            }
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
    pub(super) fn contains_engine(&self) -> bool {
        match self {
            Self::Deque(_) | Self::Atom(_) | Self::Set(_) | Self::SourceTask(_) | Self::Sender(_) | Self::ChannelToken(_) | Self::Engine(_) => true,
            Self::Aggregate(v) => v.fields.iter().any(|(_, v)| v.contains_engine()),
            Self::Array(items) => items.iter().any(Self::contains_engine),
            Self::Map(m) => m.entries.iter().any(|(key,v)| key.iter().any(|k|matches!(k,maps::Component::Player(_))) || v.contains_engine()),
            _ => false,
        }
    }
    pub(super) fn luau_literal(&self, types: &[Applied]) -> String {
        match self {
            Self::Spatial(value) => value.luau_literal(),
            Self::Unit => "true".into(),
            Self::Callable(v) => {
                let Type::Applied(id) = v.ty else {
                    unreachable!()
                };
                format!("seal(-{}, {{invoke = functions.f_{}}})", id + 1, v.symbol)
            }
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
            Self::Bytes(b) => strings::luau_bytes_literal(b),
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
            Self::SourceTask(_) | Self::Sender(_) | Self::ChannelToken(_) | Self::Spatial(_) | Self::Engine(_)
            | Self::Callable(_)
            | Self::Unit
            | Self::String(_) | Self::Bytes(_)
            | Self::Array(_)
            | Self::Bool(_)
            | Self::Aggregate(_)
            | Self::Deque(_) | Self::Set(_) | Self::Atom(_) | Self::Map(_) => unreachable!(),
        }
    }

    pub(super) fn valid(&self, ty: Type, module: &Module) -> bool {
        match (self, ty) {
            (Self::SourceTask(v), ty) => v.valid(module, ty),
            (Self::ChannelToken(token), Type::Owner(OwnerKind::Connection)) => token.0.valid_connection(&module.identity),
            (Self::ChannelToken(token),Type::Nominal(_))=>token.0.valid_record(ty,&module.identity),
            (Self::Sender(sender),_)=>sender.ty==ty && Arc::ptr_eq(&sender.module,&module.identity),
            (Self::Spatial(v), Type::Spatial(k)) => v.valid(k),
            (Self::Engine(handle), Type::Engine(class)) => handle.valid(class),
            (Self::Unit, Type::Unit) => true,
            (Self::Callable(v), _) => {
                Arc::ptr_eq(&module.identity, &v.module)
                    && Callable::of(v.ty, &module.applied)
                        .zip(Callable::of(ty, &module.applied))
                        .is_some_and(|(actual, target)| actual.compatible(&target).is_ok())
            }
            (Self::Array(items), Type::Applied(id)) => {
                matches!(module.applied[id],Applied::Array(t) if items.iter().all(|v|v.valid(t,module)))
            }
            (Self::Deque(v), _) => v.ty == ty && Arc::ptr_eq(&v.module, &module.identity),
            (Self::Atom(v), _) => v.ty == ty && Arc::ptr_eq(&v.module, &module.identity),
            (Self::Set(v), _) => v.ty == ty && Arc::ptr_eq(&v.module, &module.identity),
            (Self::Map(v), _) => v.ty == ty && Arc::ptr_eq(&v.module, &module.identity),
            (Self::Aggregate(v), Type::Nominal(_) | Type::Applied(_)) => {
                v.ty == ty && Arc::ptr_eq(&module.identity, &v.module)
            }
            (Self::Int(n), Type::Int) => (-MAX_INT..=MAX_INT).contains(n),
            (Self::Number(n), Type::Refined(bounds)) => bounds.contains(*n),
            (Self::Number(n), Type::Number | Type::Measured(_)) => n.is_finite(),
            (Self::String(uri), Type::Asset(kind)) => module.assets.valid(kind, uri),
            (Self::String(_), Type::String) | (Self::Bytes(_), Type::Bytes)
            | (Self::Bool(_), Type::Bool)
            | (Self::I32(_), Type::I32)
            | (Self::U32(_), Type::U32) => true,
            _ => false,
        }
    }

    fn parse_typed(arg: &str, ty: Type) -> Option<Self> {
        if ty == Type::Bytes {
            let hex = arg.strip_prefix("0x")?;
            if !hex.bytes().all(|c| c.is_ascii_hexdigit()) || hex.len() % 2 != 0 { return None; }
            let bytes = (0..hex.len()).step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i+2], 16).ok()).collect::<Option<_>>()?;
            return Some(Self::Bytes(bytes));
        }
        if ty == Type::String {
            if !arg.starts_with('"') {
                return None;
            }
            let (s, end) = strings::literal(arg, 0).ok()?;
            return (end == arg.len()).then_some(Self::String(s));
        }
        if ty.dimension().is_some() {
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

    fn word_bits(&self) -> u32 {
        match self {
            Self::U32(x) => *x,
            Self::I32(x) => *x as u32,
            _ => unreachable!(),
        }
    }

    fn word(self, op: WordOp, rhs: Value) -> Value {
        let bits = self.word_bits();
        let result = match op {
            WordOp::And => bits & rhs.word_bits(),
            WordOp::Or => bits | rhs.word_bits(),
            WordOp::Xor => bits ^ rhs.word_bits(),
            WordOp::Shl | WordOp::Shr => {
                let Self::Int(n) = rhs else { unreachable!() };
                let count = n.unsigned_abs().min(32) as u32;
                match op {
                    WordOp::Shr if n >= 0 && matches!(self, Self::I32(_)) => {
                        ((bits as i32) >> count.min(31)) as u32
                    }
                    WordOp::Shl if n < 0 => bits.checked_shr(count).unwrap_or(0),
                    WordOp::Shr if n >= 0 => bits.checked_shr(count).unwrap_or(0),
                    _ => bits.checked_shl(count).unwrap_or(0),
                }
            }
        };
        match self {
            Self::I32(_) => Self::I32(result as i32),
            _ => Self::U32(result),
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
struct Env {
    checked_caller: bool,
    replaying: bool,
    incoming: Vec<Scope>,
    channels: HashMap<String, channel::Channel>,
    drained: HashMap<String, Vec<Value>>,
    slots: HashMap<String, Slot>,
    task: Task,
    scopes: HashMap<String, Scope>,
    source: Option<Arc<SourceFile>>,
}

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
        self.update(|slot| *slot = value);
    }
    fn update(&self, apply: impl FnOnce(&mut Value)) {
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
        apply(current);
    }
}
impl Env {
    fn endpoint(&self, n: &Name) -> channel::Channel {
        if let Some(channel) = self.channels.get(&n.text) {
            return channel.clone();
        }
        let Value::Sender(sender) = self.slots[&n.text].read() else {
            unreachable!("checked sender value")
        };
        sender.channel
    }
    fn callee(&self) -> Self {
        Self {
            checked_caller: self.checked_caller,
            replaying: self.replaying,
            task: self.task.clone(),
            incoming: Vec::new(),
            scopes: HashMap::new(),
            slots: HashMap::new(),
            channels: HashMap::new(), drained: HashMap::new(),
            source: None,
        }
    }
    fn capture_entries(&self, f: &Function) -> HashMap<String, Value> {
        f.snapshots
            .iter()
            .enumerate()
            .map(|(index, place)| (format!("$old{index}"), self.slot(place).read()))
            .collect()
    }
    fn slot(&self, place: &Place) -> Slot {
        let mut slot = self.slots[&place.root.text].clone();
        slot.fields
            .extend(place.fields.iter().map(|n| n.text.clone()));
        slot
    }
    fn insert(&mut self, name: String, value: Value) {
        self.slots.insert(name, Slot::new(value));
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
    Loop(bool),
    Cancelled,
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
            Self::Loop(_) => unreachable!("loop exit outside its receiver loop"),
            Self::Cancelled => unreachable!("cancellation outside a task"),
            Self::Propagate(_) => unreachable!("checked try outside function"),
        }
    }
}
type Eval<T> = std::result::Result<T, Exit>;
type Evaluation<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = Eval<T>> + 'a>>;

impl Module {
    /// Calls to this label since the last trace drain, including calls that panicked.
    pub fn profile_calls(&self, label: &str) -> usize {
        self.profile_events.borrow().iter()
            .filter(|(phase, name)| phase == "begin" && name == label)
            .count()
    }

    /// Drain the reference host's ordered marker trace. Each begin is one call.
    pub fn take_profile_events(&self) -> Vec<(String, String)> {
        self.profile_events.take()
    }

    pub(super) fn variant_value(&self, ty: Type, tag: &str, payload: Option<Value>) -> Value {
        Value::Aggregate(Arc::new(Aggregate {
            module: self.identity.clone(),
            name: String::new(),
            ty,
            tag: Some(tag.into()),
            fields: payload.map(|v| ("0".into(), v)).into_iter().collect(),
        }))
    }
    pub(crate) fn option_value(&self, ty: Type, payload: Option<Value>) -> Value {
        self.variant_value(ty, if payload.is_some() { "Some" } else { "None" }, payload)
    }
    pub fn test_count(&self) -> usize {
        self.tests.len()
    }
    pub fn run_tests(&self) -> Result<()> {
        self.run_tests_with_seed(property::DEFAULT_PROPERTY_SEED)
    }
    pub fn run_tests_with_seed(&self, seed: u64) -> Result<()> {
        for t in &self.tests {
            if let Some(params) = &t.params {
                property::Cases::new(self, params, seed).check(self, t, seed, |args| {
                    let mut env: Env = params.iter().zip(args)
                        .map(|((n, _), v)| (n.text.clone(), v)).collect();
                    env.source.clone_from(&t.source);
                    env.task.clone().run(self, self.eval_block(&t.body, env))
                        .map(|_| ()).map_err(|exit| exit.diagnostic().at(&t.source))
                })?;
                continue;
            }
            let env = Env {
                source: t.source.clone(),
                ..Env::default()
            };
            env.task
                .clone()
                .run(self, self.eval_block(&t.body, env))
                .map_err(|exit| {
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
            return Value::parse_typed(input, ty).filter(|v| v.valid(ty, self));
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

    pub(super) fn check_cli_result(&self, f: &Function) -> Result<()> {
        if f.result == Type::Owner(OwnerKind::Connection) || self.is_owned_record(f.result) {
            return Err(error("E0301", f.name.span, "command entry must consume its owned result").at(&f.source));
        }
        Ok(())
    }

    pub fn parse_args(&self, name: &str, args: &[String]) -> Result<Vec<Value>> {
        let f = self.function(name, args.len())?;
        self.check_cli_result(f)?;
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
        let env: Env = f
            .params
            .iter()
            .zip(args)
            .map(|((n, _), v)| (n.text.clone(), v.clone()))
            .collect();
        env.task
            .clone()
            .run(self, self.call_env(f, env))
            .map_err(Exit::diagnostic)
    }
    pub(super) fn replay_call(
        &self,
        f: &Function,
        args: &[Value],
    ) -> Result<(Value, HashMap<String, Value>)> {
        let mut env: Env = f
            .params
            .iter()
            .zip(args)
            .map(|((n, _), v)| (n.text.clone(), v.clone()))
            .collect();
        env.replaying = true;
        let mut post = env.capture_entries(f);
        let result = env
            .task
            .clone()
            .run(self, self.call_env(f, env.clone()))
            .map_err(Exit::diagnostic)?;
        for (n, _) in &f.params {
            post.insert(n.text.clone(), env.slots[&n.text].read());
        }
        post.insert("result".into(), result.clone());
        Ok((result, post))
    }
    pub(super) fn tuple_value(&self, ty: Type, items: Vec<Value>) -> Value {
        Value::Aggregate(Arc::new(Aggregate {
            module: self.identity.clone(),
            ty,
            name: "tuple".into(),
            tag: None,
            fields: items.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        }))
    }
    pub(super) fn model_record(&self, decl: &Declaration, fields: Vec<(String, Value)>) -> Value {
        self.model_nominal(decl, None, fields)
    }
    pub(super) fn model_nominal(&self, decl: &Declaration, tag: Option<String>, mut fields: Vec<(String, Value)>) -> Value {
        if tag.is_none() {
            fields.sort_by(|a, b| a.0.cmp(&b.0));
        }
        Value::Aggregate(Arc::new(Aggregate {
            module: self.identity.clone(),
            name: decl.name.text.clone(),
            ty: decl.id,
            tag,
            fields,
        }))
    }
    // Keep map traversal state out of the recursive statement evaluator's stack frame.
    fn iterate_map<'a>(
        &'a self,
        key: &'a Name,
        item: &'a Name,
        source: &'a Expr,
        body: &'a Block,
        env: &'a Env,
    ) -> Evaluation<'a, ()> {
        Box::pin(async move {
            let Value::Map(map) = self.eval(source, env).await? else { unreachable!() };
            for (path, value) in &map.entries {
                let key_value = match path.as_slice() {
                    [maps::Component::Text(text)] => Value::String(text.clone()),
                    [maps::Component::Bytes(bytes)] => Value::Bytes(bytes.clone()),
                    _ => unreachable!("checked flat map key"),
                };
                let bindings = [(key, key_value), (item, value.clone())];
                if self.iteration(bindings, body, env).await? {
                    break;
                }
            }
            Ok(())
        })
    }

    async fn iteration<const N: usize>(
        &self,
        bindings: [(&Name, Value); N],
        body: &Block,
        env: &Env,
    ) -> Eval<bool> {
        let mut inner = env.clone();
        for (name, value) in bindings {
            inner.insert(name.text.clone(), value);
        }
        match self.eval_block(body, inner).await {
            Ok(_) => Ok(false),
            Err(Exit::Loop(stop)) => Ok(stop),
            Err(failure) => Err(failure),
        }
    }

    async fn call_env(&self, f: &Function, mut env: Env) -> Eval<Value> {
        env.source.clone_from(&f.source);
        if f.native { return Err(error("E0240", f.name.span, "reviewed native call requires linked Luau").at(&f.source).into()); }
        for (name, ty) in &f.params {
            if *ty == Type::Owner(OwnerKind::Connection) && !env.scopes.contains_key(&name.text) {
                let Value::ChannelToken(token) = env.slots[&name.text].read() else { unreachable!() };
                let owner = token.0.move_handle();
                env.incoming.push(owner.clone());
                env.scopes.insert(name.text.clone(), owner);
            }
            if matches!(ty,Type::Nominal(_)) {
                if let Value::ChannelToken(token)=env.slots[&name.text].read() {
                    let owner=token.0.move_handle();
                    env.incoming.push(owner.clone());
                    env.insert(name.text.clone(),Value::ChannelToken(channel::Token(owner)));
                }
            }
            if matches!(Applied::of(*ty,&self.applied),Some(Applied::Endpoint(kind,_,one)) if kind!=channels::Kind::Sender || one)
            {
                let moved = env.endpoint(name).move_owner();
                env.incoming.push(Scope::endpoint(moved.clone()));
                env.channels.insert(name.text.clone(), moved);
            }
        }
        if f.checked_entry {
            for clause in &f.requires {
                if self
                    .eval(clause, &env)
                    .await
                    .map_err(|exit| exit.diagnostic().at(&f.source))?
                    != Value::Bool(true)
                {
                    return Err(error("R0003", clause.span, "precondition false")
                        .at(&f.source)
                        .into());
                }
            }
        }
        let mut post = (env.checked_caller && f.checked_return).then(|| env.clone());
        env.checked_caller = f.checked_entry;
        if let Some(post) = &mut post {
            for (name, value) in env.capture_entries(f) {
                post.insert(name, value);
            }
        }
        let result = match self.eval_block(&f.body, env).await {
            Ok(value) => Ok(value.unwrap_or(Value::Unit)),
            Err(Exit::Propagate(payload)) => Ok(self.variant_value(f.result, "Err", Some(payload))),
            Err(Exit::Diagnostic(d)) => Err(d.at(&f.source).into()),
            Err(Exit::Failure(d)) => Err(Exit::Failure(d.at(&f.source))),
            Err(e @ (Exit::Cancelled | Exit::Loop(_))) => Err(e),
        }?;
        if let Some(mut post) = post {
            post.insert("result".into(), result.clone());
            for clause in &f.ensures {
                if self
                    .eval(clause, &post)
                    .await
                    .map_err(|e| e.diagnostic().at(&f.source))?
                    != Value::Bool(true)
                {
                    return Err(error("R0006", clause.span, "postcondition false")
                        .at(&f.source)
                        .into());
                }
            }
        }
        Ok(result)
    }
    async fn map_key(
        &self,
        expr: &Expr,
        paths: &maps::KeyPaths,
        env: &Env,
    ) -> Eval<Vec<maps::Component>> {
        let key = self.eval(expr, env).await?;
        Ok(Self::key_components(&key,paths))
    }

    fn key_components(key:&Value,paths:&maps::KeyPaths)->Vec<maps::Component> {
        let mut components = Vec::new();
        for (fields, tag) in paths.leaves() {
            let mut value = key;
            for field in fields {
                let Value::Aggregate(v) = value else {
                    unreachable!()
                };
                value = &v.fields.iter().find(|f| f.0 == *field).unwrap().1;
            }
            components.push(match value {
                Value::Engine(player) => maps::Component::Player(maps::PlayerKey(player.clone())),
                Value::Aggregate(v) if tag => maps::Component::Tag(v.tag.clone().unwrap()),
                Value::Int(n) => maps::Component::Integer(*n),
                Value::I32(n) => maps::Component::Integer((*n).into()),
                Value::U32(n) => maps::Component::Integer((*n).into()),
                Value::String(s) => maps::Component::Text(s.clone()),
                Value::Bytes(b) => maps::Component::Bytes(b.clone()),
                Value::Bool(b) => maps::Component::Bool(*b),
                _ => unreachable!(),
            });
        }
        if components.is_empty() {
            components.push(maps::Component::Bool(true));
        }
        components
    }

    fn eval_block<'a>(&'a self, b: &'a Block, env: Env) -> Evaluation<'a, Option<Value>> {
        Box::pin(scheduler::block(self, b, env))
    }

    async fn eval_statements<'a>(
        &self,
        b: &'a Block,
        env: &mut Env,
        actions: &mut Actions<'a>,
    ) -> Eval<Option<Value>> {
        for stmt in &b.statements {
            match stmt {
                Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                    let v = self.eval(e, env).await?;
                    if e.ty == Some(Type::Owner(OwnerKind::Connection)) {
                        let Value::ChannelToken(token) = v else { unreachable!() };
                        env.scopes.insert(n.text.clone(), token.0.clone());
                        actions.owners.push(token.0);
                    } else {
                        env.insert(n.text.clone(), v);
                    }
                }
                Statement::UnpackRecord(_, fields, source) => {
                    let Value::ChannelToken(record) = env.slots[&source.text].read() else {
                        unreachable!()
                    };
                    for (field, n) in fields {
                        match record.0.field(&field.text) {
                            Value::ChannelToken(t) => {
                                env.scopes.insert(n.text.clone(), t.0);
                            }
                            Value::Sender(s) => {
                                env.channels.insert(n.text.clone(), s.channel);
                            }
                            v => env.insert(n.text.clone(), v),
                        }
                    }
                }
                Statement::ForOwnerMap(key, item, src, body) => {
                    let Value::ChannelToken(map) = env.slots[&src.text].read() else {
                        unreachable!()
                    };
                    let entries = map.0.drain_entries();
                    for (_, v) in &entries {
                        channel::track_payload(v, &mut actions.owners);
                    }
                    for (k, v) in entries {
                        let mut inner = env.clone();
                        if let Some(key) = key {
                            inner.insert(key.text.clone(), k);
                        }
                        inner.insert(item.text.clone(), v);
                        self.eval_block(body, inner).await?;
                    }
                }
                Statement::DrainOwnerMap(n, src) => {
                    let Value::ChannelToken(map) = env.slots[&src.text].read() else {
                        unreachable!()
                    };
                    let values: Vec<_> =
                        map.0.drain_entries().into_iter().map(|(_, v)| v).collect();
                    for v in &values {
                        channel::track_payload(v, &mut actions.owners);
                    }
                    env.drained.insert(n.text.clone(), values);
                }
                Statement::MoveOwner(new,old) => { env.scopes.insert(new.text.clone(), env.scopes[&old.text].clone()); }
                Statement::Own(parent, child) => env.scopes[&parent.text].own(&env.scopes[&child.text]),
                Statement::PassOwner(op,n) => {
                    let owner = &env.scopes[&n.text];
                    if op.text == "dispose" { owner.drain(self, &env.task,true).await?; }
                    else {
                        let f = self.functions.iter().find(|f| f.name.text == op.text).unwrap();
                        let mut frame = env.callee();
                        frame.incoming.push(owner.clone());
                        frame.scopes.insert(f.params[0].0.text.clone(), owner.clone());
                        self.call_env(f,frame).await?;
                    }
                }
                Statement::Channel(tx, rx, _, one) => {
                    let (sender, receiver) = channel::Channel::pair(*one);
                    if *one {
                        actions.owners.push(Scope::endpoint(sender.clone()));
                    }
                    actions.owners.push(Scope::endpoint(receiver.clone()));
                    env.channels.insert(tx.text.clone(), sender);
                    env.channels.insert(rx.text.clone(), receiver);
                }
                Statement::MoveEndpoint(n, src) => {
                    let moved = env.endpoint(src).move_owner();
                    actions.owners.push(Scope::endpoint(moved.clone()));
                    env.channels.insert(n.text.clone(), moved);
                }
                Statement::SenderCopy(n, src) => {
                    env.channels.insert(n.text.clone(), env.endpoint(src));
                }
                Statement::PayloadLet(n, e) => {
                    let value = self.eval(e, env).await?;
                    channel::track_payload(&value, &mut actions.owners);
                    env.insert(n.text.clone(), value);
                }
                Statement::FinishQueue(n, src, resource) => {
                    let values = env.endpoint(src).finish();
                    if *resource {
                        for value in &values {
                            channel::track_payload(value, &mut actions.owners);
                        }
                    }
                    env.drained.insert(n.text.clone(), values);
                }
                Statement::ForMap(key, item, source, body) => {
                    self.iterate_map(key, item, source, body, env).await?;
                }
                Statement::ForArray(n, source, body) => {
                    let Value::Array(items) = self.eval(source, env).await? else { unreachable!() };
                    for item in items {
                        if self.iteration([(n, item)], body, env).await? { break; }
                    }
                }
                Statement::ForRange(n, first, end, body) => {
                    let Value::Int(first) = self.eval(first, env).await? else { unreachable!() };
                    let Value::Int(end) = self.eval(end, env).await? else { unreachable!() };
                    for i in first..end {
                        if self.iteration([(n, Value::Int(i))], body, env).await? { break; }
                    }
                }
                Statement::ForReceiver(n, src, body) => {
                    let receiver=env.endpoint(src).move_owner();
                    actions.owners.push(Scope::endpoint(receiver.clone()));
                    while let Some(item)=receiver.receive(&env.task).await? {
                        let mut inner=env.clone();
                        channel::track_payload(&item,&mut inner.incoming);
                        inner.insert(n.text.clone(),item);
                        match self.eval_block(body,inner).await {
                            Ok(_) | Err(Exit::Loop(false)) => {}
                            Err(Exit::Loop(true)) => break,
                            Err(failure) => return Err(failure),
                        }
                    }
                    receiver.drop_owner(self,&env.task).await?;
                }
                Statement::ForDrained(n, src, body) => {
                    for item in env.drained.remove(&src.text).unwrap() {
                        let mut inner = env.clone();
                        inner.insert(n.text.clone(), item);
                        self.eval_block(body, inner).await?;
                    }
                }
                Statement::OpenScope(n, _, cleanup) => {
                    let mut fields = Vec::new();
                    if let Some((name, args)) = cleanup {
                        for arg in args {
                            fields.push(self.eval(arg, env).await?);
                        }
                        self.resource_counts.borrow_mut().entry(name.text.clone()).or_default().acquired += 1;
                    }
                    let scope = Scope::token(cleanup.as_ref().map(|(name, _)| name), fields);
                    env.scopes.insert(n.text.clone(), scope.clone());
                    actions.owners.push(scope);
                }
                Statement::Group { race, arms, bindings, types, .. } => {
                    let values = Scope::group(self, env, *race, arms).await?;
                    for ((name, ty), value) in bindings.iter().zip(types).zip(values) {
                        channel::track_payload(&value, &mut actions.owners);
                        if matches!(ty, Type::Owner(_)) {
                            let Value::ChannelToken(token) = value else { unreachable!() };
                            env.scopes.insert(name.text.clone(), token.0);
                        } else { env.insert(name.text.clone(), value); }
                    }
                }
                Statement::Branch(n,body,moved) | Statement::Spawn(n, body, moved) => env.scopes[&n.text].spawn(n.span, body, env, moved)?,
                Statement::Drain(n, cancel) => {
                    env.scopes[&n.text].drain(self, &env.task, *cancel).await?
                }
                Statement::LexicalDeinit(_, body) => {
                    actions.owners.push(Scope::lexical_deinit(body, env));
                }
                Statement::Defer(_, body) => actions.defers.push((body, env.clone())),
                Statement::MapSet(place, key, value, paths) => {
                    let k = self.map_key(key, paths, env).await?;
                    let v = self.eval(value, env).await?;
                    env.slot(place).update(|slot| {
                        let Value::Map(map) = slot else { unreachable!() };
                        Arc::make_mut(map).entries.insert(k, v);
                    });
                }
                Statement::If(binding, c, a, b) => {
                    let (success, scope) = self.select(binding.as_ref(), c, env).await?;
                    self.eval_block(if success { a } else { b }, scope).await?;
                }
                Statement::Assign(n, e) => {
                    let v = self.eval(e, env).await?;
                    env.slot(n).write(v);
                }
                Statement::Discard(e) => {
                    self.eval(e, env).await?;
                }
                Statement::Assert(e) => {
                    if self.eval(e, env).await? == Value::Bool(false) {
                        return Err(error("R0002", e.span, "assertion failed").into());
                    }
                }
            }
        }
        match &b.value {
            Some(e) => Ok(Some(self.eval(e, env).await?)),
            None => Ok(None),
        }
    }
    pub(super) fn eval_clause(&self, e: &Expr, bindings: HashMap<String, Value>) -> Result<Value> {
        let env: Env = bindings.into_iter().collect();
        env.task
            .run(self, self.eval(e, &env))
            .map_err(Exit::diagnostic)
    }

    async fn select(&self, binding: Option<&Name>, c: &Expr, env: &Env) -> Eval<(bool, Env)> {
        let mut scope = env.clone();
        let yes = if let Some(n) = binding {
            if let Some(v) = self.attempt(c, env).await? {
                scope.insert(n.text.clone(), v);
                true
            } else {
                false
            }
        } else {
            self.eval(c, env).await? == Value::Bool(true)
        };
        Ok((yes, scope))
    }

    async fn attempt(&self, e: &Expr, env: &Env) -> Eval<Option<Value>> {
        match self.eval(e, env).await {
            Ok(v) => Ok(Some(v)),
            Err(Exit::Failure(_)) => Ok(None),
            Err(d) => Err(d),
        }
    }

    fn eval<'a>(&'a self, e: &'a Expr, env: &'a Env) -> Evaluation<'a, Value> {
        Box::pin(self.eval_expr(e, env))
    }

    async fn eval_args(&self, args: &[Expr], env: &Env) -> Eval<Vec<Value>> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(arg, env).await?);
        }
        Ok(values)
    }

    async fn eval_expr(&self, e: &Expr, env: &Env) -> Eval<Value> {
        use Value::{Bool, Int};
        Ok(match &e.kind {
            ExprKind::ReleaseRecord(n) => {
                let Value::ChannelToken(t) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                t.0.drain(self, &env.task, true).await?;
                Value::Unit
            }
            ExprKind::MoveRecord(n) => {
                let Value::ChannelToken(record) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                Value::ChannelToken(channel::Token(record.0.move_handle()))
            }
            ExprKind::MoveField(n) => match e.ty.unwrap() {
                Type::Owner(_) => {
                    Value::ChannelToken(channel::Token(env.scopes[&n.text].move_handle()))
                }
                ty => Value::Sender(channel::Sender {
                    channel: env.endpoint(n).move_owner(),
                    module: self.identity.clone(),
                    ty,
                }),
            },
            ExprKind::PackRecord(ty, fields) => {
                // Evaluate expressions that can fail while all source cleanup tickets are live.
                let mut values = Vec::new();
                for (n, arg) in fields {
                    if !matches!(arg.kind, ExprKind::MoveField(_)) {
                        values.push((n.text.clone(), self.eval(arg, env).await?));
                    }
                }
                for (n, arg) in fields {
                    if matches!(arg.kind, ExprKind::MoveField(_)) {
                        values.push((n.text.clone(), self.eval(arg, env).await?));
                    }
                }
                Value::ChannelToken(channel::Token(Scope::record(
                    *ty,
                    self.identity.clone(),
                    values,
                )))
            }
            ExprKind::OwnerMapContains(n, key, paths) => {
                let key = self.map_key(key, paths, env).await?;
                let Value::ChannelToken(map) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                Value::Bool(map.0.contains_key(&key))
            }
            ExprKind::OwnerMapNew => Value::ChannelToken(channel::Token(Scope::default())),
            ExprKind::OwnerMapOp(n, op, key, paths, value, limit) => {
                let raw = self.eval(key, env).await?;
                let key = Self::key_components(&raw, paths);
                let limit = if let Some(limit) = limit {
                    let Value::Int(n) = self.eval(limit, env).await? else {
                        unreachable!()
                    };
                    Some(n)
                } else {
                    None
                };
                let value = if let Some(input) = value {
                    Some(self.eval(input, env).await?)
                } else {
                    None
                };
                let Value::ChannelToken(map) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                let result = map.0.map_edit(key, raw, value, limit);
                let ty = e.ty.unwrap();
                if *op == maps::OwnerOp::TryInsert {
                    if result.is_some() {
                        self.variant_value(ty, "Err", result)
                    } else {
                        self.variant_value(ty, "Ok", Some(Value::Unit))
                    }
                } else {
                    self.option_value(ty, result)
                }
            }
            ExprKind::CheckedPayload(inner) => self.eval(inner, env).await?,
            ExprKind::TransferredToken(tx,n) => {
                let owner=if let Some(source)=env.scopes.get(&n.text){source.clone()} else{
                    let Value::ChannelToken(token)=env.slots[&n.text].read() else{unreachable!()};
                    token.0
                };
                env.endpoint(tx).transfer(&owner)
            }
            ExprKind::ClosePayload(n) => {
                let Value::ChannelToken(token) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                token.0.drain(self, &env.task, true).await?;
                Value::Unit
            }
            ExprKind::ChannelArg(n) => Value::Sender(channel::Sender {
                channel: env.endpoint(n),
                module: self.identity.clone(),
                ty: e.ty.unwrap(),
            }),
            ExprKind::ChannelOp(n, op, args) => {
                let channel = env.endpoint(n);
                let ty = e.ty.unwrap();
                match op {
                    channels::Op::Dispose => {
                        channel.dispose();
                        Value::Unit
                    }
                    channels::Op::Finish => self.option_value(ty, channel.finish().pop()),
                    channels::Op::Receive => {
                        self.option_value(ty, channel.receive(&env.task).await?)
                    }
                    channels::Op::Send => match channel.send(self.eval(&args[0], env).await?) {
                        Ok(()) => self.variant_value(ty, "Ok", Some(Value::Unit)),
                        Err(value) => self.variant_value(ty, "Err", Some(value)),
                    },
                }
            }
            ExprKind::RemoteEvent(name, _, remote::Op::SendTo, args) => {
                let Value::Engine(player) = self.eval(&args[0], env).await? else { unreachable!() };
                let value = self.eval(&args[1], env).await?;
                let data = self.encode_remote(&name.text, &value).map_err(|why| error("R0025",e.span,why))?;
                self.remote_targets.borrow_mut().push((name.text.clone(), player, data));
                Value::Unit
            }
            ExprKind::RemoteEvent(name, _, _, args) => {
                let key = Name {text: format!("$remote.{}",name.text), span: name.span};
                self.signal(&key, SignalOp::Connect, args, env).await?
            }
            ExprKind::RemoteSend(name, _, payload) => {
                let value = self.eval(payload, env).await?;
                let data = self.encode_remote(&name.text, &value).map_err(|why| error("R0025",e.span,why))?;
                self.remote_outbox.borrow_mut().push((name.text.clone(), data));
                Value::Unit
            }
            ExprKind::ProfileScope(label, body) => {
                let Value::String(label) = self.eval(label, env).await? else { unreachable!() };
                self.profile_events.borrow_mut().push(("begin".into(), label.clone()));
                let result = self.eval(body, env).await;
                self.profile_events.borrow_mut().push(("end".into(), label));
                result?
            }
            ExprKind::Sleep(seconds) => {
                let duration = match self.eval(seconds, env).await? {
                    Int(n) => n as f64,
                    Value::Number(n) => n,
                    _ => unreachable!(),
                };
                if duration < 0.0 { return Err(error("R0002", e.span, "negative sleep").into()); }
                env.task.sleep(duration).await?;
                if self.has_spatial { self.model_frame_event(env).await?; }
                Value::Unit
            }
            ExprKind::LoopExit(stop) => return Err(Exit::Loop(*stop)),
            ExprKind::UiBuilder => return Err(error("E0301", e.span, "UI requires the Luau client runtime").into()),
            ExprKind::Unit => Value::Unit,
            ExprKind::FunctionValue(n) => Value::Callable(Arc::new(FunctionValue {
                module: self.identity.clone(),
                symbol: n.text.clone(),
                ty: e.ty.unwrap(),
            })),
            ExprKind::Implement(_, base) | ExprKind::Rebind(base) => {
                let Value::Callable(mut target) = self.eval(base, env).await? else {
                    unreachable!()
                };
                Arc::make_mut(&mut target).ty = e.ty.unwrap();
                Value::Callable(target)
            }
            ExprKind::InoutTransform(_) => unreachable!(),
            ExprKind::Atom(_, value) => self.atom(e.ty.unwrap(), self.eval(value, env).await?),
            ExprKind::EmptyDeque => Value::Deque(shared::Deque::new(e.ty.unwrap(), self.identity.clone())),
            ExprKind::Method(base, op, args) if matches!(Applied::of(base.ty.unwrap(), &self.applied), Some(Applied::Deque(_))) =>
                self.deque_method(base, op, args, e.ty.unwrap(), env).await?,
            ExprKind::EmptySet => self.empty_set(e.ty.unwrap()),
            ExprKind::Transform(..) => unreachable!(),
            ExprKind::Method(base, op, args) if matches!(Applied::of(base.ty.unwrap(), &self.applied), Some(Applied::Atom(_) | Applied::Set(_))) =>
                self.shared_method(base, op, args, env).await?,
            ExprKind::Invoke(base, args) | ExprKind::Method(base, _, args) => {
                let target = self.eval(base, env).await?;
                let values = self.eval_args(args, env).await?;
                self.call_value(target, &values, env).await?
            }
            ExprKind::Signal(name, op, _, args) => {
                self.signal(name, *op, args, env).await?
            }
            ExprKind::ExtractOption(base) => {
                let Value::Aggregate(v) = self.eval(base, env).await? else {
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
                let Value::Map(m) = self.eval(base, env).await? else {
                    unreachable!()
                };
                let k = self.map_key(key, paths, env).await?;
                m.entries.get(&k).cloned().ok_or_else(|| {
                    Exit::Failure(error(failure::FAILED, e.span, "missing map key"))
                })?
            }
            ExprKind::Tuple(items) => self.tuple_value(e.ty.unwrap(), self.eval_args(items, env).await?),
            ExprKind::Variant(n, args) => {
                let payload = match args.first() {
                    Some(arg) => Some(self.eval(arg, env).await?),
                    None => None,
                };
                if matches!(n.text.as_str(), "None" | "Some") {
                    self.option_value(e.ty.unwrap(), payload)
                } else {
                    self.variant_value(e.ty.unwrap(), &n.text, payload)
                }
            }
            ExprKind::Try(arg) => {
                let Value::Aggregate(v) = self.eval(arg, env).await? else {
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
                Type::Number | Type::Measured(_) | Type::Refined(_) => Value::Number(*n as f64),
                Type::U32 => Value::U32(*n as u32),
                Type::I32 => Value::I32(*n as i32),
                Type::Spatial(_) | Type::Ui(_) | Type::Realm(_) | Type::Owner(_) | Type::Engine(_)
                | Type::Unit
                | Type::String | Type::Bytes | Type::Asset(_)
                | Type::Param
                | Type::Bool
                | Type::Nominal(_)
                | Type::Applied(_) => {
                    unreachable!()
                }
            },
            ExprKind::ConstructionBound(bounds, field, arg) => {
                let v = self.eval(arg, env).await?.as_number();
                if !bounds.contains(v) {
                    return Err(error("R0002", e.span, format!("constructor field {field} outside refinement interval")).into());
                }
                Value::Number(v)
            }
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
                    let mut fields = Vec::with_capacity(args.len());
                    for (i, (name, expr)) in args.iter().enumerate() {
                        fields.push((
                            name.as_ref()
                                .map(|n| n.text.clone())
                                .unwrap_or_else(|| i.to_string()),
                            self.eval(expr, env).await?,
                        ));
                    }
                    if let Some(b) = base {
                        let Value::Aggregate(prior) = self.eval(b, env).await? else {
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
                let Value::Aggregate(v) = self.eval(base, env).await? else {
                    unreachable!()
                };
                v.fields.iter().find(|f| f.0 == n.text).unwrap().1.clone()
            }
            ExprKind::ClientPropertyRead(..) | ExprKind::ClientPropertyWrite(..) => {
                return Err(Exit::Diagnostic(error(
                    "E0301",
                    e.span,
                    "Roblox client properties require the Luau client runtime",
                )));
            }
            ExprKind::Match(value, arms) => {
                let Value::Aggregate(v) = self.eval(value, env).await? else {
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
                self.eval_block(&arm.body, scope).await?.unwrap()
            }
            ExprKind::StringOp(op, args) => op.apply(&self.eval_args(args, env).await?),
            ExprKind::NumericUnary(op, x) => match (op, self.eval(x, env).await?) {
                (numeric::Unary::Sin, Value::Number(n)) => Value::Number(n.sin()),
                (numeric::Unary::LowU32, Value::Int(n)) => Value::U32(n as u32),
                (numeric::Unary::U32ToInt, Value::U32(n)) => Value::Int(n.into()),
                _ => unreachable!("checked numeric argument"),
            },
            ExprKind::Number(n) => Value::Number(*n),
            ExprKind::Instantiate(..) => unreachable!(),
            ExprKind::Array(items) => Value::Array(self.eval_args(items, env).await?),
            ExprKind::Scene(scene) => self.option_value(scene.result, self.model_scene.borrow().as_ref()
                .and_then(|root| root.lookup_scene(scene)).map(Value::Engine)),
            ExprKind::RobloxEnum(kind, code) => Value::Spatial(spatial::SpatialValue::Enum(*kind, *code)),
            ExprKind::Asset(_, _, uri) => Value::String(uri.clone()),
            ExprKind::String(s) => Value::String(s.clone()),
            ExprKind::Bool(b) => Bool(*b),
            ExprKind::Name(n) => env.slots[&n.text].read(),
            ExprKind::Inout(_) => unreachable!("checked only as call arguments"),
            ExprKind::Block(b) => self.eval_block(b, env.clone()).await?.unwrap(),
            ExprKind::OptionBlock(body) => {
                self.option_value(e.ty.unwrap(), self.attempt(body, env).await?)
            }
            ExprKind::Default(a, b) => match self.attempt(a, env).await? {
                Some(v) => v,
                None => self.eval(b, env).await?,
            },
            ExprKind::IfLet(n, init, a, b) => {
                let (yes, scope) = self.select(Some(n), init, env).await?;
                self.eval_block(if yes { a } else { b }, scope)
                    .await?
                    .unwrap()
            }
            ExprKind::Realm(RealmExpr::Spawner(n)) => {
                let Some(Type::Realm(RealmType::Spawner(mask))) = e.ty else { unreachable!() };
                env.scopes[&n.text].spawner(self, mask)
            }
            ExprKind::Realm(RealmExpr::Submit(owner, body, _, moved)) if matches!(owner.ty, Some(Type::Realm(RealmType::Spawner(_)))) => {
                let Value::SourceTask(handle) = self.eval(owner, env).await? else { unreachable!() };
                handle.submit(self, e.ty.unwrap(), body, env, moved)
            }
            ExprKind::Realm(RealmExpr::Submit(owner, body, _, moved)) if matches!(owner.ty, Some(Type::Owner(_))) => {
                let ExprKind::Name(n) = &owner.kind else { unreachable!() };
                env.scopes[&n.text].spawn_completion(self, e.ty.unwrap(), body, env, moved)?
            }
            ExprKind::Realm(RealmExpr::Dispose(work)) => {
                let Value::SourceTask(work) = self.eval(work, env).await? else { unreachable!() };
                work.dispose(self, &env.task).await?
            }
            ExprKind::Realm(RealmExpr::Await(completion)) => {
                let Value::SourceTask(completion) = self.eval(completion, env).await? else { unreachable!() };
                completion.observe(self, e.ty.unwrap(), &env.task).await
            }
            ExprKind::Realm(_) => return Err(error("E0301", e.span, "realm operations require a linked place").into()),
            ExprKind::EventHandler(..) => unreachable!("checked only as a Player event handler"),
            ExprKind::Engine(op, args) if op.is_subscription() =>
                self.register_player_handler(*op, args, env, e.span).await?,
            ExprKind::Engine(op, args) => {
                let args = self.eval_args(args, env).await?;
                if *op == engine::Operation::GetPlayers {self.model_snapshot_events(env).await?;}
                if *op == engine::Operation::WaitForChild {
                    env.task.engine_return(self, async {
                        let result = self.model_operation(*op, &args, e.ty.unwrap(), e.span)?;
                        if matches!(&result, Value::Aggregate(a) if a.tag.as_deref() == Some("None")) {
                            env.task.engine_timeout().await;
                        }
                        Ok(result)
                    }).await?
                } else { self.model_operation(*op, &args, e.ty.unwrap(), e.span)? }
            }
            ExprKind::Primitive(op, args) => {
                let args = self.eval_args(args, env).await?;
                op.apply(&args).ok_or_else(|| {
                    Exit::Failure(error(failure::FAILED, e.span, "operation failed"))
                })?
            }
            ExprKind::Call(n, args) | ExprKind::Bracket(n, args) => {
                let f = self
                    .functions
                    .iter()
                    .find(|f| f.name.text == n.text)
                    .unwrap();
                let mut frame = env.callee();
                for ((param, _), arg) in f.params.iter().zip(args) {
                    if let ExprKind::ChannelArg(n)=&arg.kind {
                        frame.channels.insert(param.text.clone(),env.endpoint(n));
                        continue;
                    }
                    let slot = if let ExprKind::Inout(place) = &arg.kind {
                        env.slot(place)
                    } else {
                        Slot::new(self.eval(arg, env).await?)
                    };
                    frame.slots.insert(param.text.clone(), slot);
                }
                self.call_env(f, frame).await.map_err(|exit| {
                    if !(env.replaying && env.checked_caller && f.checked_return) {
                        return exit;
                    }
                    // This proof uses only the callee's normal, release-checked return.
                    // A fault while evaluating the arguments above still belongs to the caller.
                    let cause = exit.diagnostic();
                    let origin = cause.source.as_ref().map(|s| s.path.display().to_string());
                    let message = format!(
                        "dependency returned no checked result ({} at {} bytes {}..{}): {}",
                        cause.code, origin.as_deref().unwrap_or(&n.text), cause.span.start,
                        cause.span.end, cause.message
                    );
                    Exit::Diagnostic(error("V0002", e.span, message).at(&env.source))
                })?
            }
            ExprKind::If(c, a, b) => self
                .eval_block(
                    if self.eval(c, env).await? == Bool(true) {
                        a
                    } else {
                        b
                    },
                    env.clone(),
                )
                .await?
                .unwrap(),
            ExprKind::Neg(a) => match self.eval(a, env).await? {
                Int(n) => Int(-n),
                Value::Number(n) => Value::Number(-n),
                Value::U32(n) => Value::U32(numeric::u32_sub(0, n)),
                Value::I32(n) => Value::I32(numeric::i32_sub(0, n)),
                Value::SourceTask(_) | Value::Callable(_)
                | Value::String(_) | Value::Bytes(_)
                | Value::Deque(_) | Value::Atom(_) | Value::Set(_) | Value::Map(_)
                | Value::Array(_)
                | Bool(_)
                | Value::Sender(_) | Value::ChannelToken(_) | Value::Spatial(_) | Value::Engine(_)
                | Value::Unit
                | Value::Aggregate(_) => unreachable!(),
            },
            ExprKind::BitNot(a) => match self.eval(a, env).await? {
                Value::I32(x) => Value::I32(!x),
                Value::U32(x) => Value::U32(!x),
                _ => unreachable!(),
            },
            ExprKind::Not(a) => Bool(self.eval(a, env).await? == Bool(false)),
            ExprKind::Bin(op, a, b) => {
                let x = self.eval(a, env).await?;
                if matches!(op, Op::And) && x == Bool(false)
                    || matches!(op, Op::Or) && x == Bool(true)
                {
                    return Ok(x);
                }
                let y = self.eval(b, env).await?;
                match op {
                    Op::Word(op) => x.word(*op, y),
                    Op::And | Op::Or => y,
                    Op::Eq => Bool(x == y),
                    Op::Ne => Bool(x != y),
                    Op::Lt | Op::Le | Op::Gt | Op::Ge => Bool(match (x, y) {
                        (Value::Bytes(a), Value::Bytes(b)) => compare(*op, a, b),
                        (a, b) => compare(*op, a.as_number(), b.as_number()),
                    }),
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
            let frame = Env {
                slots: HashMap::from([("n".into(), caller.clone())]),
                ..Env::default()
            };
            assert_eq!(
                frame
                    .task
                    .clone()
                    .run(&module, module.call_env(f, frame))
                    .unwrap_err()
                    .diagnostic()
                    .code,
                code
            );
            assert_eq!(caller.read(), Value::Int(value));
        }
    }
}
