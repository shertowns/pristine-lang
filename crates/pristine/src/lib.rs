//! Single-module pure compiler. Only a checked module can be executed or emitted.
pub mod effects;
use effects::{Context, Contract as EffectContract, Effect, Effects};
pub mod bindings;
mod constants;
mod contracts;
pub use contracts::AssetKind;
mod resource;
pub use resource::{Counts as ResourceCounts, OwnerKind};
mod callable;
use callable::{Callable, SignalOp};
mod engine;
mod engine_model;
mod ordered;
mod providers;
pub mod spatial;
pub use engine::HandleClass;
pub use engine_model::ModelInstance;

#[derive(Clone, Copy, Debug)]
pub enum ModelPlayerEvent {
    Added,
    Removing,
}
mod analytics;
mod channels;
mod check;
pub use check::diagnostics::DiagnosticFacts;
mod emit;
mod eval;
pub mod explore;
mod failure;
mod generic;
mod json_codec;
pub mod lint;
mod maps;
mod nominal;
pub mod numeric;
pub mod parallel;
mod quantity;
pub mod release_checks;
mod remote;
pub mod schedule;
mod specialize;
pub use quantity::Bounds;
mod parse;
mod strings;
pub mod tasks;
use nominal::*;
pub mod placement;
pub mod project;
use project::SourceFile;
use std::sync::Arc;
pub mod init;
pub mod sourcemap;
pub mod verify;
pub use sourcemap::{SourceEntry, SourceMap};

mod property;
mod test_runner;
pub use eval::{camera::ModelCamera, ReportedTest, TestOutcome, Value};
pub use numeric::MAX_INT;
pub use property::DEFAULT_PROPERTY_SEED;
pub use test_runner::{TestCase, TestDependencies, TestPlan};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub code: &'static str,
    pub source: Option<Arc<SourceFile>>,
    pub span: Span,
    pub message: String,
    pub attached: Vec<Diagnostic>,
    pub peers: Vec<Diagnostic>,
    pub facts: Option<Box<DiagnosticFacts>>,
}
fn error(code: &'static str, span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        source: None,
        attached: Vec::new(),
        peers: Vec::new(),
        facts: None,
        code,
        span,
        message: message.into(),
    }
}

/// Find the closest candidate within edit distance 2 (case-insensitive tie-break).
pub(crate) fn suggest<'a>(
    needle: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    if needle.is_empty() {
        return None;
    }
    let needle_low = needle.to_ascii_lowercase();
    let max_dist = (needle.len() / 2).clamp(1, 2);
    let mut best: Option<(&'a str, usize)> = None;
    for cand in candidates {
        if cand == needle || cand.is_empty() {
            continue;
        }
        let cand_low = cand.to_ascii_lowercase();
        if cand_low == needle_low {
            return Some(cand);
        }
        if needle_low.len().abs_diff(cand_low.len()) > max_dist {
            continue;
        }
        let d = edit_distance(&needle_low, &cand_low);
        if d <= max_dist && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((cand, d));
        }
    }
    best.map(|(c, _)| c)
}

pub(crate) fn with_hint(base: impl Into<String>, hint: Option<&str>) -> String {
    let mut msg = base.into();
    if let Some(h) = hint {
        msg.push_str(&format!(" (did you mean '{h}'?)"));
    }
    msg
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}
type Result<T> = std::result::Result<T, Diagnostic>;

// Recursive passes also run on the caller's thread through the library
// API. A debug checker frame can be large even for an ordinary UI chain.
// Grow only near the end of the current stack, without moving thread-local
// state or requiring an embedding application to configure its threads.
#[inline]
fn with_stack<T>(operation: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(1024 * 1024, 16 * 1024 * 1024, operation)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Ui(UiType),
    Asset(AssetKind),
    Realm(RealmType),
    Owner(OwnerKind),
    Engine(HandleClass),
    Roblox(bindings::native::NativeType),
    Spatial(spatial::Kind),
    Unit,
    Param(u8),
    Applied(usize),
    Nominal(usize),
    Int,
    Number,
    Refined(Bounds),
    I32,
    U32,
    Bool,
    String,
    Bytes,
}
#[derive(Clone, PartialEq, Eq, Debug)]
enum Applied {
    Completion(Type),
    Admission(Type), // accepted completion type
    Outcome(Type),
    Endpoint(channels::Kind, Type, bool),
    Callable(Callable),
    Atom(Type),
    Set(Type),
    Array(Type),
    Map(Type, Type),
    Tuple(Vec<Type>),
    Option(Type),
    Result(Type, Type),
}
impl Applied {
    fn for_each_argument(&self, mut visit: impl FnMut(Type)) {
        match self {
            Self::Completion(t)
            | Self::Admission(t)
            | Self::Outcome(t)
            | Self::Endpoint(_, t, _)
            | Self::Atom(t)
            | Self::Set(t)
            | Self::Array(t)
            | Self::Option(t) => visit(*t),
            Self::Map(k, v) | Self::Result(k, v) => {
                visit(*k);
                visit(*v);
            }
            Self::Tuple(fields) => fields.iter().copied().for_each(visit),
            Self::Callable(c) => {
                visit(c.result);
                c.params.iter().copied().for_each(visit);
            }
        }
    }

    // Arrays require recursive Luau types, host guards and snapshots.
    // Count arrays along each path through the resolved type, even if an
    // alias, tuple or other constructor separates two array levels.
    fn check_array_depth(ty: Type, types: &[Self], span: Span) -> Result<()> {
        const LIMIT: usize = 64;
        // Interning always adds children first. A smaller id cannot have
        // enough distinct descendants to exceed the limit.
        let Type::Applied(root) = ty else {
            return Ok(());
        };
        if root < LIMIT {
            return Ok(());
        }
        let mut pending = vec![(root, 0)];
        let mut seen = std::collections::HashMap::new();
        while let Some((id, depth)) = pending.pop() {
            if id + depth < LIMIT || seen.get(&id).is_some_and(|&prev| prev >= depth) {
                continue;
            }
            // Shared subtrees only need revisiting along a deeper path.
            seen.insert(id, depth);
            let shape = &types[id];
            let next = depth + usize::from(matches!(shape, Self::Array(_)));
            if next > LIMIT {
                return Err(error(
                    "E0302",
                    span,
                    "array nesting exceeds 64 levels for Luau; use a flat array with indices",
                ));
            }
            shape.for_each_argument(|child| {
                if let Type::Applied(i) = child {
                    pending.push((i, next));
                }
            });
        }
        Ok(())
    }

    fn intern(types: &mut Vec<Self>, shape: Self) -> Type {
        let id = types.iter().position(|t| *t == shape).unwrap_or_else(|| {
            types.push(shape);
            types.len() - 1
        });
        Type::Applied(id)
    }
    fn of(ty: Type, types: &[Self]) -> Option<Self> {
        if let Type::Applied(id) = ty {
            Some(types[id].clone())
        } else {
            None
        }
    }
    fn boxed(&self, types: &[Self]) -> bool {
        matches!(self, Self::Option(inner) if matches!(Self::of(*inner, types), Some(Self::Option(_))))
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UiType {
    Builder,
    View,
    Surface,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RealmType {
    Lifetime,
    AppScope,
    Spawner(u16),
    Work,
    Panic,
}

#[derive(Clone, Debug)]
enum RealmExpr {
    Spawner(Name),
    Submit(Box<Expr>, Block, bool, Vec<Name>),
    Register(Block),
    Await(Box<Expr>),
    Dispose(Box<Expr>),
}

impl Type {
    fn luau(self) -> String {
        match self {
            Self::Owner(_) => "any",
            Self::Ui(_) | Self::Realm(_) => "any",
            Self::Spatial(_) => "{number}",
            Self::Engine(_) => "EngineHandle",
            Self::Roblox(_) => "any",
            Self::Asset(kind) => kind.name(),
            Self::Unit => "true",
            Self::Param(i) => return format!("P{i}"),
            Self::Int | Self::Number | Self::Refined(_) | Self::I32 | Self::U32 => "number",
            Self::String | Self::Bytes => "string",
            Self::Bool => "boolean",
            Self::Applied(id) => return format!("G_{id}"),
            Self::Nominal(id) => return format!("T_{id}"),
        }
        .into()
    }
}
#[derive(Debug, Clone)]
struct Name {
    text: String,
    span: Span,
}
#[derive(Debug, Clone, Copy)]
enum WordOp {
    And,
    Or,
    Xor,
    Shl,
    Shr,
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Word(WordOp),
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}
impl Op {
    pub(crate) fn flip_comparison(self) -> Option<Self> {
        Some(match self {
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
            Self::Eq => Self::Eq,
            Self::Ne => Self::Ne,
            _ => return None,
        })
    }
}
#[derive(Debug, Clone)]
enum ExprKind {
    RobloxEnum(spatial::Kind, i32),
    ProfileScope(Box<Expr>, Box<Expr>),
    Scene(contracts::Scene),
    Asset(AssetKind, String, String),
    ConstructionBound(Bounds, String, Box<Expr>),
    NumericUnary(numeric::Unary, Box<Expr>),
    MathOp(numeric::MathOp, Vec<Expr>),
    StringOp(strings::Op, Vec<Expr>),
    JsonEncode(Box<Expr>),
    JsonDecode(Type, Span, Box<Expr>, bool),
    Sleep(Box<Expr>),
    UiBuilder,
    RemoteSend(Name, Type, Box<Expr>),
    RemoteEvent(Name, Type, remote::Op, Vec<Expr>),
    LoopExit(bool),
    Return(Option<Box<Expr>>),
    Realm(RealmExpr),
    Unit,
    Engine(engine::Operation, Vec<Expr>),
    Parallel(parallel::Op, Vec<Expr>),
    EventHandler(Vec<Name>, Block),
    Closure(Vec<Name>, Block),
    TransferredToken(Name, Name),
    ClosePayload(Name),
    CheckedPayload(Box<Expr>),
    MoveField(Name),
    PackRecord(Type, Vec<(Name, Expr)>),
    MoveRecord(Name),
    ReleaseRecord(Name),
    OwnerMapNew,
    OwnerMapContains(Name, Box<Expr>, maps::KeyPaths),
    OwnerMapOp(
        Name,
        maps::OwnerOp,
        Box<Expr>,
        maps::KeyPaths,
        Option<Box<Expr>>,
        Option<Box<Expr>>,
    ),
    ChannelArg(Name),
    ChannelOp(Name, channels::Op, Vec<Expr>),
    FunctionValue(Name),
    Rebind(Box<Expr>),
    Invoke(Box<Expr>, Vec<Expr>),
    Method(Box<Expr>, Name, Vec<Expr>),
    Signal(Name, SignalOp, Type, Vec<Expr>),
    Array(Vec<Expr>),
    ArrayRepeat(Box<Expr>, Box<Expr>),
    Instantiate(Name, Vec<(Type, Span)>, Span, Vec<Expr>),
    ExtractOption(Box<Expr>),
    Atom(Option<Type>, Box<Expr>),
    InoutTransform(Name),
    EmptySet,
    Transform(Name, Box<Expr>),
    EmptyMap,
    MapGet(Box<Expr>, Box<Expr>, maps::KeyPaths),
    MapOptionGet(Box<Expr>, Box<Expr>, maps::KeyPaths),
    MapContains(Box<Expr>, Box<Expr>, maps::KeyPaths),
    ArrayGet(Box<Expr>, Box<Expr>),
    Tuple(Vec<Expr>),
    Inout(Place),
    Variant(Name, Vec<Expr>),
    Try(Box<Expr>),
    Construct(
        Type,
        Option<Name>,
        Vec<(Option<Name>, Expr)>,
        Option<Box<Expr>>,
    ),
    Field(Box<Expr>, Name),
    RobloxPropertyRead(Box<Expr>, HandleClass, bindings::properties::PropertyId),
    RobloxPropertyWrite(
        Box<Expr>,
        HandleClass,
        bindings::properties::PropertyId,
        Box<Expr>,
    ),
    Match(Box<Expr>, Vec<Arm>),
    Int(i64),
    Number(f64),
    Bool(bool),
    String(String),
    Name(Name),
    Call(Name, Vec<Expr>),
    Bracket(Name, Vec<Expr>),
    Primitive(failure::Primitive, Vec<Expr>),
    IfLet(Name, Box<Expr>, Block, Block),
    Default(Box<Expr>, Box<Expr>),
    OptionBlock(Box<Expr>),
    Block(Block),
    BitNot(Box<Expr>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    If(Box<Expr>, Block, Block),
}
#[derive(Debug, Clone)]
struct Expr {
    kind: ExprKind,
    span: Span,
    ty: Option<Type>,
}
#[derive(Clone, Debug)]
struct Place {
    root: Name,
    fields: Vec<Name>,
}
impl Place {
    pub(crate) fn key(&self) -> String {
        let mut out = self.root.text.clone();
        for f in &self.fields {
            out.push('.');
            out.push_str(&f.text);
        }
        out
    }
    fn overlaps(&self, other: &Self) -> bool {
        self.root.text == other.root.text
            && self
                .fields
                .iter()
                .zip(&other.fields)
                .all(|(a, b)| a.text == b.text)
    }
    fn from_expr(expr: &Expr) -> Option<Self> {
        match &expr.kind {
            ExprKind::Name(n) => Some(Self {
                root: n.clone(),
                fields: Vec::new(),
            }),
            ExprKind::Field(base, field) => {
                let mut place = Self::from_expr(base)?;
                place.fields.push(field.clone());
                Some(place)
            }
            _ => None,
        }
    }
}
#[derive(Debug, Clone)]
enum Statement {
    Channel(Name, Name, Type, bool),
    SenderCopy(Name, Name),
    MoveEndpoint(Name, Name),
    PayloadLet(Name, Expr),
    UnpackRecord(Type, Vec<(Name, Name)>, Name),
    DrainOwnerMap(Name, Name),
    ForOwnerMap(Option<Name>, Name, Name, Block),
    FinishQueue(Name, Name, bool),
    ForArray(Name, Expr, Block),
    ForSet(Name, Expr, Block, Option<maps::KeyPaths>),
    ForMap(Name, Name, Expr, Block),
    ForRange(Name, Expr, Expr, Block),
    WhileBounded(Expr, Expr, Block),
    ForReceiver(Name, Name, Block),
    ForDrained(Name, Name, Block),
    OpenScope(Name, OwnerKind, Option<(Name, Vec<Expr>)>),
    Own(Name, Name),
    MoveOwner(Name, Name),
    PassOwner(Name, Name),
    Spawn(Name, Block, Vec<Name>),
    Branch(Name, Block, Vec<Name>),
    Group {
        race: bool,
        arms: Vec<(Block, Vec<Name>)>,
        bindings: Vec<Name>,
        hint: Option<Type>,
        types: Vec<Type>,
    },
    Drain(Name, bool), // true for close, false for join
    Defer(Span, Block, bool),
    MapSet(Place, Expr, Expr, maps::KeyPaths),
    MapRemove(Place, Expr, maps::KeyPaths),
    IndexSet(Place, Expr, Expr),
    ArraySet(Place, Expr, Expr),
    Let(Name, Option<Type>, Expr),
    LetTuple(Vec<Name>, Expr),
    Var(Name, Option<Type>, Expr),
    Assign(Place, Expr),
    Discard(Expr),
    If(Option<Name>, Expr, Block, Block),
    Assert(Expr),
}
#[derive(Debug, Clone)]
struct Block {
    statements: Vec<Statement>,
    value: Option<Box<Expr>>,
    span: Span,
}

#[derive(Clone, Copy)]
pub(crate) enum AstChild<'a> {
    Expr(&'a Expr),
    Block(&'a Block),
}

#[derive(Clone, Copy)]
pub(crate) enum AstNode<'a> {
    Stmt(&'a Statement),
    Expr(&'a Expr),
}

impl Expr {
    pub(crate) fn try_for_each_child<'a, B>(
        &'a self,
        mut f: impl FnMut(AstChild<'a>) -> std::ops::ControlFlow<B>,
    ) -> std::ops::ControlFlow<B> {
        use ExprKind::*;
        match &self.kind {
            RobloxEnum(..)
            | Scene(_)
            | Asset(..)
            | UiBuilder
            | LoopExit(_)
            | Return(None)
            | Unit
            | TransferredToken(..)
            | ClosePayload(_)
            | MoveField(_)
            | MoveRecord(_)
            | ReleaseRecord(_)
            | OwnerMapNew
            | ChannelArg(_)
            | FunctionValue(_)
            | InoutTransform(_)
            | EmptySet
            | EmptyMap
            | Inout(_)
            | Int(_)
            | Number(_)
            | Bool(_)
            | String(_)
            | Name(_)
            | Realm(RealmExpr::Spawner(_)) => {}
            ConstructionBound(_, _, x)
            | NumericUnary(_, x)
            | JsonEncode(x)
            | JsonDecode(_, _, x, _)
            | Sleep(x)
            | RemoteSend(_, _, x)
            | Return(Some(x))
            | CheckedPayload(x)
            | Rebind(x)
            | ExtractOption(x)
            | Atom(_, x)
            | Transform(_, x)
            | Try(x)
            | Field(x, _)
            | RobloxPropertyRead(x, ..)
            | OptionBlock(x)
            | BitNot(x)
            | Neg(x)
            | Not(x)
            | OwnerMapContains(_, x, _)
            | Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => {
                f(AstChild::Expr(x))?;
            }
            ProfileScope(a, b)
            | ArrayRepeat(a, b)
            | MapGet(a, b, _)
            | MapOptionGet(a, b, _)
            | MapContains(a, b, _)
            | ArrayGet(a, b)
            | RobloxPropertyWrite(a, _, _, b)
            | Default(a, b)
            | Bin(_, a, b) => {
                f(AstChild::Expr(a))?;
                f(AstChild::Expr(b))?;
            }
            MathOp(_, xs)
            | StringOp(_, xs)
            | RemoteEvent(_, _, _, xs)
            | Engine(_, xs)
            | Parallel(_, xs)
            | ChannelOp(_, _, xs)
            | Signal(_, _, _, xs)
            | Array(xs)
            | Instantiate(_, _, _, xs)
            | Tuple(xs)
            | Variant(_, xs)
            | Call(_, xs)
            | Bracket(_, xs)
            | Primitive(_, xs) => {
                for x in xs {
                    f(AstChild::Expr(x))?;
                }
            }
            Invoke(base, args) | Method(base, _, args) => {
                f(AstChild::Expr(base))?;
                for a in args {
                    f(AstChild::Expr(a))?;
                }
            }
            PackRecord(_, fields) => {
                for (_, v) in fields {
                    f(AstChild::Expr(v))?;
                }
            }
            Construct(_, _, fields, base) => {
                for (_, v) in fields {
                    f(AstChild::Expr(v))?;
                }
                if let Some(b) = base {
                    f(AstChild::Expr(b))?;
                }
            }
            OwnerMapOp(_, _, k, _, input, limit) => {
                f(AstChild::Expr(k))?;
                if let Some(v) = input {
                    f(AstChild::Expr(v))?;
                }
                if let Some(v) = limit {
                    f(AstChild::Expr(v))?;
                }
            }
            EventHandler(_, b) | Closure(_, b) | Block(b) | Realm(RealmExpr::Register(b)) => {
                f(AstChild::Block(b))?;
            }
            Realm(RealmExpr::Submit(owner, body, _, _)) => {
                f(AstChild::Expr(owner))?;
                f(AstChild::Block(body))?;
            }
            If(c, a, b) | IfLet(_, c, a, b) => {
                f(AstChild::Expr(c))?;
                f(AstChild::Block(a))?;
                f(AstChild::Block(b))?;
            }
            Match(v, arms) => {
                f(AstChild::Expr(v))?;
                for arm in arms {
                    f(AstChild::Block(&arm.body))?;
                }
            }
        }
        std::ops::ControlFlow::Continue(())
    }

    pub(crate) fn for_each_child<'a>(&'a self, mut f: impl FnMut(AstChild<'a>)) {
        let _ = self.try_for_each_child(|c| {
            f(c);
            std::ops::ControlFlow::<()>::Continue(())
        });
    }

    pub(crate) fn try_walk<'a, B>(
        &'a self,
        mut f: impl FnMut(AstNode<'a>) -> std::ops::ControlFlow<B>,
    ) -> std::ops::ControlFlow<B> {
        self.try_walk_ref(&mut f)
    }

    fn try_walk_ref<'a, B>(
        &'a self,
        f: &mut impl FnMut(AstNode<'a>) -> std::ops::ControlFlow<B>,
    ) -> std::ops::ControlFlow<B> {
        f(AstNode::Expr(self))?;
        self.try_for_each_child(|child| match child {
            AstChild::Expr(e) => e.try_walk_ref(f),
            AstChild::Block(b) => b.try_walk_ref(f),
        })
    }

    pub(crate) fn walk<'a>(&'a self, mut f: impl FnMut(AstNode<'a>)) {
        let _ = self.try_walk_ref(&mut |n| {
            f(n);
            std::ops::ControlFlow::<()>::Continue(())
        });
    }
}

impl Statement {
    pub(crate) fn try_for_each_child<'a, B>(
        &'a self,
        mut f: impl FnMut(AstChild<'a>) -> std::ops::ControlFlow<B>,
    ) -> std::ops::ControlFlow<B> {
        match self {
            Self::Channel(..)
            | Self::SenderCopy(..)
            | Self::MoveEndpoint(..)
            | Self::UnpackRecord(..)
            | Self::DrainOwnerMap(..)
            | Self::FinishQueue(..)
            | Self::Own(..)
            | Self::MoveOwner(..)
            | Self::PassOwner(..)
            | Self::Drain(..) => {}
            Self::PayloadLet(_, e)
            | Self::MapRemove(_, e, _)
            | Self::Let(_, _, e)
            | Self::LetTuple(_, e)
            | Self::Var(_, _, e)
            | Self::Assign(_, e)
            | Self::Discard(e)
            | Self::Assert(e) => {
                f(AstChild::Expr(e))?;
            }
            Self::MapSet(_, a, b, _) | Self::IndexSet(_, a, b) | Self::ArraySet(_, a, b) => {
                f(AstChild::Expr(a))?;
                f(AstChild::Expr(b))?;
            }
            Self::OpenScope(_, _, cleanup) => {
                if let Some((_, args)) = cleanup {
                    for a in args {
                        f(AstChild::Expr(a))?;
                    }
                }
            }
            Self::ForOwnerMap(_, _, _, body)
            | Self::ForReceiver(_, _, body)
            | Self::ForDrained(_, _, body)
            | Self::Spawn(_, body, _)
            | Self::Branch(_, body, _)
            | Self::Defer(_, body, _) => {
                f(AstChild::Block(body))?;
            }
            Self::Group { arms, .. } => {
                for (arm, _) in arms {
                    f(AstChild::Block(arm))?;
                }
            }
            Self::ForArray(_, src, body)
            | Self::ForSet(_, src, body, _)
            | Self::ForMap(_, _, src, body) => {
                f(AstChild::Expr(src))?;
                f(AstChild::Block(body))?;
            }
            Self::ForRange(_, a, b, body) | Self::WhileBounded(a, b, body) => {
                f(AstChild::Expr(a))?;
                f(AstChild::Expr(b))?;
                f(AstChild::Block(body))?;
            }
            Self::If(_, c, a, b) => {
                f(AstChild::Expr(c))?;
                f(AstChild::Block(a))?;
                f(AstChild::Block(b))?;
            }
        }
        std::ops::ControlFlow::Continue(())
    }

    pub(crate) fn for_each_child<'a>(&'a self, mut f: impl FnMut(AstChild<'a>)) {
        let _ = self.try_for_each_child(|c| {
            f(c);
            std::ops::ControlFlow::<()>::Continue(())
        });
    }

    fn try_walk_ref<'a, B>(
        &'a self,
        f: &mut impl FnMut(AstNode<'a>) -> std::ops::ControlFlow<B>,
    ) -> std::ops::ControlFlow<B> {
        f(AstNode::Stmt(self))?;
        self.try_for_each_child(|child| match child {
            AstChild::Expr(e) => e.try_walk_ref(f),
            AstChild::Block(b) => b.try_walk_ref(f),
        })
    }
}

impl Block {
    pub(crate) fn try_for_each_child<'a, B>(
        &'a self,
        mut f: impl FnMut(AstNode<'a>) -> std::ops::ControlFlow<B>,
    ) -> std::ops::ControlFlow<B> {
        for s in &self.statements {
            f(AstNode::Stmt(s))?;
        }
        if let Some(v) = &self.value {
            f(AstNode::Expr(v))?;
        }
        std::ops::ControlFlow::Continue(())
    }

    pub(crate) fn try_walk<'a, B>(
        &'a self,
        mut f: impl FnMut(AstNode<'a>) -> std::ops::ControlFlow<B>,
    ) -> std::ops::ControlFlow<B> {
        self.try_walk_ref(&mut f)
    }

    fn try_walk_ref<'a, B>(
        &'a self,
        f: &mut impl FnMut(AstNode<'a>) -> std::ops::ControlFlow<B>,
    ) -> std::ops::ControlFlow<B> {
        for s in &self.statements {
            s.try_walk_ref(f)?;
        }
        if let Some(v) = &self.value {
            v.try_walk_ref(f)?;
        }
        std::ops::ControlFlow::Continue(())
    }

    pub(crate) fn walk<'a>(&'a self, mut f: impl FnMut(AstNode<'a>)) {
        let _ = self.try_walk_ref(&mut |n| {
            f(n);
            std::ops::ControlFlow::<()>::Continue(())
        });
    }
}
#[derive(Debug, Clone, Copy)]
enum Emission {
    // Standalone source files retain their private entry points.
    Always,
    // Authored dependency exports are also entry points in linked modules.
    Linked,
    // Private package helpers, bundled functions and generated instances.
    OnUse,
}

#[derive(Debug, Clone)]
struct Function {
    references: Vec<(Span, String)>,
    emission: Emission,
    deinit: bool,
    acquires: bool,
    explicit_authority: bool,
    bounds: Vec<Option<Type>>,
    data_bounds: generic::DataBounds,
    type_params: u8,
    specialize: bool,
    source: Option<Arc<SourceFile>>,
    public: bool,
    name: Name,
    params: Vec<(Name, Type)>,
    inout: Vec<bool>,
    result: Type,
    requires: Vec<Expr>,
    ensures: Vec<Expr>,
    propagates: bool,
    early_returns: bool,
    guard_arguments: bool,
    checked_entry: bool,
    checked_return: bool,
    snapshots: Vec<Place>,
    effects: EffectContract,
    body: Block,
}
impl Function {
    fn new(name: Name, body: Block) -> Self {
        Self {
            references: Vec::new(),
            emission: Emission::Always,
            deinit: false,
            acquires: false,
            explicit_authority: false,
            bounds: Vec::new(),
            data_bounds: generic::DataBounds::default(),
            type_params: 0,
            specialize: false,
            source: None,
            public: false,
            name,
            params: Vec::new(),
            inout: Vec::new(),
            result: Type::Unit,
            requires: Vec::new(),
            ensures: Vec::new(),
            propagates: false,
            early_returns: false,
            guard_arguments: false,
            checked_entry: false,
            checked_return: false,
            snapshots: Vec::new(),
            effects: EffectContract::default(),
            body,
        }
    }
}
#[derive(Debug)]
struct Test {
    providers: Option<providers::Providers>,
    params: Option<Vec<(Name, Type)>>,
    source: Option<Arc<SourceFile>>,
    name: Name,
    body: Block,
}
#[derive(Default)]
pub struct Module {
    constants: Vec<constants::Constant>,
    leading_minus_refs: std::collections::HashSet<usize>,
    generated_sources: std::collections::BTreeMap<std::path::PathBuf, project::GeneratedSource>,
    source_routes: std::collections::BTreeMap<std::path::PathBuf, String>,
    has_asset_types: bool,
    assets: contracts::Assets,
    release: bool,
    remotes: Vec<remote::Remote>,
    remote_uses: std::collections::BTreeSet<String>,
    remote_targets: std::cell::RefCell<Vec<(String, ModelInstance, Vec<u8>)>>,
    remote_outbox: std::cell::RefCell<Vec<(String, Vec<u8>)>>,
    root_realm: packages::Realm,
    transport_realm: Option<packages::Realm>,
    proof_inputs: verify::cache::Inputs,
    proof_assumptions: std::collections::BTreeMap<String, Vec<verify::ReturnAssumption>>,
    player_handlers: std::cell::RefCell<eval::players::Handlers>,
    analytics_events: std::cell::RefCell<Vec<(i64, String, f64)>>,
    features: engine::Features,
    test_features: engine::Features,
    model_blockcast: std::cell::RefCell<Option<Box<spatial::QueryHost>>>,
    model_scene: std::cell::RefCell<Option<ModelInstance>>,
    profile_events: std::cell::RefCell<Vec<(String, String)>>,
    gameplay_seeds: std::cell::RefCell<std::collections::VecDeque<i64>>,
    model_players: std::cell::RefCell<Vec<ModelInstance>>,
    model_services: std::cell::RefCell<engine_model::ModelServices>,
    resource_counts: std::cell::RefCell<std::collections::BTreeMap<String, resource::Counts>>,
    initializers: std::collections::BTreeMap<std::path::PathBuf, String>,
    has_realm: bool,
    signal_handlers:
        std::cell::RefCell<std::collections::HashMap<String, eval::callables::SignalState>>,
    map_keys: Vec<(Type, Span)>,
    shared_types: Vec<(Type, Span, generic::DataBounds)>,
    declared_types: std::collections::HashMap<String, project::TypeBinding>,
    imported_enums: std::collections::HashMap<String, usize>,
    identity: Arc<()>,
    applied: Vec<Applied>,
    declarations: Vec<Declaration>,
    project: bool,
    functions: Vec<Function>,
    // Generic source declarations and the (possibly empty) range of concrete
    // bodies replacing each declaration in functions, in source order.
    templates: Vec<(std::ops::Range<usize>, Function)>,
    test_schedule: std::cell::RefCell<Option<schedule::Driver>>,
    model_budget: std::cell::Cell<Option<usize>>,
    models: Vec<explore::Model>,
    tests: Vec<Test>,
    test_sources: Vec<test_runner::Source>,
    order: Vec<usize>,
}

impl Module {
    fn has_enum_binding(&self, name: &str) -> bool {
        self.imported_enums.contains_key(name)
            || matches!(
                self.declared_types.get(name),
                Some(project::TypeBinding::Enum(_))
            )
    }

    // A package export becomes a host entry only in the root. Resolve this
    // after collecting function-value uses in all importing packages.
    fn set_argument_guards(&mut self, address_taken: &std::collections::HashSet<String>) {
        for f in &mut self.functions {
            f.guard_arguments = f.public || address_taken.contains(&f.name.text);
        }
    }

    fn source_functions(&self) -> impl Iterator<Item = &Function> {
        let mut templates = self.templates.iter().peekable();
        let mut next = 0;
        std::iter::from_fn(move || {
            if templates
                .peek()
                .is_some_and(|(range, _)| range.start == next)
            {
                let (range, template) = templates.next().unwrap();
                next = range.end;
                return Some(template);
            }
            let f = self.functions.get(next)?;
            next += 1;
            Some(f)
        })
    }

    /// Test and property names in execution order, before CLI filtering.
    pub fn test_names(&self) -> impl Iterator<Item = &str> {
        self.tests.iter().map(|test| test.name.text.as_str())
    }

    /// The root package chooses the profile. Explicit emission options override it.
    pub fn default_emit_options(&self, optimize: Option<u8>) -> EmitOptions {
        if self.release {
            let mut options = EmitOptions::release();
            options.optimize = optimize.or(options.optimize);
            options
        } else {
            EmitOptions::dev(optimize)
        }
    }
}

pub fn compile(source: &str) -> Result<Module> {
    compile_source(source, None)
}

fn compile_source(source: &str, file: Option<&SourceFile>) -> Result<Module> {
    let (mut module, imports) =
        parse::module_at(source, 0, 0, Vec::new(), &Default::default(), file)?;
    if let Some((alias, _)) = imports.first() {
        return Err(error(
            "E0401",
            alias.span,
            "imports require a project directory",
        ));
    }
    module.assets = contracts::Assets::resolve(&mut module, None)?;
    let address_taken = check::module(
        &mut module,
        Default::default(),
        Default::default(),
        "",
        &[],
        None,
        packages::Realm::Shared,
        file,
        &mut Default::default(),
    )?;
    module.set_argument_guards(&address_taken);
    specialize::lower(&mut module)?;
    module.proof_inputs.add(b"standalone");
    module.proof_inputs.add(source.as_bytes());
    Ok(module)
}
pub use emit::{EmitOptions, EmitTarget};
pub mod packages;
