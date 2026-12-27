#[path = "eval/callable.rs"]
pub(crate) mod callables;
pub(crate) mod camera;
mod channel;
mod datastore;
mod expr;
pub(crate) mod players;
mod provider;
mod scheduler;
mod shared;
mod stmt;
use super::*;
use scheduler::{Actions, Scope, Task};
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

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
    Atom(shared::Atom),
    Set(shared::Set),
    Sender(channel::Sender),
    ChannelToken(channel::Token),
    Engine(ModelInstance),
    Spatial(spatial::SpatialValue),
    Callable(Arc<FunctionValue>),
    Closure(Rc<ClosureValue>),
    Unit,
    Array(Vec<Value>),
    Map(Rc<maps::MapValue>),
    Aggregate(Rc<Aggregate>),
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
        // Widening a callable's effects changes its permitted uses, not its identity.
        Arc::ptr_eq(&self.module, &rhs.module) && self.symbol == rhs.symbol
    }
}
static NEXT_CLOSURE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Clone)]
pub struct ClosureValue {
    id: u64,
    module: Arc<()>,
    params: Vec<Name>,
    body: Block,
    captured: Vec<(String, Value)>,
    channels: HashMap<String, channel::Channel>,
    ty: Type,
}
impl std::fmt::Debug for ClosureValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClosureValue")
            .field("id", &self.id)
            .field("ty", &self.ty)
            .finish()
    }
}
impl PartialEq for ClosureValue {
    fn eq(&self, rhs: &Self) -> bool {
        self.id == rhs.id && Arc::ptr_eq(&self.module, &rhs.module)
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
    pub(super) fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }
    pub(super) fn is_tuple(&self) -> bool {
        matches!(self.ty, Type::Applied(_)) && self.name == "tuple"
    }
    pub(super) fn name(&self) -> &str {
        &self.name
    }
    pub fn fields(&self) -> &[(String, Value)] {
        &self.fields
    }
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
            Self::Callable(_) | Self::Closure(_) => f.write_str("<function>"),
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
                for b in bytes {
                    write!(f, "{b:02x}")?;
                }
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
            Self::Atom(_)
            | Self::Set(_)
            | Self::SourceTask(_)
            | Self::Sender(_)
            | Self::ChannelToken(_)
            | Self::Engine(_) => true,
            Self::Aggregate(v) => v.fields.iter().any(|(_, v)| v.contains_engine()),
            Self::Array(items) => items.iter().any(Self::contains_engine),
            Self::Map(m) => m.entries.iter().any(|(key, v)| {
                key.iter()
                    .any(|k| matches!(k, maps::Component::Instance(_)))
                    || v.contains_engine()
            }),
            _ => false,
        }
    }
    pub(super) fn luau_literal(&self, types: &[Applied]) -> String {
        match self {
            Self::Spatial(value) => value.luau_literal(),
            Self::Unit => "(true :: true)".into(),
            Self::Callable(v) => {
                let Type::Applied(id) = v.ty else {
                    unreachable!()
                };
                format!(
                    "seal(-{}, {{invoke = functions.f_{}, identity = {:?}}})",
                    id + 1,
                    v.symbol,
                    v.symbol
                )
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
                    .map(|x| {
                        let s = x.luau_literal(types);
                        if s == "nil" {
                            "present_none".into()
                        } else {
                            s
                        }
                    })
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
    fn into_number(self) -> f64 {
        match self {
            Self::Int(n) => n as f64,
            Self::Number(n) => n,
            Self::U32(n) => n.into(),
            Self::I32(n) => n.into(),
            Self::SourceTask(_)
            | Self::Sender(_)
            | Self::ChannelToken(_)
            | Self::Spatial(_)
            | Self::Engine(_)
            | Self::Callable(_)
            | Self::Closure(_)
            | Self::Unit
            | Self::String(_)
            | Self::Bytes(_)
            | Self::Array(_)
            | Self::Bool(_)
            | Self::Aggregate(_)
            | Self::Set(_)
            | Self::Atom(_)
            | Self::Map(_) => unreachable!(),
        }
    }

    pub(super) fn cmp_scalar(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(match (self, other) {
            (Self::Int(x), Self::Int(y)) => x.cmp(y),
            (Self::U32(x), Self::U32(y)) => x.cmp(y),
            (Self::I32(x), Self::I32(y)) => x.cmp(y),
            (Self::Number(x), Self::Number(y)) => x.total_cmp(y),
            (Self::String(x), Self::String(y)) => x.cmp(y),
            (Self::Bool(x), Self::Bool(y)) => x.cmp(y),
            (Self::Engine(x), Self::Engine(y)) => x.identity().cmp(&y.identity()),
            _ => return None,
        })
    }

    pub(super) fn valid(&self, ty: Type, module: &Module) -> bool {
        let valid_callable = |owner: &Arc<()>, actual: Type| {
            Arc::ptr_eq(&module.identity, owner)
                && Callable::of(actual, &module.applied)
                    .zip(Callable::of(ty, &module.applied))
                    .is_some_and(|(actual, target)| actual.compatible(&target).is_ok())
        };
        match (self, ty) {
            (Self::SourceTask(v), ty) => v.valid(module, ty),
            (Self::ChannelToken(token), Type::Owner(OwnerKind::Connection)) => {
                token.0.valid_connection(&module.identity)
            }
            (Self::ChannelToken(token), Type::Nominal(_)) => {
                token.0.valid_record(ty, &module.identity)
            }
            (Self::Sender(sender), _) => {
                sender.ty == ty && Arc::ptr_eq(&sender.module, &module.identity)
            }
            (Self::Spatial(v), Type::Spatial(k)) => v.valid(k),
            (Self::Engine(handle), Type::Engine(class)) => handle.valid(class),
            (Self::Unit, Type::Unit) => true,
            (Self::Callable(v), _) => valid_callable(&v.module, v.ty),
            (Self::Closure(v), _) => valid_callable(&v.module, v.ty),
            (Self::Array(items), Type::Applied(id)) => {
                matches!(module.applied[id],Applied::Array(t) if items.iter().all(|v|v.valid(t,module)))
            }
            (Self::Atom(v), _) => v.ty == ty && Arc::ptr_eq(&v.module, &module.identity),
            (Self::Set(v), _) => v.ty == ty && Arc::ptr_eq(&v.module, &module.identity),
            (Self::Map(v), _) => v.ty == ty && Arc::ptr_eq(&v.module, &module.identity),
            (Self::Aggregate(v), Type::Nominal(_) | Type::Applied(_)) => {
                v.ty == ty && Arc::ptr_eq(&module.identity, &v.module)
            }
            (Self::Int(n), Type::Int) => (-MAX_INT..=MAX_INT).contains(n),
            (Self::Number(n), Type::Refined(bounds)) => bounds.contains(*n),
            (Self::Number(n), Type::Number) => n.is_finite(),
            (Self::String(uri), Type::Asset(kind)) => module.assets.valid(kind, uri),
            (Self::String(_), Type::String)
            | (Self::Bytes(_), Type::Bytes)
            | (Self::Bool(_), Type::Bool)
            | (Self::I32(_), Type::I32)
            | (Self::U32(_), Type::U32) => true,
            _ => false,
        }
    }

    fn parse_typed(arg: &str, ty: Type) -> Option<Self> {
        if ty == Type::Bytes {
            let hex = arg.strip_prefix("0x")?;
            if !hex.bytes().all(|c| c.is_ascii_hexdigit()) || hex.len() % 2 != 0 {
                return None;
            }
            let bytes = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
                .collect::<Option<_>>()?;
            return Some(Self::Bytes(bytes));
        }
        if ty == Type::String {
            if !arg.starts_with('"') {
                return None;
            }
            let (s, end) = strings::literal(arg, 0).ok()?;
            return (end == arg.len()).then_some(Self::String(s));
        }
        if ty.is_number() {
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
            (a, b) if matches!(op, Op::Div) => {
                number_div(a.into_number(), b.into_number()).map(Number)
            }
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
// The verifier evaluates the target's assumptions separately. Every nested
// call must then satisfy its own preconditions, even in an advisory project.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Replay {
    #[default]
    Off,
    Target,
    Callee,
}

// Block scopes share existing places. New bindings remain local to the clone.
#[derive(Clone, Default)]
struct Env {
    checked_caller: bool,
    replay: Replay,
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
            current = &mut Rc::make_mut(v)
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
            replay: match self.replay {
                Replay::Off => Replay::Off,
                Replay::Target | Replay::Callee => Replay::Callee,
            },
            task: self.task.clone(),
            incoming: Vec::new(),
            scopes: HashMap::new(),
            slots: HashMap::new(),
            channels: HashMap::new(),
            drained: HashMap::new(),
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
    Return(Value),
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
            Self::Return(_) => unreachable!("return outside function"),
            Self::Cancelled => unreachable!("cancellation outside a task"),
            Self::Propagate(_) => unreachable!("checked try outside function"),
        }
    }
}
type Eval<T> = std::result::Result<T, Exit>;
type Evaluation<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = Eval<T>> + 'a>>;

// Evaluation recurses when a future is polled, including when a suspended
// task resumes. Keep the existing pinned future and check the current stack
// at that point, rather than only when constructing the future.
fn poll_with_stack<'a, T: 'a>(
    mut future: Evaluation<'a, T>,
) -> impl std::future::Future<Output = Eval<T>> + 'a {
    std::future::poll_fn(move |cx| with_stack(|| future.as_mut().poll(cx)))
}

impl Module {
    /// Calls to this label since the last trace drain, including calls that panicked.
    pub fn profile_calls(&self, label: &str) -> usize {
        self.profile_events
            .borrow()
            .iter()
            .filter(|(phase, name)| phase == "begin" && name == label)
            .count()
    }

    /// Drain the reference host's ordered marker trace. Each begin is one call.
    pub fn take_profile_events(&self) -> Vec<(String, String)> {
        self.profile_events.take()
    }

    fn aggregate(
        &self,
        ty: Type,
        name: &str,
        tag: Option<String>,
        fields: Vec<(String, Value)>,
    ) -> Value {
        Value::Aggregate(Rc::new(Aggregate {
            module: self.identity.clone(),
            name: name.into(),
            ty,
            tag,
            fields,
        }))
    }
    pub(super) fn variant_value(&self, ty: Type, tag: &str, payload: Option<Value>) -> Value {
        self.aggregate(
            ty,
            "",
            Some(tag.into()),
            payload.map(|v| ("0".into(), v)).into_iter().collect(),
        )
    }
    pub(crate) fn option_value(&self, ty: Type, payload: Option<Value>) -> Value {
        self.variant_value(ty, if payload.is_some() { "Some" } else { "None" }, payload)
    }
}

#[derive(Debug, Clone)]
pub struct TestOutcome {
    pub name: String,
    pub passed: bool,
    pub error: Option<Diagnostic>,
}

/// A checked test identity and its structured result. Property failures carry
/// the minimized typed arguments separately from the diagnostic.
#[derive(Debug)]
pub struct ReportedTest {
    pub index: usize,
    pub schedule: Option<schedule::Trace>,
    pub error: Option<Diagnostic>,
    pub inputs: Option<serde_json::Value>,
}

impl Module {
    fn run_one_test(
        &self,
        t: &Test,
        seed: u64,
        inputs: Option<&mut Option<serde_json::Value>>,
    ) -> Result<()> {
        if let Some(params) = &t.params {
            property::Cases::new(self, params, seed).check(self, t, seed, inputs, |args| {
                let mut env: Env = params
                    .iter()
                    .zip(args)
                    .map(|((n, _), v)| (n.text.clone(), v))
                    .collect();
                env.source.clone_from(&t.source);
                env.task
                    .clone()
                    .run(self, self.eval_block(&t.body, env))
                    .map(|_| ())
                    .map_err(|exit| exit.diagnostic().at(&t.source))
            })?;
            return Ok(());
        }
        let env = Env {
            source: t.source.clone(),
            ..Env::default()
        };
        let run = || env.task.clone().run(self, self.eval_block(&t.body, env));
        let result = if let Some(config) = &t.providers {
            self.with_providers(config, run)
        } else {
            // Each case starts at the configured model time. A failed
            // case or even overflow must not change a sibling's baseline.
            let initial = self.model_services.borrow().clock_seconds;
            let outcome = run();
            self.model_services.borrow_mut().clock_seconds = initial;
            outcome
        };
        result.map_err(|exit| {
            let mut d = exit.diagnostic();
            if inputs.is_none() {
                d.message = format!("test {:?}: {}", t.name.text, d.message);
            }
            d.at(&t.source)
        })?;
        Ok(())
    }

    pub fn run_tests_filtered(&self, seed: u64, filter: Option<&str>) -> Vec<TestOutcome> {
        self.selected_tests(filter, false)
            .map(|(_, t)| {
                let error = self.run_one_test(t, seed, None).err();
                TestOutcome {
                    name: t.name.text.clone(),
                    passed: error.is_none(),
                    error,
                }
            })
            .collect()
    }

    pub fn run_selected_tests(
        &self,
        seed: u64,
        filter: Option<&str>,
        root_only: bool,
    ) -> Vec<ReportedTest> {
        self.run_test_plan(
            seed,
            TestPlan {
                filter,
                root_only,
                ..TestPlan::default()
            },
        )
    }

    pub fn run_test_plan(&self, seed: u64, plan: TestPlan<'_>) -> Vec<ReportedTest> {
        let run = || {
            self.planned_tests(plan)
                .map(|(index, t)| {
                    let mut inputs = None;
                    let prior = self
                        .test_schedule
                        .replace(plan.schedule.map(|s| s.driver()));
                    let error = self.run_one_test(t, seed, Some(&mut inputs)).err();
                    let schedule = self.test_schedule.replace(prior).map(|d| d.finish());
                    ReportedTest {
                        index,
                        schedule,
                        error,
                        inputs,
                    }
                })
                .collect()
        };
        if plan.schedule.is_some() {
            self.with_test_host(None, run)
        } else {
            run()
        }
    }
}

impl Module {
    pub fn test_count(&self) -> usize {
        self.tests.len()
    }
    pub fn run_tests(&self) -> Result<()> {
        self.run_tests_with_seed(property::DEFAULT_PROPERTY_SEED)
    }
    pub fn run_tests_with_seed(&self, seed: u64) -> Result<()> {
        for t in &self.tests {
            self.run_one_test(t, seed, None)?;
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
            return Err(error(
                "E0301",
                f.name.span,
                "command entry must consume its owned result",
            )
            .at(&f.source));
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
        if f.type_params > 0 {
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
        env.replay = Replay::Target;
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
        self.aggregate(
            ty,
            "tuple",
            None,
            items
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
        )
    }
    pub(crate) fn model_record(&self, decl: &Declaration, fields: Vec<(String, Value)>) -> Value {
        self.model_nominal(decl, None, fields)
    }
    pub(crate) fn model_nominal(
        &self,
        decl: &Declaration,
        tag: Option<String>,
        mut fields: Vec<(String, Value)>,
    ) -> Value {
        if tag.is_none() {
            fields.sort_by(|a, b| a.0.cmp(&b.0));
        }
        self.aggregate(decl.id, &decl.name.text, tag, fields)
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
