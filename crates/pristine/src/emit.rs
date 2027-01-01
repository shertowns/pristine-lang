macro_rules! emitln {
    ($dst:expr, $($arg:tt)*) => {{
        use std::fmt::Write as _;
        writeln!($dst, $($arg)*).unwrap();
    }};
}

mod chunks;
mod expr;
mod json_aot;
mod module;
mod native;
mod outline;
mod spatial_sroa;
mod stmt;
use super::*;
use spatial_sroa::ScalarVec3Sig;
mod iteration;
mod profile;
mod realm;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write;

// Short generated wrappers stay on one line unless a statement contains a
// closure or other multiline expression. Start each such statement on its
// own line so a continuation after `end,` stays to its right. This runs
// before source marks are removed, without parsing or rewriting literals.
fn wrapper_body(indent: &str, statements: &[&str]) -> String {
    if !statements.iter().any(|s| s.contains('\n')) {
        return format!(" {} ", statements.join("; "));
    }
    let mut body = String::new();
    let continuation = format!("\n{indent}    ");
    for (index, statement) in statements.iter().enumerate() {
        // Preserve the delimiter if the next expression starts with '('.
        if index != 0 {
            body.push(';');
        }
        write!(
            body,
            "\n{indent}  {}",
            statement.replace('\n', &continuation)
        )
        .unwrap();
    }
    write!(body, "\n{indent}").unwrap();
    body
}

fn return_body(value: &str) -> String {
    wrapper_body("", &[&format!("return {value}")])
}

fn attempt_call(indent: &str, value: &str) -> String {
    let body = wrapper_body(indent, &[&format!("return {value}")]);
    format!("attempt(function(){body}end)")
}

pub(super) fn err_msg(release: bool, code: &str, detail: &str) -> String {
    if release {
        code.to_owned()
    } else {
        format!("{code}: {detail}")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WireDir {
    Pack,
    Restamp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EmitOptions {
    pub optimize: Option<u8>,
    pub release: bool,
    pub native: bool,
    pub mangle: bool,
}

impl EmitOptions {
    pub fn dev(optimize: Option<u8>) -> Self {
        Self {
            optimize,
            release: false,
            native: false,
            mangle: false,
        }
    }

    pub fn release() -> Self {
        Self {
            optimize: Some(2),
            release: true,
            native: true,
            mangle: true,
        }
    }
}

pub enum Target<'a> {
    Module,
    Tests,
    SeededTests(u64),
    FilteredTests(u64, Option<&'a str>),
    PlannedTests {
        seed: u64,
        plan: TestPlan<'a>,
    },
    ReportedTests {
        seed: u64,
        filter: Option<&'a str>,
        root_only: bool,
    },
    ModelTrace {
        model: &'a str,
        choices: &'a [usize],
    },
    Call(&'a str, &'a [Value]),
}
impl Target<'_> {
    fn is_tests(&self) -> bool {
        matches!(
            self,
            Self::Tests
                | Self::SeededTests(_)
                | Self::FilteredTests(..)
                | Self::PlannedTests { .. }
                | Self::ReportedTests { .. }
        )
    }
}
pub use Target as EmitTarget;

enum Destination<'a> {
    Direct,
    REngine,
    Linked(&'a placement::Part<'a>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockMode {
    Ordinary,
    Task,
    NativeLoop,
    Discard,
    CaptureRet,
}

struct IfBranch<'a> {
    binding: Option<&'a Name>,
    cond: &'a Expr,
    yes: &'a Block,
    no: &'a Block,
}

type StatementMarks = Vec<(usize, usize, Span)>;

#[derive(Default)]
struct Emitter<'a> {
    applied: &'a [Applied],
    declarations: &'a [Declaration],
    bounds: &'a [Option<Type>],
    helpers: HashSet<String>,
    map_helpers: HashSet<String>,
    need_callable_body: bool,
    need_seal_closure: bool,
    has_callables: bool,
    need_failure_token: bool,
    need_succeed: bool,
    need_propagate: bool,
    need_attempt: bool,
    need_try_result: bool,
    need_early_return: bool,
    need_valid_array: bool,
    need_array_snapshot: bool,
    need_array_snapshot_1: bool,
    need_array_ops: bool,
    need_array_at: bool,
    need_arr_push_local: bool,
    need_arr_set_local: bool,
    need_arr_set_raw: bool,
    need_arr_at_or: bool,
    need_arr_enc: bool,
    need_arr_dec: bool,
    need_empty_array: bool,
    need_int_text: bool,
    unit_enum_singletons: BTreeSet<(usize, String)>,
    need_parallel: bool,
    need_spatial_helpers: HashSet<&'static str>,
    parallel_worker_prefix: String,
    parallel_worker_defs: Vec<String>,
    worker_marks: Vec<Vec<sourcemap::RawEntry>>,
    parallel_worker_keys: HashSet<String>,
    inline_fns: HashMap<String, &'a Function>,
    inline_proofs: HashMap<String, release_checks::Proofs>,
    param_subst: HashMap<String, String>,
    inline_depth: usize,
    outlined: outline::Outlines,
    used_local_fns: HashSet<String>,
    sealed_nominals: HashSet<usize>,
    sealed_applied: HashSet<usize>,
    seal_all: bool,
    has_spatial: bool,
    extern_fns: HashSet<String>,
    release: bool,
    // A witness is diagnostic output, even under release optimization.
    model_trace: bool,
    local_fns: HashSet<String>,
    direct_inout_fns: HashMap<String, (bool, Vec<bool>)>,
    dual_inout_fns: HashSet<String>,
    sroa_enabled: bool,
    spare_locals: usize,
    scalar_vec3_fns: HashMap<String, ScalarVec3Sig>,
    vec3_locals: HashMap<String, [String; 3]>,
    non_sroa_vec3: HashSet<String>,
    return_vec3: bool,
    vec3_pre: Option<(String, String)>,
    direct_return: bool,
    direct_inout_ret: Option<(bool, Vec<String>)>,
    unfrozen_locals: HashSet<String>,
    frozen_locals: HashSet<String>,
    mutable_arrays: HashSet<String>,
    need_json_codec: bool,
    json_schemas: json_codec::Schemas,
    json_enc_order: Vec<Type>,
    json_dec_order: Vec<Type>,
    need_same_value: bool,
    need_realm_host: bool,
    profile_runtime: bool,
    finite_loop: Option<bool>,
    loop_runtime: bool,
    string_runtime: bool,
    byte_runtime: bool,
    source: Option<&'a project::GeneratedSource>,
    checked_caller: bool,
    checked_returns: HashSet<String>,
    inout: HashSet<String>,
    mutable: HashSet<String>,
    copies: Vec<String>,
    proofs: release_checks::Proofs,
    float_proofs: release_checks::FloatProofs,
    check_sites: Option<Vec<release_checks::CheckSite>>,
    stmt_spans: Option<Vec<Span>>,
    continuation_indent: usize,
    tmp_counter: usize,
    function: String,
    file: Option<std::path::PathBuf>,
}

fn composite_set(shape: &Applied) -> Option<Type> {
    match shape {
        Applied::Set(t @ (Type::Applied(_) | Type::Nominal(_))) => Some(*t),
        _ => None,
    }
}

fn applied_id(e: &Expr) -> usize {
    let Some(Type::Applied(id)) = e.ty else {
        unreachable!()
    };
    id + 1
}

pub(super) fn is_flat_map_key(ty: Option<Type>) -> bool {
    matches!(
        ty,
        Some(Type::String | Type::Bytes | Type::Int | Type::I32 | Type::U32 | Type::Bool)
    )
}

pub(super) fn same_place(a: &Place, b: &Place) -> bool {
    a.root.text == b.root.text
        && a.fields.len() == b.fields.len()
        && a.fields
            .iter()
            .zip(&b.fields)
            .all(|(x, y)| x.text == y.text)
}

pub(crate) fn array_uses_sentinel(item: Type, applied: &[Applied]) -> bool {
    matches!(item, Type::Param(_)) || matches!(Applied::of(item, applied), Some(Applied::Option(_)))
}

pub(super) fn check_child(
    child: AstChild<'_>,
    mut on_expr: impl FnMut(&Expr) -> bool,
    mut on_block: impl FnMut(&Block) -> bool,
) -> std::ops::ControlFlow<()> {
    let hit = match child {
        AstChild::Expr(e) => on_expr(e),
        AstChild::Block(b) => on_block(b),
    };
    if hit {
        std::ops::ControlFlow::Break(())
    } else {
        std::ops::ControlFlow::Continue(())
    }
}

pub(super) fn expr_has_inout(e: &Expr) -> bool {
    matches!(e.kind, ExprKind::Inout(_) | ExprKind::Realm(_))
        || e.try_for_each_child(|c| check_child(c, expr_has_inout, block_has_inout))
            .is_break()
}

fn block_has_inout(b: &Block) -> bool {
    b.value.as_deref().is_some_and(expr_has_inout)
        || b.statements.iter().any(|s| {
            !matches!(
                s,
                Statement::Let(..)
                    | Statement::Var(..)
                    | Statement::LetTuple(..)
                    | Statement::Discard(_)
                    | Statement::Assert(_)
                    | Statement::PayloadLet(..)
                    | Statement::If(..)
                    | Statement::ForArray(..)
                    | Statement::ForSet(..)
                    | Statement::ForMap(..)
                    | Statement::ForRange(..)
                    | Statement::WhileBounded(..)
            ) || s
                .try_for_each_child(|c| check_child(c, expr_has_inout, block_has_inout))
                .is_break()
        })
}

fn collect_node_info(
    node: AstNode<'_>,
    callees: &mut HashSet<String>,
    table_only: &mut HashSet<String>,
) {
    match node {
        AstNode::Stmt(Statement::PassOwner(op, _)) if op.text != "dispose" => {
            callees.insert(op.text.clone());
            table_only.insert(op.text.clone());
        }
        AstNode::Stmt(Statement::OpenScope(_, _, Some((op, _)))) => {
            callees.insert(op.text.clone());
            table_only.insert(op.text.clone());
        }
        AstNode::Expr(e) => match &e.kind {
            ExprKind::Call(n, _) | ExprKind::Bracket(n, _) | ExprKind::Instantiate(n, ..) => {
                callees.insert(n.text.clone());
            }
            ExprKind::FunctionValue(n) | ExprKind::InoutTransform(n) => {
                callees.insert(n.text.clone());
                table_only.insert(n.text.clone());
            }
            ExprKind::ProfileScope(..) => {
                table_only.insert("$profile_scope".into());
            }
            _ => {}
        },
        _ => {}
    }
}

pub(super) fn collect_block_info(
    b: &Block,
    callees: &mut HashSet<String>,
    table_only: &mut HashSet<String>,
) {
    b.walk(|n| collect_node_info(n, callees, table_only));
}

pub(super) fn collect_expr_info(
    e: &Expr,
    callees: &mut HashSet<String>,
    table_only: &mut HashSet<String>,
) {
    e.walk(|n| collect_node_info(n, callees, table_only));
}

impl Function {
    // A linked place exposes exports from every authored ModuleScript.
    // Bundled packages are only reachable through imports or initializers.
    fn emission_root(&self, linked: bool) -> bool {
        self.public
            || match self.emission {
                Emission::Always => true,
                Emission::Linked => linked,
                Emission::OnUse => false,
            }
    }

    pub(super) fn runtime_clauses(&self) -> impl Iterator<Item = &Expr> + Clone {
        self.requires
            .iter()
            .filter(|_| self.checked_entry)
            .chain(self.ensures.iter().filter(|_| self.checked_return))
    }
}

impl Module {
    // A checked model never reads an engine service, opens an owner or
    // sends a remote. Its pure helpers may still use Roblox datatypes,
    // a view builder or a local defer. Inspect the specialized bodies so
    // even an indirect helper retains the runtime it actually needs.
    fn witness_features(&self, required: &HashSet<&str>) -> engine::Features {
        let mut features = engine::Features::default();
        let mut record = |node: AstNode<'_>| match node {
            AstNode::Stmt(Statement::Defer(..)) => {
                features.has_scopes = true;
                features.has_scheduler = true;
            }
            AstNode::Expr(e) => {
                match &e.kind {
                    ExprKind::Engine(op, _) => {
                        features.has_engine = true;
                        features.record(*op);
                        features.has_spatial |= matches!(op, engine::Operation::Spatial(_));
                    }
                    ExprKind::UiBuilder => features.has_ui = true,
                    ExprKind::RobloxEnum(..) => features.has_spatial = true,
                    _ => (),
                }
                features.has_spatial |= matches!(e.ty, Some(Type::Spatial(_)));
            }
            _ => (),
        };
        for f in self
            .functions
            .iter()
            .filter(|f| required.contains(f.name.text.as_str()))
        {
            f.body.walk(&mut record);
            for clause in f.runtime_clauses() {
                clause.walk(&mut record);
            }
        }
        features.has_engine |= features.has_spatial;
        features
    }

    fn reachable_functions<'a>(
        &'a self,
        linked: bool,
        entry: Option<&'a str>,
        callees: &'a HashMap<String, HashSet<String>>,
    ) -> HashSet<&'a str> {
        let pending: Vec<_> = self
            .functions
            .iter()
            .filter(|f| f.emission_root(linked))
            .map(|f| f.name.text.as_str())
            .chain(self.initializers.values().map(String::as_str))
            .chain(entry)
            .collect();
        Self::transitive_callees(pending, callees)
    }

    fn transitive_callees<'a>(
        mut pending: Vec<&'a str>,
        callees: &'a HashMap<String, HashSet<String>>,
    ) -> HashSet<&'a str> {
        let mut required = HashSet::new();
        while let Some(name) = pending.pop() {
            if required.insert(name) {
                if let Some(next) = callees.get(name) {
                    pending.extend(next.iter().map(String::as_str));
                }
            }
        }
        required
    }

    // Preload exactly the endpoints used by code retained in a linked place.
    // Run after specialization, when callbacks and generated calls have their
    // final identities. A package test or an unused template requires no slot.
    pub(super) fn linked_remote_uses(&self) -> BTreeSet<String> {
        if self.remotes.is_empty() {
            return BTreeSet::new();
        }
        let mut graph = HashMap::new();
        let mut table_only = HashSet::new();
        for f in &self.functions {
            let mut called = HashSet::new();
            collect_block_info(&f.body, &mut called, &mut table_only);
            for e in f.runtime_clauses() {
                collect_expr_info(e, &mut called, &mut table_only);
            }
            graph.insert(f.name.text.clone(), called);
        }
        let reachable = self.reachable_functions(true, None, &graph);
        let mut endpoints = BTreeSet::new();
        for f in self
            .functions
            .iter()
            .filter(|f| reachable.contains(f.name.text.as_str()))
        {
            f.body.walk(|node| {
                if let AstNode::Expr(e) = node {
                    if let ExprKind::RemoteEvent(name, ..) | ExprKind::RemoteSend(name, ..) =
                        &e.kind
                    {
                        endpoints.insert(name.text.clone());
                    }
                }
            });
        }
        endpoints
    }
}

fn node_has_extern(
    node: AstNode<'_>,
    extern_fns: &HashSet<String>,
    applied: &[Applied],
    declarations: &[Declaration],
) -> std::ops::ControlFlow<()> {
    let hit = match node {
        AstNode::Stmt(s) => !matches!(
            s,
            Statement::ForArray(..)
                | Statement::ForSet(..)
                | Statement::ForMap(..)
                | Statement::ForRange(..)
                | Statement::WhileBounded(..)
                | Statement::MapSet(..)
                | Statement::IndexSet(..)
                | Statement::ArraySet(..)
                | Statement::MapRemove(..)
                | Statement::Let(..)
                | Statement::LetTuple(..)
                | Statement::Var(..)
                | Statement::Assign(..)
                | Statement::Discard(_)
                | Statement::Assert(_)
                | Statement::If(..)
        ),
        AstNode::Expr(e) => match &e.kind {
            ExprKind::ProfileScope(..)
            | ExprKind::Sleep(..)
            | ExprKind::RemoteSend(..)
            | ExprKind::RemoteEvent(..)
            | ExprKind::Realm(..)
            | ExprKind::Parallel(..)
            | ExprKind::EventHandler(..)
            | ExprKind::TransferredToken(..)
            | ExprKind::ClosePayload(..)
            | ExprKind::PackRecord(..)
            | ExprKind::ReleaseRecord(..)
            | ExprKind::OwnerMapNew
            | ExprKind::OwnerMapContains(..)
            | ExprKind::OwnerMapOp(..)
            | ExprKind::ChannelArg(..)
            | ExprKind::ChannelOp(..)
            | ExprKind::Invoke(..)
            | ExprKind::Signal(..)
            | ExprKind::Atom(..)
            | ExprKind::RobloxPropertyRead(..)
            | ExprKind::RobloxPropertyWrite(..) => true,
            ExprKind::Engine(op, _) => {
                !matches!(op, engine::Operation::Spatial(sp) if sp.binding().is_none())
            }
            ExprKind::Call(n, _)
            | ExprKind::Bracket(n, _)
            | ExprKind::Instantiate(n, ..)
            | ExprKind::FunctionValue(n)
            | ExprKind::InoutTransform(n) => extern_fns.contains(&n.text),
            ExprKind::Method(base, op, args) => {
                let non_static_cb = |a: &Expr| {
                    !matches!(a.kind, ExprKind::Closure(..) | ExprKind::FunctionValue(_))
                };
                (matches!(base.ty, Some(Type::Ui(_)))
                    && (matches!(
                        op.text.as_str(),
                        "mount"
                            | "mount_state"
                            | "mount_sized"
                            | "update"
                            | "display_order"
                            | "reset_on_spawn"
                            | "full_bleed"
                    ) || (op.text == "keyed_rows" && args.iter().skip(1).any(non_static_cb))))
                    || (op.text == "sort_by" && args.first().is_some_and(non_static_cb))
                    || base
                        .ty
                        .is_some_and(|t| matches!(Applied::of(t, applied), Some(Applied::Atom(_))))
            }
            ExprKind::Construct(Type::Nominal(id), ..) => declarations
                .iter()
                .any(|d| d.id == Type::Nominal(*id) && d.resource),
            _ => false,
        },
    };
    if hit {
        std::ops::ControlFlow::Break(())
    } else {
        std::ops::ControlFlow::Continue(())
    }
}

pub(super) fn block_has_extern(
    b: &Block,
    extern_fns: &HashSet<String>,
    applied: &[Applied],
    declarations: &[Declaration],
) -> bool {
    b.try_walk(|n| node_has_extern(n, extern_fns, applied, declarations))
        .is_break()
}

pub(super) fn expr_has_extern(
    e: &Expr,
    extern_fns: &HashSet<String>,
    applied: &[Applied],
    declarations: &[Declaration],
) -> bool {
    e.try_walk(|n| node_has_extern(n, extern_fns, applied, declarations))
        .is_break()
}

impl Emitter<'_> {
    fn child_escapes(&self, child: AstChild<'_>, out: &mut HashSet<String>) {
        match child {
            AstChild::Expr(e) => self.expr_escapes(e, out),
            AstChild::Block(b) => self.block_escapes_or_rebinds(b, out),
        }
    }

    pub(super) fn block_escapes_or_rebinds(&self, b: &Block, out: &mut HashSet<String>) {
        for s in &b.statements {
            match s {
                Statement::Var(n, _, e) => {
                    self.expr_escapes(e, out);
                    out.insert(n.text.clone());
                }
                Statement::Assign(place, e) => {
                    if let ExprKind::Method(base, op, args) = &e.kind {
                        if op.text == "push"
                            && Place::from_expr(base)
                                .as_ref()
                                .is_some_and(|p| same_place(p, place))
                            && !expr_has_inout(&args[0])
                        {
                            self.expr_escapes(&args[0], out);
                            continue;
                        }
                    }
                    out.insert(place.root.text.clone());
                    self.expr_escapes(e, out);
                }
                Statement::MapSet(place, ..) | Statement::MapRemove(place, ..) => {
                    out.insert(place.root.text.clone());
                    s.for_each_child(|c| self.child_escapes(c, out));
                }
                Statement::ForArray(_, src, body) => {
                    let mut mutated_in_body = HashSet::new();
                    stmt::block_mutates_places(body, &mut mutated_in_body);
                    let direct_read =
                        !block_has_extern(body, &self.extern_fns, self.applied, self.declarations)
                            && Place::from_expr(src).as_ref().is_some_and(|p| {
                                !self.inout.contains(&p.root.text)
                                    && !mutated_in_body.contains(&p.root.text)
                            });
                    if !direct_read {
                        self.expr_escapes(src, out);
                    }
                    self.block_escapes_or_rebinds(body, out);
                }
                _ => s.for_each_child(|c| self.child_escapes(c, out)),
            }
        }
        if let Some(e) = &b.value {
            self.expr_escapes(e, out);
        }
    }

    pub(super) fn expr_escapes(&self, e: &Expr, out: &mut HashSet<String>) {
        use ExprKind::*;
        if let Some(place) = Place::from_expr(e) {
            out.insert(place.root.text);
            return;
        }
        match &e.kind {
            Inout(place) => {
                out.insert(place.root.text.clone());
            }
            ArrayGet(base, index)
            | MapGet(base, index, _)
            | MapOptionGet(base, index, _)
            | MapContains(base, index, _) => {
                if Place::from_expr(base).is_none() || expr_has_inout(index) {
                    self.expr_escapes(base, out);
                }
                self.expr_escapes(index, out);
            }
            Method(base, op, args) if matches!(op.text.as_str(), "len" | "get") => {
                if Place::from_expr(base).is_none() || args.iter().any(expr_has_inout) {
                    self.expr_escapes(base, out);
                }
                for a in args {
                    self.expr_escapes(a, out);
                }
            }
            _ => e.for_each_child(|c| self.child_escapes(c, out)),
        }
    }
}

pub(crate) fn expr_can_fail(e: &Expr) -> bool {
    use ExprKind::*;
    match &e.kind {
        Bracket(..) | Primitive(..) | ArrayGet(..) | MapGet(..) | ExtractOption(..) | Realm(_) => {
            true
        }
        OptionBlock(_) | Transform(..) | EventHandler(..) | Closure(..) => false,
        Default(_, b) => expr_can_fail(b),
        IfLet(_, _, a, b) => block_can_fail(a) || block_can_fail(b),
        _ => e
            .try_for_each_child(|c| check_child(c, expr_can_fail, block_can_fail))
            .is_break(),
    }
}

fn block_can_fail(b: &Block) -> bool {
    b.value.as_deref().is_some_and(expr_can_fail)
        || b.statements.iter().any(|s| match s {
            Statement::If(binding, c, a, b) => {
                (binding.is_none() && expr_can_fail(c)) || block_can_fail(a) || block_can_fail(b)
            }
            Statement::Let(..)
            | Statement::Var(..)
            | Statement::LetTuple(..)
            | Statement::Assign(..)
            | Statement::Discard(_)
            | Statement::Assert(_)
            | Statement::PayloadLet(..)
            | Statement::MapSet(..)
            | Statement::MapRemove(..)
            | Statement::ArraySet(..)
            | Statement::IndexSet(..)
            | Statement::ForArray(..)
            | Statement::ForSet(..)
            | Statement::ForMap(..)
            | Statement::ForRange(..)
            | Statement::WhileBounded(..) => s
                .try_for_each_child(|c| check_child(c, expr_can_fail, block_can_fail))
                .is_break(),
            _ => true,
        })
}

// Runtime sections are in dependency order. A reverse pass picks up each
// helper's prerequisites before emitting the selected bodies in source order.
pub(super) fn runtime_helpers<'a>(source: &'a str, required: &mut HashSet<String>) -> Vec<&'a str> {
    let mut selected = Vec::new();
    let sections = source.split("--@helper ").skip(1).collect::<Vec<_>>();
    for section in sections.into_iter().rev() {
        let (header, body) = section.split_once('\n').unwrap();
        let mut names = header.split_whitespace();
        if required.contains(names.next().unwrap()) {
            required.extend(names.map(str::to_owned));
            selected.push(body);
        }
    }
    selected.reverse();
    selected
}

impl Emitter<'_> {
    pub(super) fn with_vec3_boundary<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved_ret_v3 = std::mem::replace(&mut self.return_vec3, false);
        let saved_pre = self.vec3_pre.take();
        let res = f(self);
        self.vec3_pre = saved_pre;
        self.return_vec3 = saved_ret_v3;
        res
    }

    pub(super) fn with_nested_fn<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved_direct = std::mem::replace(&mut self.direct_return, false);
        let saved_io_ret = self.direct_inout_ret.take();
        let res = self.with_vec3_boundary(f);
        self.direct_return = saved_direct;
        self.direct_inout_ret = saved_io_ret;
        res
    }

    pub(super) fn with_isolated_closure<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved_u = std::mem::take(&mut self.unfrozen_locals);
        let saved_f = std::mem::take(&mut self.frozen_locals);
        let res = self.with_vec3_boundary(f);
        self.unfrozen_locals = saved_u;
        self.frozen_locals = saved_f;
        res
    }

    pub(super) fn with_retain_freeze<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved_u = self.unfrozen_locals.clone();
        let saved_f = self.frozen_locals.clone();
        let res = f(self);
        self.unfrozen_locals.retain(|k| saved_u.contains(k));
        self.frozen_locals.retain(|k| saved_f.contains(k));
        res
    }

    pub(super) fn with_branch_freeze<A, B>(
        &mut self,
        yes: impl FnOnce(&mut Self) -> A,
        no: impl FnOnce(&mut Self) -> B,
    ) -> (A, B) {
        let before_u = self.unfrozen_locals.clone();
        let before_f = self.frozen_locals.clone();
        let a = yes(self);
        let after_u = std::mem::replace(&mut self.unfrozen_locals, before_u);
        let after_f = std::mem::replace(&mut self.frozen_locals, before_f);
        let b = no(self);
        self.unfrozen_locals.retain(|k| after_u.contains(k));
        self.frozen_locals.retain(|k| after_f.contains(k));
        (a, b)
    }

    pub(super) fn with_vec3_shadow<R>(
        &mut self,
        names: &[&str],
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let saved = self.vec3_locals.clone();
        for &n in names {
            self.vec3_locals.remove(n);
        }
        let res = f(self);
        self.vec3_locals = saved;
        res
    }

    pub(super) fn with_inline_scope<R>(
        &mut self,
        name: &str,
        new_subst: HashMap<String, String>,
        new_vec3: HashMap<String, [String; 3]>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let saved_subst = std::mem::replace(&mut self.param_subst, new_subst);
        let saved_vec3 = std::mem::replace(&mut self.vec3_locals, new_vec3);
        let saved_inout = std::mem::take(&mut self.inout);
        let saved_mutable = std::mem::take(&mut self.mutable);
        let saved_unfrozen = std::mem::take(&mut self.unfrozen_locals);
        let saved_frozen = std::mem::take(&mut self.frozen_locals);
        let fn_proofs = self.inline_proofs.remove(name).unwrap();
        let prev_proofs = std::mem::replace(&mut self.proofs, fn_proofs);
        self.inline_depth += 1;
        let out = f(self);
        self.inline_depth -= 1;
        let fn_proofs = std::mem::replace(&mut self.proofs, prev_proofs);
        self.inline_proofs.insert(name.to_owned(), fn_proofs);
        self.param_subst = saved_subst;
        self.vec3_locals = saved_vec3;
        self.inout = saved_inout;
        self.mutable = saved_mutable;
        self.unfrozen_locals = saved_unfrozen;
        self.frozen_locals = saved_frozen;
        out
    }

    pub(super) fn reset_fn_state(
        &mut self,
        inout_set: Option<&HashSet<String>>,
        return_vec3: bool,
        direct_return: bool,
        direct_inout_ret: Option<(bool, Vec<String>)>,
    ) {
        if let Some(set) = inout_set {
            self.inout.clone_from(set);
            self.mutable.clone_from(set);
        } else {
            self.inout.clear();
            self.mutable.clear();
        }
        self.unfrozen_locals.clear();
        self.frozen_locals.clear();
        self.mutable_arrays.clear();
        self.vec3_locals.clear();
        self.non_sroa_vec3.clear();
        self.vec3_pre = None;
        self.return_vec3 = return_vec3;
        self.direct_return = direct_return;
        self.direct_inout_ret = direct_inout_ret;
    }

    fn root(&self, n: &Name) -> String {
        if let Some(sub) = self.param_subst.get(&n.text) {
            return sub.clone();
        }
        if let Some(index) = n.text.strip_prefix("$old") {
            return format!("contract_old_{index}");
        }
        if self.inout.contains(&n.text) {
            format!("v_{}.get()", n.text)
        } else {
            format!("v_{}", n.text)
        }
    }
    fn raw(&self, place: &Place) -> String {
        let mut v = self.root(&place.root);
        for f in &place.fields {
            write!(v, ".f_{}", f.text).unwrap();
        }
        v
    }
    fn store(&mut self, place: &Place, value: &str) -> String {
        let n = &place.root;
        let mut rhs = value.to_owned();
        if !place.fields.is_empty() {
            let path_name = place.fields.iter().fold(n.text.clone(), |mut name, f| {
                name.push('.');
                name.push_str(&f.text);
                name
            });
            self.copies.push(format!(
                "{} {path_name}: write in place if unique, clone frozen records along field path",
                self.location(n.span.start)
            ));
            let path = place
                .fields
                .iter()
                .map(|f| format!("'f_{}'", f.text))
                .collect::<Vec<_>>()
                .join(", ");
            rhs = format!("write_path({}, {{{path}}}, {rhs})", self.root(n));
        }
        if self.inout.contains(&n.text) {
            format!("v_{}.set({rhs})", n.text)
        } else {
            format!("v_{} = {rhs}", n.text)
        }
    }
    fn some(&self, ty: Type, payload: String) -> String {
        let Type::Applied(id) = ty else {
            unreachable!()
        };
        if self.applied[id].boxed(self.applied) {
            format!("seal(-{}, {{p_0 = {payload}}} :: G_{id})", id + 1)
        } else {
            payload
        }
    }

    fn location(&self, byte: usize) -> String {
        self.source
            .map(|s| s.location(byte))
            .unwrap_or_else(|| format!("byte {byte}"))
    }

    fn map_helper(&mut self, name: &'static str) -> &'static str {
        self.map_helpers.insert(name.to_owned());
        name
    }

    // Call arguments are rendered by Value::luau_literal, outside expr().
    fn require_literal_helpers(&mut self, value: &Value) {
        match value {
            Value::Map(map) => {
                self.map_helper("map_new");
                if !map.entries.is_empty() {
                    // This covers nested maps too.
                    self.map_helper("map_set");
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.require_literal_helpers(item);
                }
            }
            Value::Aggregate(record) => {
                for (_, field) in record.fields() {
                    self.require_literal_helpers(field);
                }
            }
            _ => {}
        }
    }

    // Choose state and leaf helpers after optional local functions have
    // been eliminated. Types and test-only instantiations alone shouldn't
    // allocate tables or install functions in a production module.
    fn runtime_bindings(
        &mut self,
        body: &str,
        part: Option<&placement::Part<'_>>,
        installer: bool,
        callable_bounds: &str,
        assets: Option<&contracts::Assets>,
    ) -> (String, bool, bool) {
        let mut used = HashSet::new();
        let mut helpers = HashSet::new();
        visit_identifiers(body, |span| {
            if span.after_dot_or_colon {
                return;
            }
            let token = &body[span.start..span.end];
            if matches!(
                token,
                "readRobloxProp"
                    | "writeRobloxProp"
                    | "signal_connect"
                    | "signal_emit"
                    | "owned"
                    | "write_path"
            ) {
                helpers.insert(token.to_owned());
            } else if matches!(
                token,
                "functions"
                    | "callable_bounds"
                    | "seal"
                    | "nominal_types"
                    | "map_sizes"
                    | "present_none"
                    | "snapshot"
                    | "shallow_snapshot"
                    | "chk_i"
                    | "chk_f"
                    | "engine"
                    | "task_state"
                    | "ui_runtime"
                    | "ui_host"
                    | "atom_values"
                    | "wire_senders"
                    | "wire_transport"
            ) || (assets.is_some()
                && token.starts_with("valid")
                && token.ends_with("Asset"))
            {
                used.insert(token);
            }
        });
        for check in ["chk_i", "chk_f"] {
            if !used.contains(check) {
                self.helpers.remove(check);
            }
        }
        let mut out = String::new();
        if part.is_none() {
            // A private renderer may disappear entirely. Its types alone do
            // not require a reconciler. Keep the public host export and any
            // atom storage used by non-UI functions independent of it.
            let ui = used.contains("ui_runtime");
            if ui || used.contains("atom_values") {
                out.push_str(include_str!("atom_state.luau"));
                out.push_str("local atom_watchers = setmetatable({} :: {[any]: {[any]: () -> ()}}, {__mode = \"k\"})\n");
            }
            if ui || used.contains("ui_host") {
                out.push_str(include_str!("ui_fake.luau"));
            }
            if ui {
                out.push_str(include_str!("ui.luau"));
            }
        }
        if let Some(assets) = assets {
            out.push_str(&assets.luau(|guard| used.contains(guard)));
        }
        if installer || part.is_some_and(|p| !p.root) {
            for (name, binding) in [
                ("ui_runtime", "local ui_runtime = state.ui\n"),
                ("task_state", "local task_state = state.task_state\n"),
                ("engine", "local engine: any = state.engine\n"),
                (
                    "wire_senders",
                    "local wire_senders: {[string]: (any) -> true} = state.wireSenders\n",
                ),
                (
                    "wire_transport",
                    "local wire_transport: {[string]: any} = state.wireTransport\n",
                ),
            ] {
                if used.contains(name) {
                    out.push_str(binding);
                }
            }
        }
        if used.contains("seal") || helpers.contains("owned") || helpers.contains("write_path") {
            used.insert("nominal_types");
        }
        // The linked root already defined its copy of each state table
        // before passing them to the shared realm.
        if installer || part.is_none_or(|p| !p.root) {
            let (sentinel, sizes) = include_str!("maps_state.luau")
                .split_once("-- MapSizes\n")
                .unwrap();
            for (name, standalone) in [
                ("nominal_types", include_str!("nominal_state.luau")),
                ("present_none", sentinel),
                ("map_sizes", sizes),
            ] {
                if used.contains(name) {
                    if part.is_some() {
                        emitln!(out, "local {name} = state.{name}");
                    } else {
                        out.push_str(standalone);
                    }
                }
            }
        }
        if !helpers.is_empty() {
            for source in [
                include_str!("signals.luau"),
                include_str!("roblox_props.luau"),
                include_str!("mutation.luau"),
            ] {
                for section in runtime_helpers(source, &mut helpers) {
                    out.push_str(section);
                }
            }
        }
        if installer && helpers.contains("signals") {
            out.push_str("signals = state.package.signals\n");
        }
        if used.contains("seal") {
            let (seal, _) = include_str!("nominal.luau")
                .split_once("\nlocal function same_value")
                .unwrap();
            out.push_str(seal);
        }
        if used.contains("callable_bounds") {
            out.push_str(callable_bounds);
        }
        if used.contains("functions") {
            out.push_str(if part.is_some() {
                "local functions = state.functions\n"
            } else {
                "local functions = {}\n"
            });
        }
        let (deep, shallow) = include_str!("snapshot.luau")
            .split_once("-- Shallow\n")
            .unwrap();
        if used.contains("snapshot") {
            out.push_str(deep);
        }
        if used.contains("shallow_snapshot") {
            out.push_str(shallow);
        }
        (out, used.contains("engine"), used.contains("task_state"))
    }

    fn runtime(&mut self, installer: bool) -> String {
        let mut failure = String::new();
        if self.need_failure_token || self.need_succeed || self.need_propagate || self.need_attempt
        {
            failure.push_str(if installer {
                "local failure = state.package.failure\n"
            } else {
                "local failure = table.freeze({})\n"
            });
            if self.need_succeed {
                failure.push_str(
                    "local function succeed<T>(value: T?): T\n    if value == nil then error(profile_guards().controlExit(failure), 0) end\n    return value\nend\n",
                );
            }
            if self.need_propagate {
                failure.push_str(
                    "local function propagate<T>(ok: boolean, value: T): T\n    if not ok then error(profile_guards().controlExit(failure), 0) end\n    return value\nend\n",
                );
            }
            if self.need_attempt {
                failure.push_str(
                    "local function attempt<T>(operation: () -> T): (boolean, T?)\n    local ok, value = profile_guards().guarded(operation)\n    if ok then return true, value end\n    if value == failure then return false, nil end\n    error(value, 0)\nend\n",
                );
            }
        }
        if self.helpers.is_empty() {
            return failure;
        }
        let (source, _) = numeric::LUAU.split_once("--@end").unwrap();
        let selected = runtime_helpers(source, &mut self.helpers);
        let mut out = if selected.iter().any(|body| body.contains("numeric.")) {
            String::from("local numeric = {}\n")
        } else {
            String::new()
        };
        for body in selected {
            out.push_str(body);
        }
        out.push_str(&failure);
        if self.release && !self.model_trace {
            out = strip_luau_comments(&out)
                .replace("\"R0001: non-finite numeric result\"", "\"R0001\"")
                .replace("\"R0001: integer overflow\"", "\"R0001\"");
        }
        out
    }

    fn word_result(&mut self, ty: Type, bits: String) -> String {
        if ty == Type::I32 {
            self.helpers.insert("signed".into());
            format!("signed({bits})")
        } else {
            bits
        }
    }

    fn arithmetic(&mut self, ty: Type, op: &'static str, a: &str, b: &str, e: &Expr) -> String {
        if ty == Type::Int {
            let proof = self.proofs.get(e);
            if let Some(sites) = &mut self.check_sites {
                sites.push(release_checks::CheckSite {
                    file: self.file.clone(),
                    function: self.function.clone(),
                    span: e.span,
                    operation: match e.kind {
                        ExprKind::Neg(_) => "neg",
                        _ => op,
                    },
                    status: if proof.is_some() {
                        "elided"
                    } else {
                        "retained"
                    },
                    proof: proof.cloned(),
                    float_proof: None,
                });
            }
            let symbol = match op {
                "add" => "+",
                "sub" => "-",
                "mul" => "*",
                _ => unreachable!(),
            };
            if let Some(p) = proof {
                if p.may_neg_zero {
                    return format!("(({a} {symbol} {b}) + 0)");
                }
                return format!("({a} {symbol} {b})");
            }
            self.helpers.insert("chk_i".into());
            return format!("chk_i({a} {symbol} {b})");
        }
        if ty.is_number() {
            let proof = self.float_proofs.get(e);
            let (operation, symbol) = match op {
                "add" => ("number_add", "+"),
                "sub" => ("number_sub", "-"),
                "mul" => ("number_mul", "*"),
                "div" => ("number_div", "/"),
                _ => unreachable!(),
            };
            if let Some(sites) = &mut self.check_sites {
                sites.push(release_checks::CheckSite {
                    file: self.file.clone(),
                    function: self.function.clone(),
                    span: e.span,
                    operation,
                    status: if proof.is_some() {
                        "elided"
                    } else {
                        "retained"
                    },
                    proof: None,
                    float_proof: proof,
                });
            }
            if proof.is_some() {
                return format!("({a} {symbol} {b})");
            }
            if op == "div" {
                self.helpers.insert("chk_div".into());
                return format!("chk_div({a}, {b})");
            }
            self.helpers.insert("chk_f".into());
            return format!("chk_f({a} {symbol} {b})");
        }
        let prefix = match ty {
            Type::U32 => "u32",
            Type::I32 => "i32",
            _ => unreachable!(),
        };
        let name = format!("{prefix}_{op}");
        self.helpers.insert(name.clone());
        format!("numeric.{name}({a}, {b})")
    }

    pub(super) fn needs_seal(&self, ty: Type) -> bool {
        if self.seal_all {
            return true;
        }
        match ty {
            Type::Nominal(id) => self.sealed_nominals.contains(&id),
            Type::Applied(id) => self.sealed_applied.contains(&id),
            _ => true,
        }
    }

    pub(super) fn encode_array_item(&mut self, item: Type, val: String) -> String {
        if array_uses_sentinel(item, self.applied) {
            self.need_arr_enc = true;
            format!("arr_enc({val})")
        } else {
            val
        }
    }
    pub(super) fn decode_array_item(&mut self, item: Type, val: String) -> String {
        if array_uses_sentinel(item, self.applied) {
            self.need_arr_dec = true;
            format!("arr_dec({val})")
        } else {
            val
        }
    }
    fn map_key_depth(&self, ty: Type) -> usize {
        fn count(ty: Type, applied: &[Applied], decls: &[Declaration]) -> usize {
            match ty {
                Type::Nominal(id) => {
                    let Some(decl) = decls.iter().find(|d| d.id == Type::Nominal(id)) else {
                        return 1;
                    };
                    match &decl.shape {
                        Shape::Enum(_) => 1,
                        Shape::Record(fields) => fields
                            .iter()
                            .map(|(_, ft)| count(*ft, applied, decls))
                            .sum(),
                    }
                }
                Type::Applied(id) => match &applied[id] {
                    Applied::Tuple(ts) => ts.iter().map(|&t| count(t, applied, decls)).sum(),
                    _ => 1,
                },
                _ => 1,
            }
        }
        count(ty, self.applied, self.declarations).max(1)
    }

    pub(super) fn needs_wire(&self, ty: Type, dir: WireDir) -> bool {
        fn check(this: &Emitter<'_>, ty: Type, dir: WireDir, seen: &mut Vec<Type>) -> bool {
            if seen.contains(&ty) {
                return false;
            }
            seen.push(ty);
            let rs = dir == WireDir::Restamp;
            let res = match ty {
                Type::Spatial(_) => rs,
                Type::Nominal(id) => {
                    (rs && this.needs_seal(ty))
                        || this
                            .declarations
                            .iter()
                            .find(|d| d.id == Type::Nominal(id))
                            .is_some_and(|decl| match &decl.shape {
                                Shape::Record(fields) => {
                                    fields.iter().any(|(_, ft)| check(this, *ft, dir, seen))
                                }
                                Shape::Enum(variants) => variants.iter().any(|(_, fields)| {
                                    fields.iter().any(|(_, ft)| check(this, *ft, dir, seen))
                                }),
                            })
                }
                Type::Applied(id) => match &this.applied[id] {
                    Applied::Array(t) => {
                        array_uses_sentinel(*t, this.applied) || check(this, *t, dir, seen)
                    }
                    Applied::Map(_, v) => {
                        rs || matches!(Applied::of(*v, this.applied), Some(Applied::Option(_)))
                            || check(this, *v, dir, seen)
                    }
                    Applied::Option(inner) => {
                        (rs && this.applied[id].boxed(this.applied) && this.needs_seal(ty))
                            || check(this, *inner, dir, seen)
                    }
                    Applied::Result(a, b) => {
                        (rs && this.needs_seal(ty))
                            || check(this, *a, dir, seen)
                            || check(this, *b, dir, seen)
                    }
                    Applied::Tuple(ts) => {
                        (rs && this.needs_seal(ty)) || ts.iter().any(|&t| check(this, t, dir, seen))
                    }
                    _ => false,
                },
                _ => false,
            };
            seen.pop();
            res
        }
        check(self, ty, dir, &mut Vec::new())
    }

    pub(super) fn wire_expr(&self, ty: Type, val: &str, dir: WireDir) -> String {
        if !self.needs_wire(ty, dir) {
            return val.to_owned();
        }
        let rs = dir == WireDir::Restamp;
        let finish_rec = |ty: Type, seal_id: String| -> String {
            if !rs {
                "_r".to_owned()
            } else if self.needs_seal(ty) {
                format!("seal({seal_id}, _r)")
            } else {
                "table.freeze(_r)".to_owned()
            }
        };
        let sentinel_step = |target: &str, inner_ty: Type, has_sent: bool| -> String {
            let inner_need = self.needs_wire(inner_ty, dir);
            let (cond, rep) = if rs {
                (
                    "type(_e) == 'table' and rawget(_e :: any, '__pn') == true",
                    "present_none",
                )
            } else {
                ("_e == present_none", "{__pn = true}")
            };
            if has_sent && inner_need {
                let sub = self.wire_expr(inner_ty, "_e", dir);
                format!("if {cond} then {target} = {rep} else {target} = {sub} end")
            } else if has_sent {
                format!("if {cond} then {target} = {rep} end")
            } else if inner_need {
                let sub = self.wire_expr(inner_ty, "_e", dir);
                format!("{target} = {sub}")
            } else {
                String::new()
            }
        };
        match ty {
            Type::Spatial(k) => {
                if k == spatial::Kind::Font {
                    format!("engine.spatial.font({val}.family, engine.spatial.literal('FontWeight', {{{val}.weight}}), engine.spatial.literal('FontStyle', {{{val}.style}}))")
                } else {
                    format!(
                        "engine.spatial.literal('{}', table.clone({val} :: any))",
                        k.name()
                    )
                }
            }
            Type::Nominal(id) => {
                let decl = self
                    .declarations
                    .iter()
                    .find(|d| d.id == Type::Nominal(id))
                    .expect("nominal declaration");
                let mut body = format!("local _r: any = table.clone({val} :: any); ");
                match &decl.shape {
                    Shape::Record(fields) => {
                        for (n, ft) in fields {
                            if self.needs_wire(*ft, dir) {
                                let sub = self.wire_expr(*ft, &format!("_r.f_{}", n.text), dir);
                                write!(body, "_r.f_{} = {sub}; ", n.text).unwrap();
                            }
                        }
                    }
                    Shape::Enum(variants) => {
                        for (tag, fields) in variants {
                            let nested: Vec<_> = fields
                                .iter()
                                .enumerate()
                                .filter(|(_, (_, ft))| self.needs_wire(*ft, dir))
                                .collect();
                            if !nested.is_empty() {
                                write!(body, "if _r.tag == '{}' then ", tag.text).unwrap();
                                for (i, (_, ft)) in nested {
                                    let sub = self.wire_expr(*ft, &format!("_r.p_{i}"), dir);
                                    write!(body, "_r.p_{i} = {sub}; ").unwrap();
                                }
                                body.push_str("end; ");
                            }
                        }
                    }
                }
                let finish = finish_rec(ty, id.to_string());
                format!("(function(): any {body}return {finish} end)()")
            }
            Type::Applied(id) => match &self.applied[id] {
                Applied::Tuple(ts) => {
                    let mut body = format!("local _r: any = table.clone({val} :: any); ");
                    for (i, t) in ts.iter().enumerate() {
                        if self.needs_wire(*t, dir) {
                            let sub = self.wire_expr(*t, &format!("_r.f_{i}"), dir);
                            write!(body, "_r.f_{i} = {sub}; ").unwrap();
                        }
                    }
                    let finish = finish_rec(ty, format!("-{}", id + 1));
                    format!("(function(): any {body}return {finish} end)()")
                }
                Applied::Result(ok, err) => {
                    let mut body = format!("local _r: any = table.clone({val} :: any); ");
                    for (tag, ft) in [("Ok", *ok), ("Err", *err)] {
                        if self.needs_wire(ft, dir) {
                            let sub = self.wire_expr(ft, "_r.p_0", dir);
                            write!(body, "if _r.tag == '{tag}' then _r.p_0 = {sub} end; ").unwrap();
                        }
                    }
                    let finish = finish_rec(ty, format!("-{}", id + 1));
                    format!("(function(): any {body}return {finish} end)()")
                }
                Applied::Option(inner) => {
                    if self.applied[id].boxed(self.applied) {
                        let sub = if self.needs_wire(*inner, dir) {
                            format!("_r.p_0 = {}; ", self.wire_expr(*inner, "_r.p_0", dir))
                        } else {
                            String::new()
                        };
                        let finish = finish_rec(ty, format!("-{}", id + 1));
                        format!(
                            "(function(): any local _o: any = {val}; if _o == nil then return nil end; local _r: any = table.clone(_o); {sub}return {finish} end)()"
                        )
                    } else {
                        let sub = self.wire_expr(*inner, "_o", dir);
                        format!(
                            "(function(): any local _o: any = {val}; if _o == nil then return nil end; return {sub} end)()"
                        )
                    }
                }
                Applied::Array(t) => {
                    let step = sentinel_step("_r[_i]", *t, array_uses_sentinel(*t, self.applied));
                    let ret = if rs { "table.freeze(_r)" } else { "_r" };
                    format!(
                        "(function(): any local _r: any = table.clone({val} :: any); for _i, _e in _r do {step} end; return {ret} end)()"
                    )
                }
                Applied::Map(k, v) => {
                    let depth = self.map_key_depth(*k);
                    let val_opt = matches!(Applied::of(*v, self.applied), Some(Applied::Option(_)));
                    let leaf_step = sentinel_step("_c[_k]", *v, val_opt);
                    if !rs {
                        if depth == 1 {
                            format!(
                                "(function(): any local _c: any = table.clone({val} :: any); for _k, _e in _c do {leaf_step} end; return _c end)()"
                            )
                        } else {
                            format!(
                                "(function(): any local function _walk(_node: any, _d: number): any local _c: any = table.clone(_node); if _d == 1 then for _k, _e in _c do {leaf_step} end else for _k, _sub in _c do _c[_k] = _walk(_sub, _d - 1) end end; return _c end; return _walk({val}, {depth}) end)()"
                            )
                        }
                    } else if depth == 1 {
                        format!(
                            "(function(): any local _c: any = table.clone({val} :: any); local _n = 0; for _k, _e in _c do _n += 1; {leaf_step} end; local _m = seal(-{}, _c); map_sizes[_m] = _n; return _m end)()",
                            id + 1
                        )
                    } else {
                        format!(
                            "(function(): any local _n = 0; local function _walk(_node: any, _d: number): any local _c: any = table.clone(_node); if _d == 1 then for _k, _e in _c do _n += 1; {leaf_step} end else for _k, _sub in _c do _c[_k] = _walk(_sub, _d - 1) end end; if _d < {depth} then table.freeze(_c) end; return _c end; local _m = seal(-{}, _walk({val}, {depth})); map_sizes[_m] = _n; return _m end)()",
                            id + 1
                        )
                    }
                }
                _ => val.to_owned(),
            },
            _ => val.to_owned(),
        }
    }

    fn callable_body(&mut self, value: &str, id: usize) -> String {
        self.need_callable_body = true;
        format!("callable_body({value}, -{})", id + 1)
    }

    fn checked_callable(&mut self, value: &Expr) -> String {
        let Some(Type::Applied(id)) = value.ty else {
            unreachable!()
        };
        let expr = self.expr(value);
        self.callable_body(&expr, id)
    }
    fn guard(&mut self, ty: Type, v: &str) -> String {
        match ty {
            Type::Owner(kind) => format!("task_state.valid({v}, {})", kind.abi_tag()),
            Type::Realm(RealmType::Spawner(mask)) => {
                format!("task_state.valid({v}, 'spawner:{mask}')")
            }
            Type::Realm(RealmType::Lifetime) => format!("engine.validLifetime({v})"),
            Type::Realm(RealmType::AppScope) => {
                self.need_realm_host = true;
                format!("(realm_host ~= nil and {v} == realm_host.app)")
            }
            Type::Ui(kind) => format!("ui_runtime.valid({v}, '{kind:?}')"),
            Type::Realm(_) => "false".into(),
            Type::Spatial(k) => format!("engine.spatial.valid({v}, '{}')", k.name()),
            Type::Roblox(ty) => format!("engine.native.valid({v}, '{}')", ty.name()),
            Type::Engine(class) => format!("engine.valid({v}, '{}')", class.name()),
            Type::Unit => format!("{v} == true"),
            Type::Param(i) => match self.bounds.get(i as usize).copied().flatten() {
                Some(bound) => self.guard(bound, v),
                None => "true".into(),
            },
            Type::Applied(id) => match self.applied[id] {
                Applied::Completion(item) => {
                    let native = if item == Type::Unit {
                        self.need_realm_host = true;
                        format!(" or (nominal_types[{v}] == nil and ((realm_host ~= nil and realm_host.isCompletion({v})) or (task_state.valid ~= nil and task_state.valid({v}, 'completion'))))")
                    } else {
                        String::new()
                    };
                    format!("(nominal_types[{v}] == -{}{native})", id + 1)
                }
                Applied::Admission(_) | Applied::Outcome(_) => "false".into(),
                Applied::Endpoint(..) => format!("nominal_types[{v}] == -{}", id + 1),
                Applied::Callable(_) => format!("{} ~= nil", self.callable_body(v, id)),
                Applied::Array(t) => {
                    self.need_valid_array = true;
                    // Only an unbounded shared parameter lacks an element guard.
                    if matches!(t, Type::Param(i) if self.bounds.get(i as usize).is_none_or(Option::is_none))
                    {
                        format!("valid_array({v}, function(_: any): boolean return true end)")
                    } else if array_uses_sentinel(t, self.applied) {
                        format!(
                            "valid_array({v}, function(item: any): boolean local dec = if item == present_none then nil else item; return {} end)",
                            self.guard(t, "dec")
                        )
                    } else {
                        format!(
                            "valid_array({v}, function(item: any): boolean return {} end)",
                            self.guard(t, "item")
                        )
                    }
                }
                Applied::Option(inner) if !self.applied[id].boxed(self.applied) => {
                    format!("({v} == nil or ({}))", self.guard(inner, v))
                }
                Applied::Option(_) => format!(
                    "({v} == nil or (type({v}) == 'table' and nominal_types[{v}] == -{}))",
                    id + 1
                ),
                Applied::Atom(_)
                | Applied::Set(_)
                | Applied::Map(..)
                | Applied::Tuple(_)
                | Applied::Result(_, _) => {
                    format!("type({v}) == 'table' and nominal_types[{v}] == -{}", id + 1)
                }
            },
            Type::Nominal(id) => format!("type({v}) == 'table' and nominal_types[{v}] == {id}"),
            Type::Asset(k) => format!("valid{}({v})", k.name()),
            Type::Bytes => format!("type({v}) == 'string'"),
            Type::String => format!("type({v}) == 'string' and utf8.len({v}) ~= nil"),
            Type::Bool => format!("type({v}) == 'boolean'"),
            Type::Refined(bounds) => format!(
                "type({v}) == 'number' and {v} >= {:e} and {v} <= {:e}",
                bounds.lower(),
                bounds.upper()
            ),
            Type::Number => {
                self.helpers.insert("finite".into());
                format!("type({v}) == 'number' and numeric.finite({v}) ~= nil")
            }
            ty => {
                let (lo, hi) = match ty {
                    Type::Int => (-MAX_INT, MAX_INT),
                    Type::I32 => (i32::MIN.into(), i32::MAX.into()),
                    Type::U32 => (0, u32::MAX.into()),
                    _ => unreachable!(),
                };
                format!("type({v}) == 'number' and {v} >= {lo} and {v} <= {hi} and {v} == math.floor({v})")
            }
        }
    }
    fn array_levels(&self, mut ty: Type) -> usize {
        let mut levels = 0;
        while let Some(Applied::Array(item)) = Applied::of(ty, self.applied) {
            levels += 1;
            // Some(array) is the raw array itself. A boxed nested option
            // instead has a nominal seal and is already owned.
            ty = match Applied::of(item, self.applied) {
                Some(Applied::Option(inner)) => inner,
                _ => item,
            };
        }
        levels
    }

    fn entry_guards<'p>(
        &mut self,
        params: impl Iterator<Item = (&'p Name, Type)>,
        closure: bool,
    ) -> String {
        let mut out = String::new();
        for (i, (p, ty)) in params.enumerate() {
            let inout = !closure && self.inout.contains(&p.text);
            let v = if closure {
                // Discarded parameters may repeat and still require validation.
                format!("arg_{i}")
            } else if inout {
                let msg = err_msg(
                    self.release,
                    "E0301",
                    &format!("invalid inout argument {}", p.text),
                );
                emitln!(out, "    assert(type(v_{n}) == 'table' and type(v_{n}.get) == 'function' and type(v_{n}.set) == 'function', '{msg}')", n = p.text);
                emitln!(out, "    local guard_{} = {}", p.text, self.root(p));
                format!("guard_{}", p.text)
            } else {
                format!("v_{}", p.text)
            };
            let condition = if matches!(ty, Type::Number) {
                // The operand is a local, including the saved value of an inout
                // argument. These comparisons reject both infinities and NaN.
                format!("type({v}) == 'number' and {v} > -math.huge and {v} < math.huge")
            } else {
                self.guard(ty, &v)
            };
            let msg = err_msg(
                self.release,
                "E0301",
                &format!("invalid argument {}", p.text),
            );
            if ty.is_number() {
                emitln!(out, "    if not ({condition}) then error('{msg}') end");
            } else {
                emitln!(out, "    assert({condition}, '{msg}')");
            }
            if matches!(ty, Type::Int | Type::I32 | Type::U32)
                || matches!(
                    Applied::of(ty, self.applied),
                    Some(Applied::Option(Type::Int | Type::I32 | Type::U32))
                )
            {
                emitln!(out, "    if {v} == 0 then {v} = 0 end");
            }
            // Own external array values before calling game code, even when
            // this entry only packs the array in a nominal record for later.
            let (item, optional) = match Applied::of(ty, self.applied) {
                Some(Applied::Option(inner)) => (inner, true),
                _ => (ty, false),
            };
            let levels = self.array_levels(item);
            if levels != 0 {
                self.copies.push(format!(
                    "{} {}: snapshot mutable native arrays on entry",
                    self.location(p.span.start),
                    p.text
                ));
                let snap = if levels == 1 {
                    self.need_array_snapshot_1 = true;
                    format!("array_snapshot_1({v})")
                } else {
                    self.need_array_snapshot = true;
                    format!("array_snapshot({v}, {levels})")
                };
                if optional {
                    emitln!(out, "    if {v} ~= nil then {v} = {snap} end");
                } else {
                    emitln!(out, "    {v} = {snap}");
                }
            }
            if inout {
                let n = &p.text;
                let annotation = ty.annotation(self.applied);
                let mut freeze_stmt = if self.has_spatial {
                    match module::spatial_wrap_kind(ty, self.applied, self.declarations) {
                        Some(kind) => {
                            format!("value = {}; ", module::wrap_spatial_value("value", kind))
                        }
                        None => String::new(),
                    }
                } else {
                    String::new()
                };
                // Every public write is observable, even if a later statement
                // panics. Seal the current builder before the host can retain or
                // mutate it. Collection entries are already value snapshots.
                match ty {
                    Type::Nominal(_) => {
                        freeze_stmt.push_str("snapshot(value); ");
                    }
                    Type::Applied(id)
                        if matches!(self.applied[id], Applied::Map(..) | Applied::Array(_)) =>
                    {
                        freeze_stmt.push_str("shallow_snapshot(value); ");
                    }
                    _ => {}
                }
                // The exclusive loan keeps the validated entry value current until a source write.
                emitln!(out, "    local set_{n} = v_{n}.set");
                // Keep one setter signature when a catch wrapper captures
                // the reassigned parameter. V2 otherwise unions both cells.
                emitln!(out, "    v_{n} = {{get = function(): {annotation} return {v} end, set = function(value: {annotation}) {freeze_stmt}{v} = value; set_{n}(value) end}} :: typeof(v_{n})");
                self.copies.push(format!(
                    "{} {n}: validated public inout cell, immediate write-back",
                    self.location(p.span.start)
                ));
            }
        }
        out
    }
}

pub(super) fn strip_luau_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for line in src.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("--") && !trimmed.starts_with("--!") {
            continue;
        }
        out.push_str(line);
    }
    out
}

pub(super) fn strip_tail_comments(out: &mut String, start: usize) {
    let stripped = strip_luau_comments(&out[start..]);
    out.truncate(start);
    out.push_str(&stripped);
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn long_bracket_open(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if bytes.get(i) != Some(&b'[') {
        return None;
    }
    let mut j = i + 1;
    while bytes.get(j) == Some(&b'=') {
        j += 1;
    }
    if bytes.get(j) == Some(&b'[') {
        Some((j - (i + 1), j + 1))
    } else {
        None
    }
}

fn skip_long_bracket(bytes: &[u8], eqs: usize, mut i: usize) -> usize {
    while i < bytes.len() {
        if bytes[i] == b']' {
            let mut j = i + 1;
            let mut count = 0;
            while count < eqs && bytes.get(j) == Some(&b'=') {
                j += 1;
                count += 1;
            }
            if count == eqs && bytes.get(j) == Some(&b']') {
                return j + 1;
            }
        }
        i += 1;
    }
    bytes.len()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PrevToken {
    Other,
    DotOrColon,
    FunctionKw,
    LocalKw,
}

struct IdentSpan {
    start: usize,
    end: usize,
    after_dot_or_colon: bool,
    after_local_kw: bool,
    param_or_iterator: bool,
    assignment: bool,
    after_function_kw: bool,
    before_lparen: bool,
}

fn is_local_mangle_target(tok: &str, after_dot_or_colon: bool) -> bool {
    !after_dot_or_colon
        && (tok.starts_with("v_")
            || tok.starts_with("io_")
            || tok.starts_with("guard_")
            || tok.starts_with("set_")
            || tok.starts_with("_tup_")
            || tok.starts_with("_v3"))
}

fn next_short_name(counter: &mut usize, forbidden: &HashSet<&str>) -> String {
    loop {
        let n = *counter;
        *counter += 1;
        let cand = if n < 26 {
            ((b'a' + n as u8) as char).to_string()
        } else if n < 26 + 260 {
            let idx = n - 26;
            let c = (b'a' + (idx / 10) as u8) as char;
            let d = idx % 10;
            format!("{c}{d}")
        } else {
            let idx = n - 286;
            let c = (b'a' + (idx % 26) as u8) as char;
            let num = idx / 26 + 10;
            format!("{c}{num}")
        };
        if !forbidden.contains(cand.as_str()) {
            return cand;
        }
    }
}

// The emitter and mangler must agree about which tokens are code. In
// particular, a literal or debug comment cannot require a runtime helper.
fn visit_identifiers(src: &str, mut visit: impl FnMut(IdentSpan)) {
    let bytes = src.as_bytes();
    let mut prev = PrevToken::Other;
    let mut for_bindings = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            if let Some((eqs, after)) = long_bracket_open(bytes, i + 2) {
                i = skip_long_bracket(bytes, eqs, after);
            } else {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            continue;
        }
        if b == b'\'' || b == b'"' {
            let quote = b;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            prev = PrevToken::Other;
            continue;
        }
        if b == b'[' {
            if let Some((eqs, after)) = long_bracket_open(bytes, i) {
                i = skip_long_bracket(bytes, eqs, after);
                prev = PrevToken::Other;
                continue;
            }
            i += 1;
            prev = PrevToken::Other;
            continue;
        }
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < bytes.len() && is_ident_cont(bytes[i]) {
                i += 1;
            }
            let mut k = i;
            while matches!(bytes.get(k), Some(b' ' | b'\t')) {
                k += 1;
            }
            let before_lparen = bytes.get(k) == Some(&b'(');
            // All names in a generic for list are bindings, including the
            // value in `for _, value in items`. The iterator expression and
            // numeric range bounds are ordinary reads.
            let token = &src[start..i];
            if token == "in" {
                for_bindings = false;
            }
            visit(IdentSpan {
                start,
                end: i,
                after_dot_or_colon: prev == PrevToken::DotOrColon,
                after_local_kw: prev == PrevToken::LocalKw,
                // Emitted function parameters always carry a type annotation.
                // A method access or a type cast is a read, not a binding.
                param_or_iterator: for_bindings || bytes[k..].starts_with(b": "),
                assignment: bytes.get(k) == Some(&b'=') && bytes.get(k + 1) != Some(&b'='),
                after_function_kw: prev == PrevToken::FunctionKw,
                before_lparen,
            });
            prev = match token {
                "function" => PrevToken::FunctionKw,
                "local" => PrevToken::LocalKw,
                "for" => {
                    for_bindings = true;
                    PrevToken::Other
                }
                _ => PrevToken::Other,
            };
            continue;
        }
        if b == b'.' {
            if bytes.get(i + 1) == Some(&b'.') {
                i += if bytes.get(i + 2) == Some(&b'.') {
                    3
                } else {
                    2
                };
                prev = PrevToken::Other;
            } else {
                i += 1;
                prev = PrevToken::DotOrColon;
            }
            continue;
        }
        if b == b':' {
            if bytes.get(i + 1) == Some(&b':') {
                i += 2;
                prev = PrevToken::Other;
            } else {
                i += 1;
                prev = PrevToken::DotOrColon;
            }
            continue;
        }
        if b == b'=' {
            for_bindings = false;
        }
        i += 1;
        prev = PrevToken::Other;
    }
}

fn write_only_locals<'a>(src: &'a str, spans: &[IdentSpan]) -> HashSet<&'a str> {
    // Keep initializers and writes, including effects and ownership transfers.
    // A use after a new binding cannot justify an earlier, disjoint binding
    // of the same name. Decorate the spelling consistently within a function
    // so even nested captures and their assignments keep the same identity.
    let mut reads = HashSet::new();
    let mut ignored = HashSet::new();
    let mut next_store = None;
    for span in spans.iter().rev() {
        // Only v_* targets participate in a direct inout writeback list.
        // In {f_a = v_x, f_b = 2}, the field f_b cannot start such a list.
        let name = &src[span.start..span.end];
        if !name.starts_with("v_") || span.after_dot_or_colon {
            next_store = None;
            continue;
        }
        let lhs =
            span.assignment || next_store.is_some_and(|at: usize| src[span.end..at].trim() == ",");
        next_store = lhs.then_some(span.start);
        if span.after_local_kw || span.param_or_iterator {
            if !reads.remove(name) && span.after_local_kw {
                ignored.insert(name);
            }
        } else if !lhs {
            reads.insert(name);
        }
    }
    ignored
}

/// Token-aware per-function Luau identifier mangler.
/// Renames compiler-prefixed local variables (`v_*`, `io_*`, `guard_*`, `set_*`, `_tup_*`)
/// and module-local functions (`f_*` in `local_fn_map`) while preserving strings,
/// comments, property/field accesses, record keys, and exported symbols.
fn name_luau_chunk(
    src: String,
    local_fn_map: Option<&HashMap<String, String>>,
    need_offset_map: bool,
) -> (String, Vec<usize>) {
    if local_fn_map.is_none() && !src.contains("local v_") {
        return (src, Vec::new());
    }
    let mut spans = Vec::new();
    visit_identifiers(&src, |span| spans.push(span));
    let ignored = write_only_locals(&src, &spans);
    if local_fn_map.is_none() && ignored.is_empty() {
        return (src, Vec::new());
    }
    let local_function = |span: &IdentSpan| {
        if span.after_dot_or_colon || !(span.after_function_kw || span.before_lparen) {
            return None;
        }
        let key = src[span.start..span.end].strip_prefix("f_")?;
        local_fn_map?.get(key).map(String::as_str)
    };
    let mut forbidden: HashSet<&str> = [
        "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in",
        "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
    ]
    .into_iter()
    .collect();
    for s in &spans {
        let tok = &src[s.start..s.end];
        if local_function(s).is_none() && !is_local_mangle_target(tok, s.after_dot_or_colon) {
            forbidden.insert(tok);
        }
    }

    let mut local_map: HashMap<&str, String> = HashMap::new();
    let mut counter = 0usize;
    let mut out = String::with_capacity(src.len());
    let mut old_to_new = if need_offset_map {
        vec![0usize; src.len() + 1]
    } else {
        Vec::new()
    };
    let mut cursor = 0usize;
    for s in &spans {
        let tok = &src[s.start..s.end];
        let replacement: Option<&str> = if local_fn_map.is_none() {
            if s.after_dot_or_colon || !ignored.contains(tok) {
                continue;
            }
            let name = local_map.entry(tok).or_insert_with(|| format!("_{tok}"));
            if forbidden.contains(name.as_str()) {
                continue;
            }
            Some(name.as_str())
        } else if let Some(name) = local_function(s) {
            Some(name)
        } else if is_local_mangle_target(tok, s.after_dot_or_colon) {
            // A discarded Pristine argument can still be read by the
            // generated guard or forwarding wrapper. Never emit a bare _.
            let mapped = local_map.entry(tok).or_insert_with(|| {
                if ignored.contains(tok) || tok.starts_with("v__") || tok.starts_with("_v3") {
                    loop {
                        let cand = format!("_{}", next_short_name(&mut counter, &forbidden));
                        if !forbidden.contains(cand.as_str()) {
                            break cand;
                        }
                    }
                } else {
                    next_short_name(&mut counter, &forbidden)
                }
            });
            Some(mapped.as_str())
        } else {
            None
        };
        let Some(rep) = replacement else { continue };
        let base_new = out.len();
        out.push_str(&src[cursor..s.start]);
        if need_offset_map {
            for (delta, slot) in old_to_new[cursor..s.start].iter_mut().enumerate() {
                *slot = base_new + delta;
            }
            let rep_new = out.len();
            for slot in &mut old_to_new[s.start..s.end] {
                *slot = rep_new;
            }
        }
        out.push_str(rep);
        cursor = s.end;
    }
    let tail_new = out.len();
    out.push_str(&src[cursor..]);
    if need_offset_map {
        for (delta, slot) in old_to_new[cursor..=src.len()].iter_mut().enumerate() {
            *slot = tail_new + delta;
        }
    }
    (out, old_to_new)
}
