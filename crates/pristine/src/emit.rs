mod stmt;
mod expr;
mod module;
mod spatial_sroa;
mod json_aot;
use super::*;
use spatial_sroa::ScalarVec3Sig;
mod realm;
mod iteration;
mod profile;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write;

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
    Call(&'a str, &'a [Value]),
}
pub use Target as EmitTarget;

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

#[derive(Default)]
struct Emitter<'a> {
    applied: &'a [Applied],
    declarations: &'a [Declaration],
    helpers: HashSet<String>,
    need_failure_token: bool,
    need_succeed: bool,
    need_propagate: bool,
    need_attempt: bool,
    need_try_result: bool,
    need_early_return: bool,
    need_signal: bool,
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
    parallel_worker_keys: HashSet<String>,
    inline_fns: HashMap<String, &'a Function>,
    inline_proofs: HashMap<String, release_checks::Proofs>,
    param_subst: HashMap<String, String>,
    inline_depth: usize,
    used_local_fns: HashSet<String>,
    sealed_nominals: HashSet<usize>,
    sealed_applied: HashSet<usize>,
    seal_all: bool,
    has_spatial: bool,
    extern_fns: HashSet<String>,
    release: bool,
    local_fns: HashSet<String>,
    direct_inout_fns: HashMap<String, (bool, Vec<bool>)>,
    dual_inout_fns: HashSet<String>,
    sroa_enabled: bool,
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
    json_enc_order: Vec<Type>,
    json_dec_order: Vec<Type>,
    need_same_value: bool,
    need_realm_host: bool,
    profile_runtime: bool,
    finite_loop: Option<bool>,
    loop_runtime: bool,
    string_runtime: bool,
    byte_runtime: bool,
    property_runtime: bool,
    source: Option<&'a project::GeneratedSource>,
    checked_caller: bool,
    checked_returns: HashSet<String>,
    inout: HashSet<String>,
    mutable: HashSet<String>,
    mutation_runtime: bool,
    snapshots: bool,
    copies: Vec<String>,
    proofs: release_checks::Proofs,
    float_proofs: release_checks::FloatProofs,
    check_sites: Option<Vec<release_checks::CheckSite>>,
    stmt_marks: Option<Vec<(usize, usize, Span)>>,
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
    let Some(Type::Applied(id)) = e.ty else { unreachable!() };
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
        && a.fields.iter().zip(&b.fields).all(|(x, y)| x.text == y.text)
}

pub(crate) fn array_uses_sentinel(item: Type, applied: &[Applied]) -> bool {
    matches!(item, Type::Param(_))
        || matches!(Applied::of(item, applied), Some(Applied::Option(_)))
}

pub(super) fn expr_has_inout(e: &Expr) -> bool {
    use ExprKind::*;
    match &e.kind {
        Inout(_) => true,
        Int(_) | Number(_) | Bool(_) | String(_) | Name(_) | Unit | FunctionValue(_)
        | EmptyMap | EmptySet | UiBuilder | OwnerMapNew | RobloxEnum(..) | Asset(..)
        | Scene(_) | ReleaseRecord(_) | MoveField(_) | MoveRecord(_) | ChannelArg(_)
        | ClosePayload(_) | TransferredToken(..) | LoopExit(_) | Return(None) | InoutTransform(_) => false,
        Not(x)
        | Neg(x)
        | BitNot(x)
        | Field(x, _)
        | CheckedPayload(x)
        | ExtractOption(x)
        | NumericUnary(_, x)
        | ConstructionBound(_, _, x)
        | Try(x)
        | Return(Some(x))
        | Rebind(x)
        | Atom(_, x)
        | Sleep(x)
        | JsonEncode(x)
        | JsonDecode(_, _, x)
        | RobloxPropertyRead(x, ..)
        | RemoteSend(_, _, x)
        | OptionBlock(x) => expr_has_inout(x),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b)
        | RobloxPropertyWrite(a, _, _, b) => expr_has_inout(a) || expr_has_inout(b),
        Array(xs)
        | Tuple(xs)
        | Call(_, xs)
        | Bracket(_, xs)
        | Engine(_, xs)
        | Parallel(_, xs)
        | Variant(_, xs)
        | Instantiate(_, _, _, xs)
        | Primitive(_, xs)
        | MathOp(_, xs)
        | StringOp(_, xs)
        | ChannelOp(_, _, xs)
        | RemoteEvent(_, _, _, xs)
        | Signal(_, _, _, xs) => xs.iter().any(expr_has_inout),
        Method(base, _, args) | Invoke(base, args) => {
            expr_has_inout(base) || args.iter().any(expr_has_inout)
        }
        Construct(_, _, fields, base) => {
            fields.iter().any(|(_, v)| expr_has_inout(v))
                || base.as_deref().is_some_and(expr_has_inout)
        }
        PackRecord(_, fields) => fields.iter().any(|(_, v)| expr_has_inout(v)),
        OwnerMapContains(_, k, _) => expr_has_inout(k),
        OwnerMapOp(_, _, k, _, input, limit) => {
            expr_has_inout(k)
                || input.as_deref().is_some_and(expr_has_inout)
                || limit.as_deref().is_some_and(expr_has_inout)
        }
        ProfileScope(label, body) => expr_has_inout(label) || expr_has_inout(body),
        If(c, a, b) | IfLet(_, c, a, b) => {
            expr_has_inout(c) || block_has_inout(a) || block_has_inout(b)
        }
        Block(b) => block_has_inout(b),
        Match(v, arms) => expr_has_inout(v) || arms.iter().any(|a| block_has_inout(&a.body)),
        Transform(_, body) => expr_has_inout(body),
        EventHandler(_, body) | Closure(_, body) => block_has_inout(body),
        Realm(_) => true,
    }
}

fn block_has_inout(b: &Block) -> bool {
    b.value.as_deref().is_some_and(expr_has_inout)
        || b.statements.iter().any(|s| match s {
            Statement::Assign(..)
            | Statement::MapSet(..)
            | Statement::MapRemove(..)
            | Statement::ArraySet(..)
            | Statement::IndexSet(..) => true,
            Statement::Let(_, _, e)
            | Statement::Var(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Discard(e)
            | Statement::Assert(e)
            | Statement::PayloadLet(_, e) => expr_has_inout(e),
            Statement::If(_, c, a, b) => {
                expr_has_inout(c) || block_has_inout(a) || block_has_inout(b)
            }
            Statement::ForArray(_, s, body)
            | Statement::ForSet(_, s, body, _)
            | Statement::ForMap(_, _, s, body) => expr_has_inout(s) || block_has_inout(body),
            Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                expr_has_inout(a) || expr_has_inout(b) || block_has_inout(body)
            }
            _ => true,
        })
}

pub(super) fn collect_block_info(
    b: &Block,
    callees: &mut HashSet<String>,
    table_only: &mut HashSet<String>,
) {
    for s in &b.statements {
        match s {
            Statement::Let(_, _, e)
            | Statement::Var(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Assign(_, e)
            | Statement::Discard(e)
            | Statement::Assert(e)
            | Statement::PayloadLet(_, e) => collect_expr_info(e, callees, table_only),
            Statement::MapSet(_, k, v, _) => {
                collect_expr_info(k, callees, table_only);
                collect_expr_info(v, callees, table_only);
            }
            Statement::MapRemove(_, k, _) => collect_expr_info(k, callees, table_only),
            Statement::ArraySet(_, i, v) | Statement::IndexSet(_, i, v) => {
                collect_expr_info(i, callees, table_only);
                collect_expr_info(v, callees, table_only);
            }
            Statement::If(_, c, a, b) => {
                collect_expr_info(c, callees, table_only);
                collect_block_info(a, callees, table_only);
                collect_block_info(b, callees, table_only);
            }
            Statement::ForArray(_, s, body)
            | Statement::ForSet(_, s, body, _)
            | Statement::ForMap(_, _, s, body) => {
                collect_expr_info(s, callees, table_only);
                collect_block_info(body, callees, table_only);
            }
            Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                collect_expr_info(a, callees, table_only);
                collect_expr_info(b, callees, table_only);
                collect_block_info(body, callees, table_only);
            }
            Statement::ForReceiver(_, _, body)
            | Statement::ForDrained(_, _, body)
            | Statement::ForOwnerMap(_, _, _, body)
            | Statement::Defer(_, body, _)
            | Statement::Spawn(_, body, _)
            | Statement::Branch(_, body, _) => collect_block_info(body, callees, table_only),
            Statement::Group { arms, .. } => {
                for (arm, _) in arms {
                    collect_block_info(arm, callees, table_only);
                }
            }
            Statement::PassOwner(op, _) => {
                if op.text != "dispose" {
                    callees.insert(op.text.clone());
                    table_only.insert(op.text.clone());
                }
            }
            Statement::OpenScope(_, _, Some((op, args))) => {
                callees.insert(op.text.clone());
                table_only.insert(op.text.clone());
                for arg in args {
                    collect_expr_info(arg, callees, table_only);
                }
            }
            _ => {}
        }
    }
    if let Some(e) = &b.value {
        collect_expr_info(e, callees, table_only);
    }
}

pub(super) fn collect_expr_info(
    e: &Expr,
    callees: &mut HashSet<String>,
    table_only: &mut HashSet<String>,
) {
    use ExprKind::*;
    match &e.kind {
        Call(n, args) | Bracket(n, args) => {
            callees.insert(n.text.clone());
            for a in args {
                collect_expr_info(a, callees, table_only);
            }
        }
        Instantiate(n, _, _, args) => {
            callees.insert(n.text.clone());
            for a in args {
                collect_expr_info(a, callees, table_only);
            }
        }
        FunctionValue(n) | InoutTransform(n) => {
            callees.insert(n.text.clone());
            table_only.insert(n.text.clone());
        }
        Invoke(base, args) | Method(base, _, args) => {
            collect_expr_info(base, callees, table_only);
            for a in args {
                collect_expr_info(a, callees, table_only);
            }
        }
        Engine(_, args)
        | Parallel(_, args)
        | RemoteEvent(_, _, _, args)
        | ChannelOp(_, _, args)
        | Signal(_, _, _, args)
        | Array(args)
        | Tuple(args)
        | Variant(_, args)
        | Primitive(_, args)
        | MathOp(_, args)
        | StringOp(_, args) => {
            for a in args {
                collect_expr_info(a, callees, table_only);
            }
        }
        RobloxPropertyRead(x, ..)
        | RemoteSend(_, _, x)
        | Not(x)
        | Neg(x)
        | BitNot(x)
        | Field(x, _)
        | CheckedPayload(x)
        | ExtractOption(x)
        | NumericUnary(_, x)
        | ConstructionBound(_, _, x)
        | Try(x)
        | Return(Some(x))
        | Rebind(x)
        | Atom(_, x)
        | Sleep(x)
        | JsonEncode(x)
        | JsonDecode(_, _, x)
        | OptionBlock(x)
        | Transform(_, x) => collect_expr_info(x, callees, table_only),
        RobloxPropertyWrite(a, _, _, b)
        | Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b) => {
            collect_expr_info(a, callees, table_only);
            collect_expr_info(b, callees, table_only);
        }
        ProfileScope(a, b) => {
            table_only.insert("$profile_scope".into());
            collect_expr_info(a, callees, table_only);
            collect_expr_info(b, callees, table_only);
        }
        Construct(_, _, fields, base) => {
            for (_, v) in fields {
                collect_expr_info(v, callees, table_only);
            }
            if let Some(b) = base {
                collect_expr_info(b, callees, table_only);
            }
        }
        PackRecord(_, fields) => {
            for (_, v) in fields {
                collect_expr_info(v, callees, table_only);
            }
        }
        OwnerMapContains(_, k, _) => collect_expr_info(k, callees, table_only),
        OwnerMapOp(_, _, k, _, input, limit) => {
            collect_expr_info(k, callees, table_only);
            if let Some(v) = input {
                collect_expr_info(v, callees, table_only);
            }
            if let Some(v) = limit {
                collect_expr_info(v, callees, table_only);
            }
        }
        If(c, a, b) | IfLet(_, c, a, b) => {
            collect_expr_info(c, callees, table_only);
            collect_block_info(a, callees, table_only);
            collect_block_info(b, callees, table_only);
        }
        Block(b) | EventHandler(_, b) | Closure(_, b) => collect_block_info(b, callees, table_only),
        Match(v, arms) => {
            collect_expr_info(v, callees, table_only);
            for arm in arms {
                collect_block_info(&arm.body, callees, table_only);
            }
        }
        Realm(RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body)) => {
            collect_block_info(body, callees, table_only);
        }
        Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => {
            collect_expr_info(x, callees, table_only);
        }
        _ => {}
    }
}

pub(super) fn block_has_extern(
    b: &Block,
    extern_fns: &HashSet<String>,
    applied: &[Applied],
    declarations: &[Declaration],
) -> bool {
    for s in &b.statements {
        let hit = match s {
            Statement::Channel(..)
            | Statement::SenderCopy(..)
            | Statement::MoveEndpoint(..)
            | Statement::PayloadLet(..)
            | Statement::UnpackRecord(..)
            | Statement::DrainOwnerMap(..)
            | Statement::ForOwnerMap(..)
            | Statement::FinishQueue(..)
            | Statement::ForReceiver(..)
            | Statement::ForDrained(..)
            | Statement::OpenScope(..)
            | Statement::Own(..)
            | Statement::MoveOwner(..)
            | Statement::PassOwner(..)
            | Statement::Spawn(..)
            | Statement::Branch(..)
            | Statement::Group { .. }
            | Statement::Drain(..)
            | Statement::Defer(..) => true,
            Statement::ForArray(_, src, body)
            | Statement::ForSet(_, src, body, _)
            | Statement::ForMap(_, _, src, body) => {
                expr_has_extern(src, extern_fns, applied, declarations)
                    || block_has_extern(body, extern_fns, applied, declarations)
            }
            Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                expr_has_extern(a, extern_fns, applied, declarations)
                    || expr_has_extern(b, extern_fns, applied, declarations)
                    || block_has_extern(body, extern_fns, applied, declarations)
            }
            Statement::MapSet(_, k, v, _)
            | Statement::IndexSet(_, k, v)
            | Statement::ArraySet(_, k, v) => {
                expr_has_extern(k, extern_fns, applied, declarations)
                    || expr_has_extern(v, extern_fns, applied, declarations)
            }
            Statement::MapRemove(_, k, _) => expr_has_extern(k, extern_fns, applied, declarations),
            Statement::Let(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Var(_, _, e)
            | Statement::Assign(_, e)
            | Statement::Discard(e)
            | Statement::Assert(e) => expr_has_extern(e, extern_fns, applied, declarations),
            Statement::If(_, c, a, b) => {
                expr_has_extern(c, extern_fns, applied, declarations)
                    || block_has_extern(a, extern_fns, applied, declarations)
                    || block_has_extern(b, extern_fns, applied, declarations)
            }
        };
        if hit {
            return true;
        }
    }
    b.value
        .as_deref()
        .is_some_and(|e| expr_has_extern(e, extern_fns, applied, declarations))
}

pub(super) fn expr_has_extern(
    e: &Expr,
    extern_fns: &HashSet<String>,
    applied: &[Applied],
    declarations: &[Declaration],
) -> bool {
    use ExprKind::*;
    match &e.kind {
        ProfileScope(..)
        | Sleep(..)
        | RemoteSend(..)
        | RemoteEvent(..)
        | Realm(..)
        | Parallel(..)
        | EventHandler(..)
        | TransferredToken(..)
        | ClosePayload(..)
        | PackRecord(..)
        | ReleaseRecord(..)
        | OwnerMapNew
        | OwnerMapContains(..)
        | OwnerMapOp(..)
        | ChannelArg(..)
        | ChannelOp(..)
        | Invoke(..)
        | Signal(..)
        | Atom(..)
        | RobloxPropertyRead(..)
        | RobloxPropertyWrite(..) => true,
        Engine(op, args) => {
            !matches!(op, engine::Operation::Spatial(sp) if sp.binding().is_none())
                || args
                    .iter()
                    .any(|a| expr_has_extern(a, extern_fns, applied, declarations))
        }
        Call(n, args) | Bracket(n, args) | Instantiate(n, _, _, args) => {
            extern_fns.contains(&n.text)
                || args
                    .iter()
                    .any(|a| expr_has_extern(a, extern_fns, applied, declarations))
        }
        FunctionValue(n) | InoutTransform(n) => extern_fns.contains(&n.text),
        Method(base, op, args) => {
            (matches!(base.ty, Some(Type::Ui(_)))
                && (matches!(
                    op.text.as_str(),
                    "mount" | "mount_state" | "update" | "display_order" | "reset_on_spawn"
                ) || (op.text == "keyed_rows"
                    && args
                        .iter()
                        .skip(1)
                        .any(|a| !matches!(a.kind, ExprKind::Closure(..) | ExprKind::FunctionValue(_))))))
                || (op.text == "sort_by"
                    && args
                        .first()
                        .is_some_and(|a| !matches!(a.kind, ExprKind::Closure(..) | ExprKind::FunctionValue(_))))
                || base
                    .ty
                    .is_some_and(|t| matches!(Applied::of(t, applied), Some(Applied::Atom(_))))
                || expr_has_extern(base, extern_fns, applied, declarations)
                || args
                    .iter()
                    .any(|a| expr_has_extern(a, extern_fns, applied, declarations))
        }
        Construct(ty, _, fields, base) => {
            matches!(ty, Type::Nominal(id) if declarations.iter().any(|d| d.id == Type::Nominal(*id) && d.resource))
                || fields
                    .iter()
                    .any(|(_, v)| expr_has_extern(v, extern_fns, applied, declarations))
                || base
                    .as_deref()
                    .is_some_and(|b| expr_has_extern(b, extern_fns, applied, declarations))
        }
        Closure(_, b) | Block(b) => block_has_extern(b, extern_fns, applied, declarations),
        If(c, a, b) | IfLet(_, c, a, b) => {
            expr_has_extern(c, extern_fns, applied, declarations)
                || block_has_extern(a, extern_fns, applied, declarations)
                || block_has_extern(b, extern_fns, applied, declarations)
        }
        Match(v, arms) => {
            expr_has_extern(v, extern_fns, applied, declarations)
                || arms
                    .iter()
                    .any(|arm| block_has_extern(&arm.body, extern_fns, applied, declarations))
        }
        ConstructionBound(_, _, x)
        | NumericUnary(_, x)
        | JsonEncode(x)
        | JsonDecode(_, _, x)
        | Return(Some(x))
        | CheckedPayload(x)
        | Rebind(x)
        | ExtractOption(x)
        | Transform(_, x)
        | Try(x)
        | Field(x, _)
        | OptionBlock(x)
        | BitNot(x)
        | Neg(x)
        | Not(x) => expr_has_extern(x, extern_fns, applied, declarations),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b) => {
            expr_has_extern(a, extern_fns, applied, declarations)
                || expr_has_extern(b, extern_fns, applied, declarations)
        }
        MathOp(_, xs)
        | StringOp(_, xs)
        | Array(xs)
        | Tuple(xs)
        | Variant(_, xs)
        | Primitive(_, xs) => xs
            .iter()
            .any(|a| expr_has_extern(a, extern_fns, applied, declarations)),
        RobloxEnum(..)
        | Scene(..)
        | Asset(..)
        | UiBuilder
        | LoopExit(_)
        | Return(None)
        | Unit
        | MoveField(_)
        | MoveRecord(_)
        | EmptySet
        | EmptyMap
        | Inout(_)
        | Int(_)
        | Number(_)
        | Bool(_)
        | String(_)
        | Name(_) => false,
    }
}

impl Emitter<'_> {
    pub(super) fn block_escapes_or_rebinds(&self, b: &Block, out: &mut HashSet<String>) {
        for s in &b.statements {
            match s {
                Statement::Let(_, _, e)
                | Statement::LetTuple(_, e)
                | Statement::Discard(e)
                | Statement::Assert(e)
                | Statement::PayloadLet(_, e) => self.expr_escapes(e, out),
                Statement::Var(n, _, e) => {
                    self.expr_escapes(e, out);
                    out.insert(n.text.clone());
                }
                Statement::Assign(place, e) => {
                    if let ExprKind::Method(base, op, args) = &e.kind {
                        if op.text == "push"
                            && Place::from_expr(base).as_ref().is_some_and(|p| same_place(p, place))
                            && !expr_has_inout(&args[0])
                        {
                            self.expr_escapes(&args[0], out);
                            continue;
                        }
                    }
                    out.insert(place.root.text.clone());
                    self.expr_escapes(e, out);
                }
                Statement::ArraySet(_, i, v) | Statement::IndexSet(_, i, v) => {
                    self.expr_escapes(i, out);
                    self.expr_escapes(v, out);
                }
                Statement::MapSet(place, k, v, _) => {
                    out.insert(place.root.text.clone());
                    self.expr_escapes(k, out);
                    self.expr_escapes(v, out);
                }
                Statement::MapRemove(place, k, _) => {
                    out.insert(place.root.text.clone());
                    self.expr_escapes(k, out);
                }
                Statement::If(_, c, a, b) => {
                    self.expr_escapes(c, out);
                    self.block_escapes_or_rebinds(a, out);
                    self.block_escapes_or_rebinds(b, out);
                }
                Statement::ForArray(_, s, body) => {
                    let mut mutated_in_body = HashSet::new();
                    stmt::block_mutates_places(body, &mut mutated_in_body);
                    let direct_read = !block_has_extern(
                        body,
                        &self.extern_fns,
                        self.applied,
                        self.declarations,
                    ) && Place::from_expr(s).as_ref().is_some_and(|p| {
                        !self.inout.contains(&p.root.text)
                            && !mutated_in_body.contains(&p.root.text)
                    });
                    if !direct_read {
                        self.expr_escapes(s, out);
                    }
                    self.block_escapes_or_rebinds(body, out);
                }
                Statement::ForSet(_, s, body, _) | Statement::ForMap(_, _, s, body) => {
                    self.expr_escapes(s, out);
                    self.block_escapes_or_rebinds(body, out);
                }
                Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                    self.expr_escapes(a, out);
                    self.expr_escapes(b, out);
                    self.block_escapes_or_rebinds(body, out);
                }
                Statement::ForReceiver(_, _, body)
                | Statement::ForDrained(_, _, body)
                | Statement::ForOwnerMap(_, _, _, body)
                | Statement::Defer(_, body, _)
                | Statement::Spawn(_, body, _)
                | Statement::Branch(_, body, _) => self.block_escapes_or_rebinds(body, out),
                Statement::Group { arms, .. } => {
                    for (arm, _) in arms {
                        self.block_escapes_or_rebinds(arm, out);
                    }
                }
                Statement::OpenScope(_, _, Some((_, args))) => {
                    for arg in args {
                        self.expr_escapes(arg, out);
                    }
                }
                _ => {}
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
            ArrayGet(base, index) => {
                if Place::from_expr(base).is_none() || expr_has_inout(index) {
                    self.expr_escapes(base, out);
                }
                self.expr_escapes(index, out);
            }
            MapGet(base, key, _) | MapOptionGet(base, key, _) | MapContains(base, key, _) => {
                if Place::from_expr(base).is_none() || expr_has_inout(key) {
                    self.expr_escapes(base, out);
                }
                self.expr_escapes(key, out);
            }
            Method(base, op, args) if matches!(op.text.as_str(), "len" | "get") => {
                if Place::from_expr(base).is_none() || args.iter().any(expr_has_inout) {
                    self.expr_escapes(base, out);
                }
                for a in args {
                    self.expr_escapes(a, out);
                }
            }
            Method(base, _, args) | Invoke(base, args) => {
                self.expr_escapes(base, out);
                for a in args {
                    self.expr_escapes(a, out);
                }
            }
            Not(x)
            | Neg(x)
            | BitNot(x)
            | Field(x, _)
            | CheckedPayload(x)
            | ExtractOption(x)
            | NumericUnary(_, x)
            | ConstructionBound(_, _, x)
            | Try(x)
            | Return(Some(x))
            | Rebind(x)
            | Atom(_, x)
            | Sleep(x)
            | JsonEncode(x)
            | JsonDecode(_, _, x)
            | RobloxPropertyRead(x, ..)
            | RemoteSend(_, _, x)
            | OptionBlock(x)
            | Transform(_, x) => self.expr_escapes(x, out),
            Bin(_, a, b)
            | ArrayRepeat(a, b)
            | Default(a, b)
            | RobloxPropertyWrite(a, _, _, b)
            | ProfileScope(a, b) => {
                self.expr_escapes(a, out);
                self.expr_escapes(b, out);
            }
            Array(xs)
            | Tuple(xs)
            | Call(_, xs)
            | Bracket(_, xs)
            | Engine(_, xs)
            | Parallel(_, xs)
            | Variant(_, xs)
            | Instantiate(_, _, _, xs)
            | Primitive(_, xs)
            | MathOp(_, xs)
            | StringOp(_, xs)
            | ChannelOp(_, _, xs)
            | RemoteEvent(_, _, _, xs)
            | Signal(_, _, _, xs) => {
                for a in xs {
                    self.expr_escapes(a, out);
                }
            }
            Construct(_, _, fields, base) => {
                for (_, v) in fields {
                    self.expr_escapes(v, out);
                }
                if let Some(b) = base {
                    self.expr_escapes(b, out);
                }
            }
            PackRecord(_, fields) => {
                for (_, v) in fields {
                    self.expr_escapes(v, out);
                }
            }
            OwnerMapContains(_, k, _) => self.expr_escapes(k, out),
            OwnerMapOp(_, _, k, _, input, limit) => {
                self.expr_escapes(k, out);
                if let Some(v) = input {
                    self.expr_escapes(v, out);
                }
                if let Some(v) = limit {
                    self.expr_escapes(v, out);
                }
            }
            If(c, a, b) | IfLet(_, c, a, b) => {
                self.expr_escapes(c, out);
                self.block_escapes_or_rebinds(a, out);
                self.block_escapes_or_rebinds(b, out);
            }
            Block(b) | EventHandler(_, b) | Closure(_, b) => self.block_escapes_or_rebinds(b, out),
            Match(v, arms) => {
                self.expr_escapes(v, out);
                for arm in arms {
                    self.block_escapes_or_rebinds(&arm.body, out);
                }
            }
            Realm(RealmExpr::Submit(_, body, _, _) | RealmExpr::Register(body)) => {
                self.block_escapes_or_rebinds(body, out);
            }
            Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => self.expr_escapes(x, out),
            _ => {}
        }
    }
}

pub(crate) fn expr_can_fail(e: &Expr) -> bool {
    use ExprKind::*;
    match &e.kind {
        Bracket(..) | Primitive(..) | ArrayGet(..) | MapGet(..) | ExtractOption(..) => true,
        Default(_, b) => expr_can_fail(b),
        IfLet(_, _, a, b) => block_can_fail(a) || block_can_fail(b),
        OptionBlock(_) => false,
        Int(_) | Number(_) | Bool(_) | String(_) | Name(_) | Unit | Inout(_)
        | FunctionValue(_) | EmptyMap | EmptySet | UiBuilder | OwnerMapNew | RobloxEnum(..)
        | Asset(..) | Scene(_) | ReleaseRecord(_) | MoveField(_) | MoveRecord(_)
        | ChannelArg(_) | ClosePayload(_) | TransferredToken(..) | LoopExit(_) | Return(None)
        | InoutTransform(_) | Transform(..) | EventHandler(..) | Closure(..) => false,
        Not(x)
        | Neg(x)
        | BitNot(x)
        | Field(x, _)
        | CheckedPayload(x)
        | NumericUnary(_, x)
        | ConstructionBound(_, _, x)
        | Try(x)
        | Return(Some(x))
        | Rebind(x)
        | Atom(_, x)
        | Sleep(x)
        | JsonEncode(x)
        | JsonDecode(_, _, x)
        | RobloxPropertyRead(x, ..)
        | RemoteSend(_, _, x) => expr_can_fail(x),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | RobloxPropertyWrite(a, _, _, b) => expr_can_fail(a) || expr_can_fail(b),
        Array(xs)
        | Tuple(xs)
        | Call(_, xs)
        | Engine(_, xs)
        | Parallel(_, xs)
        | Variant(_, xs)
        | Instantiate(_, _, _, xs)
        | MathOp(_, xs)
        | StringOp(_, xs)
        | ChannelOp(_, _, xs)
        | RemoteEvent(_, _, _, xs)
        | Signal(_, _, _, xs) => xs.iter().any(expr_can_fail),
        Method(base, _, args) | Invoke(base, args) => {
            expr_can_fail(base) || args.iter().any(expr_can_fail)
        }
        Construct(_, _, fields, base) => {
            fields.iter().any(|(_, v)| expr_can_fail(v))
                || base.as_deref().is_some_and(expr_can_fail)
        }
        PackRecord(_, fields) => fields.iter().any(|(_, v)| expr_can_fail(v)),
        OwnerMapContains(_, k, _) => expr_can_fail(k),
        OwnerMapOp(_, _, k, _, input, limit) => {
            expr_can_fail(k)
                || input.as_deref().is_some_and(expr_can_fail)
                || limit.as_deref().is_some_and(expr_can_fail)
        }
        ProfileScope(label, body) => expr_can_fail(label) || expr_can_fail(body),
        If(c, a, b) => expr_can_fail(c) || block_can_fail(a) || block_can_fail(b),
        Block(b) => block_can_fail(b),
        Match(v, arms) => expr_can_fail(v) || arms.iter().any(|a| block_can_fail(&a.body)),
        Realm(_) => true,
    }
}

fn block_can_fail(b: &Block) -> bool {
    b.value.as_deref().is_some_and(expr_can_fail)
        || b.statements.iter().any(|s| match s {
            Statement::Let(_, _, e)
            | Statement::Var(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Assign(_, e)
            | Statement::Discard(e)
            | Statement::Assert(e)
            | Statement::PayloadLet(_, e) => expr_can_fail(e),
            Statement::MapSet(_, k, v, _) => expr_can_fail(k) || expr_can_fail(v),
            Statement::MapRemove(_, k, _) => expr_can_fail(k),
            Statement::ArraySet(_, i, v) | Statement::IndexSet(_, i, v) => {
                expr_can_fail(i) || expr_can_fail(v)
            }
            Statement::If(binding, c, a, b) => {
                (binding.is_none() && expr_can_fail(c)) || block_can_fail(a) || block_can_fail(b)
            }
            Statement::ForArray(_, s, body)
            | Statement::ForSet(_, s, body, _)
            | Statement::ForMap(_, _, s, body) => expr_can_fail(s) || block_can_fail(body),
            Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
                expr_can_fail(a) || expr_can_fail(b) || block_can_fail(body)
            }
            _ => true,
        })
}
impl Emitter<'_> {
    fn root(&self, n: &Name) -> String {
        if let Some(sub) = self.param_subst.get(&n.text) {
            return sub.clone();
        }
        if let Some(index) = n.text.strip_prefix("$old") { return format!("contract_old_{index}"); }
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
            self.mutation_runtime = true;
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
            format!("seal(-{}, {{p_0 = {payload}}})", id + 1)
        } else {
            payload
        }
    }

    fn location(&self, byte: usize) -> String {
        self.source.map(|s| s.location(byte)).unwrap_or_else(|| format!("byte {byte}"))
    }

    fn runtime(&mut self) -> String {
        let mut failure = String::new();
        if self.need_failure_token || self.need_succeed || self.need_propagate || self.need_attempt {
            failure.push_str("local failure = table.freeze({})\n");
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
        // Helpers are in dependency order so a single reverse pass closes the
        // set of required definitions, including constants and local functions.
        let (source, _) = numeric::LUAU.split_once("--@end").unwrap();
        let mut selected = Vec::new();
        for section in source
            .split("--@helper ")
            .skip(1)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let (header, body) = section.split_once('\n').unwrap();
            let mut names = header.split_whitespace();
            if self.helpers.contains(names.next().unwrap()) {
                self.helpers.extend(names.map(str::to_owned));
                selected.push(body);
            }
        }
        let mut out = if selected.iter().any(|body| body.contains("numeric.")) {
            String::from("local numeric = {}\n")
        } else {
            String::new()
        };
        for body in selected.into_iter().rev() {
            out.push_str(body);
        }
        out.push_str(&failure);
        if self.release {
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
                    status: if proof.is_some() { "elided" } else { "retained" },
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
                    status: if proof.is_some() { "elided" } else { "retained" },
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

    pub(super) fn needs_wire_pack(&self, ty: Type) -> bool {
        fn check(
            this: &Emitter<'_>,
            ty: Type,
            seen: &mut Vec<Type>,
        ) -> bool {
            if seen.contains(&ty) {
                return false;
            }
            seen.push(ty);
            let res = match ty {
                Type::Nominal(id) => this
                    .declarations
                    .iter()
                    .find(|d| d.id == Type::Nominal(id))
                    .is_some_and(|decl| match &decl.shape {
                        Shape::Record(fields) => fields.iter().any(|(_, ft)| check(this, *ft, seen)),
                        Shape::Enum(variants) => variants.iter().any(|(_, fields)| {
                            fields.iter().any(|(_, ft)| check(this, *ft, seen))
                        }),
                    }),
                Type::Applied(id) => match &this.applied[id] {
                    Applied::Array(t) => {
                        array_uses_sentinel(*t, this.applied) || check(this, *t, seen)
                    }
                    Applied::Map(_, v) => {
                        matches!(Applied::of(*v, this.applied), Some(Applied::Option(_)))
                            || check(this, *v, seen)
                    }
                    Applied::Option(inner) => check(this, *inner, seen),
                    Applied::Result(a, b) => check(this, *a, seen) || check(this, *b, seen),
                    Applied::Tuple(ts) => ts.iter().any(|&t| check(this, t, seen)),
                    _ => false,
                },
                _ => false,
            };
            seen.pop();
            res
        }
        check(self, ty, &mut Vec::new())
    }

    pub(super) fn wire_pack_expr(&self, ty: Type, val: &str) -> String {
        if !self.needs_wire_pack(ty) {
            return val.to_owned();
        }
        match ty {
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
                            if self.needs_wire_pack(*ft) {
                                let sub = self.wire_pack_expr(*ft, &format!("_r.f_{}", n.text));
                                write!(body, "_r.f_{} = {sub}; ", n.text).unwrap();
                            }
                        }
                    }
                    Shape::Enum(variants) => {
                        for (tag, fields) in variants {
                            let nested: Vec<_> = fields
                                .iter()
                                .enumerate()
                                .filter(|(_, (_, ft))| self.needs_wire_pack(*ft))
                                .collect();
                            if !nested.is_empty() {
                                write!(body, "if _r.tag == '{}' then ", tag.text).unwrap();
                                for (i, (_, ft)) in nested {
                                    let sub = self.wire_pack_expr(*ft, &format!("_r.p_{i}"));
                                    write!(body, "_r.p_{i} = {sub}; ").unwrap();
                                }
                                body.push_str("end; ");
                            }
                        }
                    }
                }
                format!("(function(): any {body}return _r end)()")
            }
            Type::Applied(id) => match &self.applied[id] {
                Applied::Tuple(ts) => {
                    let mut body = format!("local _r: any = table.clone({val} :: any); ");
                    for (i, t) in ts.iter().enumerate() {
                        if self.needs_wire_pack(*t) {
                            let sub = self.wire_pack_expr(*t, &format!("_r.f_{i}"));
                            write!(body, "_r.f_{i} = {sub}; ").unwrap();
                        }
                    }
                    format!("(function(): any {body}return _r end)()")
                }
                Applied::Result(ok, err) => {
                    let mut body = format!("local _r: any = table.clone({val} :: any); ");
                    if self.needs_wire_pack(*ok) {
                        let sub = self.wire_pack_expr(*ok, "_r.p_0");
                        write!(body, "if _r.tag == 'Ok' then _r.p_0 = {sub} end; ").unwrap();
                    }
                    if self.needs_wire_pack(*err) {
                        let sub = self.wire_pack_expr(*err, "_r.p_0");
                        write!(body, "if _r.tag == 'Err' then _r.p_0 = {sub} end; ").unwrap();
                    }
                    format!("(function(): any {body}return _r end)()")
                }
                Applied::Option(inner) => {
                    let boxed = self.applied[id].boxed(self.applied);
                    if boxed {
                        let sub = self.wire_pack_expr(*inner, "_r.p_0");
                        format!(
                            "(function(): any local _o: any = {val}; if _o == nil then return nil end; local _r: any = table.clone(_o); _r.p_0 = {sub}; return _r end)()"
                        )
                    } else {
                        let sub = self.wire_pack_expr(*inner, "_o");
                        format!(
                            "(function(): any local _o: any = {val}; if _o == nil then return nil end; return {sub} end)()"
                        )
                    }
                }
                Applied::Array(t) => {
                    let sent = array_uses_sentinel(*t, self.applied);
                    let inner_pack = self.needs_wire_pack(*t);
                    let step = if sent && inner_pack {
                        let sub = self.wire_pack_expr(*t, "_e");
                        format!("if _e == present_none then _r[_i] = {{__pn = true}} else _r[_i] = {sub} end")
                    } else if sent {
                        "if _e == present_none then _r[_i] = {__pn = true} end".to_owned()
                    } else {
                        let sub = self.wire_pack_expr(*t, "_e");
                        format!("_r[_i] = {sub}")
                    };
                    format!(
                        "(function(): any local _r: any = table.clone({val} :: any); for _i, _e in _r do {step} end; return _r end)()"
                    )
                }
                Applied::Map(k, v) => {
                    let depth = self.map_key_depth(*k);
                    let val_opt = matches!(Applied::of(*v, self.applied), Some(Applied::Option(_)));
                    let inner_pack = self.needs_wire_pack(*v);
                    let leaf_step = if val_opt && inner_pack {
                        let sub = self.wire_pack_expr(*v, "_e");
                        format!("if _e == present_none then _c[_k] = {{__pn = true}} else _c[_k] = {sub} end")
                    } else if val_opt {
                        "if _e == present_none then _c[_k] = {__pn = true} end".to_owned()
                    } else {
                        let sub = self.wire_pack_expr(*v, "_e");
                        format!("_c[_k] = {sub}")
                    };
                    if depth == 1 {
                        format!(
                            "(function(): any local _c: any = table.clone({val} :: any); for _k, _e in _c do {leaf_step} end; return _c end)()"
                        )
                    } else {
                        format!(
                            "(function(): any local function _walk(_node: any, _d: number): any local _c: any = table.clone(_node); if _d == 1 then for _k, _e in _c do {leaf_step} end else for _k, _sub in _c do _c[_k] = _walk(_sub, _d - 1) end end; return _c end; return _walk({val}, {depth}) end)()"
                        )
                    }
                }
                _ => val.to_owned(),
            },
            _ => val.to_owned(),
        }
    }

    pub(super) fn needs_restamp(&self, ty: Type) -> bool {
        fn check(
            this: &Emitter<'_>,
            ty: Type,
            seen: &mut Vec<Type>,
        ) -> bool {
            if seen.contains(&ty) {
                return false;
            }
            seen.push(ty);
            let res = match ty {
                Type::Spatial(_) => true,
                Type::Nominal(id) => {
                    this.needs_seal(ty)
                        || this
                            .declarations
                            .iter()
                            .find(|d| d.id == Type::Nominal(id))
                            .is_some_and(|decl| match &decl.shape {
                                Shape::Record(fields) => {
                                    fields.iter().any(|(_, ft)| check(this, *ft, seen))
                                }
                                Shape::Enum(variants) => variants.iter().any(|(_, fields)| {
                                    fields.iter().any(|(_, ft)| check(this, *ft, seen))
                                }),
                            })
                }
                Type::Applied(id) => match &this.applied[id] {
                    Applied::Map(..) => true,
                    Applied::Tuple(ts) => {
                        this.needs_seal(ty) || ts.iter().any(|&t| check(this, t, seen))
                    }
                    Applied::Result(a, b) => {
                        this.needs_seal(ty) || check(this, *a, seen) || check(this, *b, seen)
                    }
                    Applied::Option(inner) => {
                        (this.applied[id].boxed(this.applied) && this.needs_seal(ty))
                            || check(this, *inner, seen)
                    }
                    Applied::Array(t) => {
                        array_uses_sentinel(*t, this.applied) || check(this, *t, seen)
                    }
                    _ => false,
                },
                _ => false,
            };
            seen.pop();
            res
        }
        check(self, ty, &mut Vec::new())
    }

    pub(super) fn restamp_expr(&self, ty: Type, val: &str) -> String {
        if !self.needs_restamp(ty) {
            return val.to_owned();
        }
        match ty {
            Type::Spatial(k) => {
                if k == spatial::Kind::Font {
                    format!("engine.spatial.font({val}.family, engine.spatial.literal('FontWeight', {{{val}.weight}}), engine.spatial.literal('FontStyle', {{{val}.style}}))")
                } else {
                    format!("engine.spatial.literal('{}', table.clone({val} :: any))", k.name())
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
                            if self.needs_restamp(*ft) {
                                let sub = self.restamp_expr(*ft, &format!("_r.f_{}", n.text));
                                write!(body, "_r.f_{} = {sub}; ", n.text).unwrap();
                            }
                        }
                    }
                    Shape::Enum(variants) => {
                        for (tag, fields) in variants {
                            let nested: Vec<_> = fields
                                .iter()
                                .enumerate()
                                .filter(|(_, (_, ft))| self.needs_restamp(*ft))
                                .collect();
                            if !nested.is_empty() {
                                write!(body, "if _r.tag == '{}' then ", tag.text).unwrap();
                                for (i, (_, ft)) in nested {
                                    let sub = self.restamp_expr(*ft, &format!("_r.p_{i}"));
                                    write!(body, "_r.p_{i} = {sub}; ").unwrap();
                                }
                                body.push_str("end; ");
                            }
                        }
                    }
                }
                let finish = if self.needs_seal(ty) {
                    format!("seal({id}, _r)")
                } else {
                    "table.freeze(_r)".to_owned()
                };
                format!("(function(): any {body}return {finish} end)()")
            }
            Type::Applied(id) => match &self.applied[id] {
                Applied::Tuple(ts) => {
                    let mut body = format!("local _r: any = table.clone({val} :: any); ");
                    for (i, t) in ts.iter().enumerate() {
                        if self.needs_restamp(*t) {
                            let sub = self.restamp_expr(*t, &format!("_r.f_{i}"));
                            write!(body, "_r.f_{i} = {sub}; ").unwrap();
                        }
                    }
                    let finish = if self.needs_seal(ty) {
                        format!("seal(-{}, _r)", id + 1)
                    } else {
                        "table.freeze(_r)".to_owned()
                    };
                    format!("(function(): any {body}return {finish} end)()")
                }
                Applied::Result(ok, err) => {
                    let mut body = format!("local _r: any = table.clone({val} :: any); ");
                    if self.needs_restamp(*ok) {
                        let sub = self.restamp_expr(*ok, "_r.p_0");
                        write!(body, "if _r.tag == 'Ok' then _r.p_0 = {sub} end; ").unwrap();
                    }
                    if self.needs_restamp(*err) {
                        let sub = self.restamp_expr(*err, "_r.p_0");
                        write!(body, "if _r.tag == 'Err' then _r.p_0 = {sub} end; ").unwrap();
                    }
                    let finish = if self.needs_seal(ty) {
                        format!("seal(-{}, _r)", id + 1)
                    } else {
                        "table.freeze(_r)".to_owned()
                    };
                    format!("(function(): any {body}return {finish} end)()")
                }
                Applied::Option(inner) => {
                    let boxed = self.applied[id].boxed(self.applied);
                    if boxed {
                        let sub = if self.needs_restamp(*inner) {
                            format!("_r.p_0 = {}; ", self.restamp_expr(*inner, "_r.p_0"))
                        } else {
                            String::new()
                        };
                        let finish = if self.needs_seal(ty) {
                            format!("seal(-{}, _r)", id + 1)
                        } else {
                            "table.freeze(_r)".to_owned()
                        };
                        format!(
                            "(function(): any local _o: any = {val}; if _o == nil then return nil end; local _r: any = table.clone(_o); {sub}return {finish} end)()"
                        )
                    } else {
                        let sub = self.restamp_expr(*inner, "_o");
                        format!(
                            "(function(): any local _o: any = {val}; if _o == nil then return nil end; return {sub} end)()"
                        )
                    }
                }
                Applied::Array(t) => {
                    let sent = array_uses_sentinel(*t, self.applied);
                    let inner_rs = self.needs_restamp(*t);
                    let step = if sent && inner_rs {
                        let sub = self.restamp_expr(*t, "_e");
                        format!("if type(_e) == 'table' and rawget(_e :: any, '__pn') == true then _r[_i] = present_none else _r[_i] = {sub} end")
                    } else if sent {
                        "if type(_e) == 'table' and rawget(_e :: any, '__pn') == true then _r[_i] = present_none end".to_owned()
                    } else {
                        let sub = self.restamp_expr(*t, "_e");
                        format!("_r[_i] = {sub}")
                    };
                    format!(
                        "(function(): any local _r: any = table.clone({val} :: any); for _i, _e in _r do {step} end; return table.freeze(_r) end)()"
                    )
                }
                Applied::Map(k, v) => {
                    let depth = self.map_key_depth(*k);
                    let val_opt = matches!(Applied::of(*v, self.applied), Some(Applied::Option(_)));
                    let inner_rs = self.needs_restamp(*v);
                    let leaf_step = if val_opt && inner_rs {
                        let sub = self.restamp_expr(*v, "_e");
                        format!("if type(_e) == 'table' and rawget(_e :: any, '__pn') == true then _c[_k] = present_none else _c[_k] = {sub} end")
                    } else if val_opt {
                        "if type(_e) == 'table' and rawget(_e :: any, '__pn') == true then _c[_k] = present_none end".to_owned()
                    } else if inner_rs {
                        let sub = self.restamp_expr(*v, "_e");
                        format!("_c[_k] = {sub}")
                    } else {
                        String::new()
                    };
                    if depth == 1 {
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

    fn checked_callable(&mut self, value: &Expr) -> String {
        let Some(Type::Applied(id)) = value.ty else {
            unreachable!()
        };
        format!("callable_body({}, -{})", self.expr(value), id + 1)
    }
    fn guard(&mut self, ty: Type, v: &str) -> String {
        match ty {
            Type::Owner(kind) => format!("task_state.valid({v}, {})",kind.abi_tag()),
            Type::Realm(RealmType::Spawner(mask)) => format!("task_state.valid({v}, 'spawner:{mask}')"),
            Type::Realm(RealmType::AppScope) => {
                self.need_realm_host = true;
                format!("(realm_host ~= nil and {v} == realm_host.app)")
            }
            Type::Ui(kind) => format!("ui_runtime.valid({v}, '{kind:?}')"),
            Type::Realm(_) => "false".into(),
            Type::Spatial(k) => format!("engine.spatial.valid({v}, '{}')", k.name()),
            Type::Engine(class) => format!("engine.valid({v}, '{}')", class.name()),
            Type::Unit => format!("{v} == true"),
            Type::Param(_) => "true".into(),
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
                Applied::Endpoint(..) => format!("nominal_types[{v}] == -{}",id+1),
                Applied::Callable(_) => format!("callable_body({v}, -{}) ~= nil", id + 1),
                Applied::Array(t) => {
                    self.need_valid_array = true;
                    if array_uses_sentinel(t, self.applied) {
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
                Applied::Atom(_) | Applied::Set(_) | Applied::Map(..) | Applied::Tuple(_) | Applied::Result(_, _) => {
                    format!("type({v}) == 'table' and nominal_types[{v}] == -{}", id + 1)
                }
            },
            Type::Nominal(id) => format!("type({v}) == 'table' and nominal_types[{v}] == {id}"),
            Type::Asset(k) => format!("valid{}({v})", k.name()),
            Type::Bytes => format!("type({v}) == 'string'"),
            Type::String => format!("type({v}) == 'string' and utf8.len({v}) ~= nil"),
            Type::Bool => format!("type({v}) == 'boolean'"),
            Type::Refined(bounds) => format!(
                "type({v}) == 'number' and {v} >= {:e} and {v} <= {:e}", bounds.lower(), bounds.upper()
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
            ty = item;
        }
        levels
    }

    fn entry_guards(&mut self, f: &Function) -> String {
        let mut out = String::new();
        for (p, ty) in &f.params {
            let v = if self.inout.contains(&p.text) {
                if self.release {
                    writeln!(out, "    assert(type(v_{n}) == 'table' and type(v_{n}.get) == 'function' and type(v_{n}.set) == 'function', 'E0301')", n=p.text).unwrap();
                } else {
                    writeln!(out, "    assert(type(v_{n}) == 'table' and type(v_{n}.get) == 'function' and type(v_{n}.set) == 'function', 'E0301: invalid inout argument {n}')", n=p.text).unwrap();
                }
                writeln!(out, "    local guard_{} = {}", p.text, self.root(p)).unwrap();
                format!("guard_{}", p.text)
            } else {
                format!("v_{}", p.text)
            };
            let condition = if matches!(ty, Type::Number) {
                // The operand is a local, including the saved value of an inout
                // argument. These comparisons reject both infinities and NaN.
                format!("type({v}) == 'number' and {v} > -math.huge and {v} < math.huge")
            } else if let Type::Param(i) = *ty {
                if let Some(bound) = f.bounds.get(i as usize).copied().flatten() {
                    self.guard(bound, &v)
                } else if (f.dense & (1u8 << i)) != 0 {
                    format!("{v} ~= nil")
                } else {
                    "true".into()
                }
            } else {
                self.guard(*ty, &v)
            };
            if ty.is_number() {
                if self.release {
                    writeln!(out, "    if not ({condition}) then error('E0301') end").unwrap();
                } else {
                    writeln!(out, "    if not ({condition}) then error('E0301: invalid argument {}') end", p.text).unwrap();
                }
            } else if self.release {
                writeln!(out, "    assert({condition}, 'E0301')").unwrap();
            } else {
                writeln!(out, "    assert({condition}, 'E0301: invalid argument {}')", p.text).unwrap();
            }
            if matches!(ty, Type::Int | Type::I32 | Type::U32)
                || matches!(
                    Applied::of(*ty, self.applied),
                    Some(Applied::Option(Type::Int | Type::I32 | Type::U32))
                )
            {
                writeln!(out, "    if {v} == 0 then {v} = 0 end").unwrap();
            }
            // Own external array values before calling game code, even when
            // this entry only packs the array in a nominal record for later.
            let (item, optional) = match Applied::of(*ty, self.applied) {
                Some(Applied::Option(inner)) => (inner, true),
                _ => (*ty, false),
            };
            let levels = self.array_levels(item);
            if levels != 0 {
                self.copies.push(format!("{} {}: snapshot mutable native arrays on entry",self.location(p.span.start),p.text));
                let snap = if levels == 1 {
                    self.need_array_snapshot_1 = true;
                    format!("array_snapshot_1({v})")
                } else {
                    self.need_array_snapshot = true;
                    format!("array_snapshot({v}, {levels})")
                };
                if optional {
                    writeln!(out,"    if {v} ~= nil then {v} = {snap} end").unwrap();
                } else {
                    writeln!(out,"    {v} = {snap}").unwrap();
                }
            }
            if self.inout.contains(&p.text) {
                let n = &p.text;
                let annotation = ty.annotation(self.applied);
                let freeze_stmt = if self.has_spatial {
                    match module::spatial_wrap_kind(*ty, self.applied, self.declarations) {
                        Some(kind) => format!("value = {}; ", module::wrap_spatial_value("value", kind)),
                        None => String::new(),
                    }
                } else {
                    String::new()
                };
                // The exclusive loan keeps the validated entry value current until a source write.
                writeln!(out, "    local set_{n} = v_{n}.set").unwrap();
                writeln!(out, "    v_{n} = {{get = function(): {annotation} return {v} end, set = function(value: {annotation}) {freeze_stmt}{v} = value; set_{n}(value) end}}").unwrap();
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
}

struct IdentSpan {
    start: usize,
    end: usize,
    after_dot_or_colon: bool,
    after_function_kw: bool,
    before_lparen: bool,
}

fn is_local_mangle_target(tok: &str, after_dot_or_colon: bool) -> bool {
    !after_dot_or_colon
        && (tok == "v__"
            || tok.starts_with("v_")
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

/// Token-aware per-function Luau identifier mangler.
/// Renames compiler-prefixed local variables (`v_*`, `io_*`, `guard_*`, `set_*`, `_tup_*`)
/// and module-local functions (`f_*` in `local_fn_map`) while preserving strings,
/// comments, property/field accesses, record keys, and exported symbols.
pub(super) fn mangle_luau_chunk(
    src: &str,
    local_fn_map: &HashMap<String, String>,
    need_offset_map: bool,
) -> (String, Vec<usize>) {
    let bytes = src.as_bytes();
    let mut spans = Vec::new();
    let mut prev = PrevToken::Other;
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
            spans.push(IdentSpan {
                start,
                end: i,
                after_dot_or_colon: prev == PrevToken::DotOrColon,
                after_function_kw: prev == PrevToken::FunctionKw,
                before_lparen,
            });
            prev = if &src[start..i] == "function" {
                PrevToken::FunctionKw
            } else {
                PrevToken::Other
            };
            continue;
        }
        if b == b'.' {
            if bytes.get(i + 1) == Some(&b'.') {
                i += if bytes.get(i + 2) == Some(&b'.') { 3 } else { 2 };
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
        i += 1;
        prev = PrevToken::Other;
    }

    let mut forbidden: HashSet<&str> = [
        "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in",
        "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
    ]
    .into_iter()
    .collect();
    for s in &spans {
        let tok = &src[s.start..s.end];
        let fn_hit = !s.after_dot_or_colon
            && (s.after_function_kw || s.before_lparen)
            && tok
                .strip_prefix("f_")
                .is_some_and(|rest| local_fn_map.contains_key(rest));
        if !fn_hit && !is_local_mangle_target(tok, s.after_dot_or_colon) {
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
        let replacement: Option<&str> = if !s.after_dot_or_colon
            && (s.after_function_kw || s.before_lparen)
            && tok
                .strip_prefix("f_")
                .is_some_and(|rest| local_fn_map.contains_key(rest))
        {
            tok.strip_prefix("f_")
                .and_then(|rest| local_fn_map.get(rest).map(String::as_str))
        } else if is_local_mangle_target(tok, s.after_dot_or_colon) {
            if tok == "v__" {
                Some("_")
            } else {
                let mapped = local_map.entry(tok).or_insert_with(|| {
                    if tok.starts_with("v__") {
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
            }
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
