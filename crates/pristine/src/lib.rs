//! Single-module pure compiler. Only a checked module can be executed or emitted.
use pristine_packages::effects::{Context, Contract as EffectContract, Effect, Effects};
pub mod bindings;
mod constants;
mod contracts;
pub use contracts::AssetKind;
mod resource;
pub use resource::{OwnerKind, Counts as ResourceCounts};
mod callable;
use callable::{Callable, SignalOp};
mod engine;
pub mod spatial;
mod engine_model;
pub use engine::HandleClass;
pub use engine_model::ModelInstance;

#[derive(Clone, Copy, Debug)]
pub enum ModelPlayerEvent {
    Added,
    Removing,
}
mod channels;
mod check;
mod emit;
pub mod release_checks;
mod eval;
mod failure;
mod generic;
mod json_codec;
mod maps;
mod native;
mod analytics;
mod remote;
mod serve;
mod nominal;
pub mod numeric;
mod quantity;
pub use quantity::Bounds;
mod parse;
mod strings;
mod store;
pub mod tasks;
use nominal::*;
pub mod placement;
pub mod project;
use project::SourceFile;
use std::sync::Arc;
pub mod verify;
pub mod guarantees;
pub mod host_abi;
pub mod init;
pub mod sourcemap;
pub use sourcemap::{SourceEntry, SourceMap};

mod property;
pub use property::DEFAULT_PROPERTY_SEED;
pub use eval::{camera::ModelCamera, TestOutcome, Value};
pub use numeric::MAX_INT;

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
}
fn error(code: &'static str, span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        source: None,
        attached: Vec::new(),
        peers: Vec::new(),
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Ui(UiType),
    Asset(AssetKind),
    Realm(RealmType),
    Owner(OwnerKind),
    Engine(HandleClass),
    Spatial(spatial::Kind),
    Unit,
    Param,
    Applied(usize),
    Nominal(usize),
    Int,
    Number,
    Refined(Bounds),
    Measured([i8; 5]),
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
    Deque(Type),
    Atom(Type),
    Set(Type),
    Array(Type),
    Map(Type, Type),
    Tuple(Vec<Type>),
    Option(Type),
    Result(Type, Type),
}
impl Applied {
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
pub enum UiType { Builder, View, Surface }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PropertyTarget {
    Client(usize, &'static str),
    Engine(HandleClass),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RealmType {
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
            Self::Asset(kind) => kind.name(),
            Self::Unit => "true",
            Self::Param => "P",
            Self::Int | Self::Number | Self::Refined(_) | Self::Measured(_) | Self::I32 | Self::U32 => "number",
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
    JsonDecode(Type, Span, Box<Expr>),
    Sleep(Box<Expr>),
    UiBuilder,
    RemoteSend(Name, Type, Box<Expr>),
    RemoteEvent(Name, Type, remote::Op, Vec<Expr>),
    LoopExit(bool),
    Realm(RealmExpr),
    Unit,
    Engine(engine::Operation, Vec<Expr>),
    EventHandler(Option<Name>, Block),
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
    Implement(Type, Box<Expr>),
    Method(Box<Expr>, Name, Vec<Expr>),
    Signal(Name, SignalOp, Type, Vec<Expr>),
    Array(Vec<Expr>),
    Instantiate(Name, Type, Span, Vec<Expr>),
    ExtractOption(Box<Expr>),
    Atom(Option<Type>, Box<Expr>),
    InoutTransform(Name),
    EmptyDeque,
    EmptySet,
    Transform(Name, Box<Expr>),
    EmptyMap,
    MapGet(Box<Expr>, Box<Expr>, maps::KeyPaths),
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
    RobloxPropertyRead(Box<Expr>, PropertyTarget, bindings::properties::PropertyId),
    RobloxPropertyWrite(Box<Expr>, PropertyTarget, bindings::properties::PropertyId, Box<Expr>),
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
    ForMap(Name, Name, Expr, Block),
    ForRange(Name, Expr, Expr, Block),
    ForReceiver(Name, Name, Block),
    ForDrained(Name, Name, Block),
    OpenScope(Name, OwnerKind, Option<(Name, Vec<Expr>)>),
    Own(Name, Name),
    MoveOwner(Name, Name),
    PassOwner(Name, Name),
    Spawn(Name, Block, Vec<Name>),
    Branch(Name, Block, Vec<Name>),
    Group { race: bool, arms: Vec<(Block, Vec<Name>)>, bindings: Vec<Name>, hint: Option<Type>, types: Vec<Type> },
    Drain(Name, bool), // true for close, false for join
    LexicalDeinit(Span, Block),
    Defer(Span, Block),
    MapSet(Place, Expr, Expr, maps::KeyPaths),
    MapRemove(Place, Expr, maps::KeyPaths),
    IndexSet(Place, Expr, Expr),
    ArraySet(Place, Expr, Expr),
    Let(Name, Option<Type>, Expr),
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
#[derive(Debug, Clone)]
struct Function {
    references: Vec<(Span, String)>,
    config: Option<(String, Bounds)>,
    signature_end: usize,
    native: bool,
    native_wait: bool,
    native_net: Option<(Name, Type)>,
    native_client: bool,
    deinit: bool,
    acquires: bool,
    explicit_authority: bool,
    bound: Option<Type>,
    generic: bool,
    dense: bool,
    source: Option<Arc<SourceFile>>,
    public: bool,
    name: Name,
    params: Vec<(Name, Type)>,
    inout: Vec<bool>,
    result: Type,
    requires: Vec<Expr>,
    ensures: Vec<Expr>,
    propagates: bool,
    guard_arguments: bool,
    checked_entry: bool,
    checked_return: bool,
    snapshots: Vec<Place>,
    effects: EffectContract,
    body: Block,
}
#[derive(Debug)]
struct Test {
    params: Option<Vec<(Name, Type)>>,
    source: Option<Arc<SourceFile>>,
    name: Name,
    body: Block,
}
const DEFAULT_DECODER_MAP_ENTRIES: u32 = 2000;

enum DecoderLimit {
    Count(u32),
    Constant(Name),
}

struct HostDecoder {
    name: Name,
    ty: Type,
    max_entries: Option<DecoderLimit>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Materialization {
    Factory,
    Config,
}

impl Materialization {
    fn keyword(self) -> &'static str {
        match self {
            Self::Factory => "factory",
            Self::Config => "config",
        }
    }
}

struct MaterializedExport {
    name: Name,
    producer: Name,
    mode: Materialization,
}

impl MaterializedExport {
    fn checked_producer<'a>(&self, module: &'a Module) -> &'a Function {
        module.functions.iter().find(|f| f.name.text == self.producer.text)
            .expect("checked host export producer")
    }
}

#[derive(Default)]
pub struct Module {
    right_shifts: std::collections::BTreeMap<std::path::PathBuf, Vec<usize>>,
    constants: Vec<constants::Constant>,
    serve_type_sources: std::collections::BTreeMap<usize, String>,
    generated_sources: std::collections::BTreeMap<std::path::PathBuf, project::GeneratedSource>,
    source_routes: std::collections::BTreeMap<std::path::PathBuf, String>,
    declaration_types: Vec<(Type, Span)>,
    decoders: Vec<HostDecoder>,
    materialized_exports: Vec<MaterializedExport>,
    has_asset_types: bool,
    assets: contracts::Assets,
    serves: Vec<serve::Binding>,
    store_binding: Option<String>,
    store_authorized: bool,
    marketplace_authorized: bool,
    marketplace_binding: Option<String>,
    release: bool,
    pub(crate) store_schema: Option<String>,
    remotes: Vec<remote::Remote>,
    remote_uses: std::collections::BTreeSet<String>,
    remote_targets: std::cell::RefCell<Vec<(String, ModelInstance, Vec<u8>)>>,
    remote_outbox: std::cell::RefCell<Vec<(String, Vec<u8>)>>,
    transport_realm: Option<packages::Realm>,
    proof_inputs: verify::cache::Inputs,
    proof_assumptions: std::collections::BTreeMap<String, Vec<verify::ReturnAssumption>>,
    native_modules: std::collections::BTreeMap<std::path::PathBuf, native::Reviewed>,
    player_handlers: std::cell::RefCell<eval::players::Handlers>,
    analytics_events: std::cell::RefCell<Vec<(i64, String, f64)>>,
    has_ui: bool,
    has_analytics: bool,
    model_native_point_to_local: std::cell::RefCell<Option<Box<spatial::NativePointToLocalHost>>>,
    model_blockcast: std::cell::RefCell<Option<Box<spatial::QueryHost>>>,
    model_scene: std::cell::RefCell<Option<ModelInstance>>,
    profile_events: std::cell::RefCell<Vec<(String, String)>>,
    gameplay_seeds: std::cell::RefCell<std::collections::VecDeque<i64>>,
    model_players: std::cell::RefCell<Vec<ModelInstance>>,
    model_services: std::cell::RefCell<engine_model::ModelServices>,
    resource_counts: std::cell::RefCell<std::collections::BTreeMap<String, resource::Counts>>,
    initializers: std::collections::BTreeMap<std::path::PathBuf, String>,
    has_realm: bool,
    has_spatial: bool,
    has_engine: bool,
    signal_handlers: std::cell::RefCell<std::collections::HashMap<String, eval::callables::SignalState>>,
    has_scopes: bool,
    has_scheduler: bool,
    map_keys: Vec<(Type, Span)>,
    shared_types: Vec<(Type, Span)>,
    aliases: std::collections::HashMap<String, generic::Alias>,
    identity: Arc<()>,
    applied: Vec<Applied>,
    declarations: Vec<Declaration>,
    project: bool,
    functions: Vec<Function>,
    tests: Vec<Test>,
    order: Vec<usize>,
}

pub fn compile(source: &str) -> Result<Module> {
    compile_source(source, None)
}

fn compile_source(source: &str, path: Option<&std::path::Path>) -> Result<Module> {
    let (mut module, imports) =
        parse::module_at(source, 0, 0, Vec::new(), &Default::default(), path, None)?;
    if let Some((alias, _)) = imports.first() {
        return Err(error(
            "E0401",
            alias.span,
            "imports require a project directory",
        ));
    }
    if let Some(f) = module.functions.iter().find(|f| f.native) {
        return Err(error("E0240", f.name.span, "native declaration requires a reviewed project"));
    }
    module.assets = contracts::Assets::resolve(&mut module, None)?;
    check::module(
        &mut module,
        Default::default(),
        Default::default(),
        "",
        &[],
        None,
        packages::Realm::Shared,
        None,
    )?;
    module.proof_inputs.add(b"standalone");
    module.proof_inputs.add(source.as_bytes());
    Ok(module)
}
pub use emit::EmitTarget;
pub use pristine_packages as packages;

mod sequential_projection;
