mod arithmetic;
mod block;
#[path = "check/callable.rs"]
mod callables;
mod channel;
pub(crate) mod diagnostics;
mod expr;
#[path = "check/engine.rs"]
mod handles;
#[path = "check/generic.rs"]
mod instantiation;
mod model;
mod owners;
mod payload;
mod realm;
mod records;
mod remote_events;
mod roblox;
mod shared;
mod spawner;
mod task_scope;
mod ui;
use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
struct CaptureCandidate {
    declaration: usize,
    consumed_at_entry: bool,
    shadowed: bool,
    used: std::rc::Rc<std::cell::Cell<Option<Span>>>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Access {
    Read,
    Write,
}

struct EntrySnapshots {
    roots: HashSet<String>,
    places: std::cell::RefCell<Vec<Place>>,
}

#[derive(Clone, Default)]
struct Locals {
    // Ambient Luau locals for the current lexical scope (loop state,
    // match subjects, if-let results and host inout guards).
    generated_slots: usize,
    connection_result: bool,
    post_snapshots: Option<std::rc::Rc<EntrySnapshots>>,
    // Only immutable direct copies of a locally allocated scope have a known origin.
    scope_origins: HashMap<String, usize>,
    forbidden_spawners: HashSet<String>,
    scopes: HashMap<String, tasks::ScopeState>,
    owner_types: HashMap<String, OwnerKind>,
    incoming: Vec<Name>,
    incoming_endpoints: Vec<Name>,
    endpoints: HashMap<String, channels::Endpoint>,
    // Shared across nested blocks while resolving a submitted task's free endpoints.
    capture_uses: HashMap<String, CaptureCandidate>,
    receiver_outer: Option<HashSet<String>>,
    task_defer: bool,
    arm_result: bool,
    arm_places: HashMap<String, std::rc::Rc<std::cell::Cell<Option<Access>>>>,
    arm_owners: HashMap<String, std::rc::Rc<std::cell::Cell<bool>>>,
    captured_places: HashSet<String>,
    loans: Vec<Place>,
    types: HashMap<String, Type>,
    // Exact immutable values survive capture independently of flow-sensitive guards.
    constant_numbers: HashMap<String, f64>,
    nonzero: HashSet<String>,
    nonacquiring_bindings: HashSet<String>,
    external_places: HashSet<String>,
    // Each mutable binding records the failure depth at its introduction.
    places: HashMap<String, usize>,
    failure_depth: usize,
}

fn block_always_exits(block: &Block, include_loop_exit: bool) -> bool {
    fn exits(expr: &Expr, include_loop_exit: bool) -> bool {
        match &expr.kind {
            ExprKind::Return(_) => true,
            ExprKind::LoopExit(_) => include_loop_exit,
            ExprKind::CheckedPayload(inner) => exits(inner, include_loop_exit),
            ExprKind::Block(body) => block_always_exits(body, include_loop_exit),
            ExprKind::If(_, yes, no) | ExprKind::IfLet(_, _, yes, no) => {
                block_always_exits(yes, include_loop_exit)
                    && block_always_exits(no, include_loop_exit)
            }
            ExprKind::Match(_, arms) => {
                !arms.is_empty()
                    && arms
                        .iter()
                        .all(|arm| block_always_exits(&arm.body, include_loop_exit))
            }
            _ => false,
        }
    }
    block
        .value
        .as_deref()
        .is_some_and(|e| exits(e, include_loop_exit))
        || block.statements.iter().any(|stmt| match stmt {
            Statement::Discard(expr) => exits(expr, include_loop_exit),
            Statement::If(_, _, yes, no) => {
                block_always_exits(yes, include_loop_exit)
                    && block_always_exits(no, include_loop_exit)
            }
            _ => false,
        })
}

// A branch that leaves the iteration never reaches its following statement.
fn exits_iteration(block: &Block) -> bool {
    block_always_exits(block, true)
}

pub(crate) fn block_always_returns(block: &Block) -> bool {
    block_always_exits(block, false)
}

fn take_expr(e: &mut Expr) -> Expr {
    std::mem::replace(
        e,
        Expr {
            kind: ExprKind::Unit,
            span: e.span,
            ty: None,
        },
    )
}

fn take_boxed(e: &mut Box<Expr>) -> Box<Expr> {
    Box::new(take_expr(e))
}

fn rebind_callable(e: &mut Expr, actual_ty: Type) {
    let value = std::mem::replace(&mut e.kind, ExprKind::Bool(false));
    e.kind = ExprKind::Rebind(Box::new(Expr {
        kind: value,
        span: e.span,
        ty: Some(actual_ty),
    }));
}

pub(super) fn literal_number(e: &Expr) -> Option<f64> {
    match &e.kind {
        ExprKind::Int(n) => Some(*n as f64),
        ExprKind::Number(n) => Some(*n),
        ExprKind::Neg(a) => literal_number(a).map(|x| -x),
        _ => None,
    }
}

// Temporary slots available to a single lifted statement. Larger
// operations get a separate Luau function frame during emission.
pub(super) const STATEMENT_SCRATCH: usize = 3;

impl Locals {
    fn reserve_slots(&mut self, count: usize, span: Span) -> Result<()> {
        self.generated_slots += count;
        // Keep room for a statement's result and scratch values, e.g.
        // an unpacked tuple or a direct inout return. Sibling blocks
        // inherit independent copies, so their costs never add up.
        let visible = self.types.len() + self.scopes.len() + self.endpoints.len();
        if visible + self.generated_slots + STATEMENT_SCRATCH > 200 {
            return Err(error(
                "E0302",
                span,
                "binding budget exceeds 200 Luau locals including generated temporaries; split the function or group related values in a record",
            ));
        }
        Ok(())
    }

    fn fresh_temp_name(&self, prefix: &str, span: Span) -> Name {
        let mut text = format!("{prefix}{}", span.start);
        while self.types.contains_key(&text)
            || self.scopes.contains_key(&text)
            || self.endpoints.contains_key(&text)
        {
            text.push('_');
        }
        Name { text, span }
    }

    fn register_capture_candidates(
        &mut self,
        outer: &Locals,
        owners: &[Name],
        accept: impl Fn(channels::Endpoint) -> bool,
    ) {
        for name in owners {
            if outer.shadows_capture(name) {
                continue;
            }
            let ep = outer.endpoints[&name.text];
            if !accept(ep) {
                continue;
            }
            self.endpoints.insert(name.text.clone(), ep);
            if !ep.consumed {
                self.incoming_endpoints.push(name.clone());
            }
            self.capture_uses.insert(
                name.text.clone(),
                CaptureCandidate {
                    declaration: name.span.start,
                    consumed_at_entry: ep.consumed,
                    used: Default::default(),
                    shadowed: false,
                },
            );
        }
    }

    fn require_open(&self, n: &Name) -> Result<()> {
        tasks::require_open(&self.scopes, n)?;
        if let Some(used) = self.arm_owners.get(&n.text) {
            used.set(true);
        }
        Ok(())
    }

    fn record_endpoint_use(&self, n: &Name) {
        if let Some(candidate) = self.capture_uses.get(&n.text).filter(|c| !c.shadowed) {
            candidate.used.set(Some(n.span));
        }
    }

    fn shadow_unused_capture(&mut self, n: &Name) {
        if let Some(candidate) = self.capture_uses.get_mut(&n.text) {
            if !candidate.shadowed
                && candidate.used.get().is_none()
                && (candidate.consumed_at_entry || !self.endpoints[&n.text].consumed)
            {
                candidate.shadowed = true;
                self.endpoints.remove(&n.text);
            }
        }
    }

    fn shadows_capture(&self, owner: &Name) -> bool {
        self.capture_uses
            .get(&owner.text)
            .is_some_and(|c| c.declaration == owner.span.start && c.shadowed)
    }

    fn speculative(&self) -> Self {
        let mut scope = self.clone();
        scope.failure_depth += 1;
        scope
    }

    fn available(&self, place: &Place, span: Span) -> Result<()> {
        if self.loans.iter().any(|loan| loan.overlaps(place)) {
            return Err(error(
                "E0212",
                span,
                "place overlaps an exclusive inout argument",
            ));
        }
        Ok(())
    }

    fn writable(&self, n: &Name) -> Result<Type> {
        let ty = self
            .types
            .get(&n.text)
            .ok_or_else(|| error("E0204", n.span, "unknown binding"))?;
        let depth = self
            .places
            .get(&n.text)
            .ok_or_else(|| error("E0211", n.span, "assignment requires a mutable place"))?;
        if *depth < self.failure_depth {
            return Err(error(
                "E0210",
                n.span,
                "failure context cannot write an outer place",
            ));
        }
        Ok(*ty)
    }

    fn guarded(&self, cond: &Expr, truth: bool) -> Self {
        let mut result = self.clone();
        result.record_guard(cond, truth);
        result
    }

    fn record_guard(&mut self, cond: &Expr, truth: bool) {
        fn negate(op: Op) -> Op {
            match op {
                Op::Eq => Op::Ne,
                Op::Ne => Op::Eq,
                Op::Lt => Op::Ge,
                Op::Le => Op::Gt,
                Op::Gt => Op::Le,
                Op::Ge => Op::Lt,
                other => other,
            }
        }
        fn proves_nonzero(op: Op, c: f64) -> bool {
            match op {
                Op::Ne => c == 0.0,
                Op::Eq => c != 0.0,
                Op::Gt => c >= 0.0,
                Op::Ge => c > 0.0,
                Op::Lt => c <= 0.0,
                Op::Le => c < 0.0,
                _ => false,
            }
        }
        match &cond.kind {
            ExprKind::Not(c) => self.record_guard(c, !truth),
            ExprKind::Bin(Op::And, a, b) if truth => {
                self.record_guard(a, true);
                self.record_guard(b, true);
            }
            ExprKind::Bin(Op::Or, a, b) if !truth => {
                self.record_guard(a, false);
                self.record_guard(b, false);
            }
            ExprKind::Bin(op, a, b) => {
                let eff = if truth { *op } else { negate(*op) };
                let flipped = eff.flip_comparison().unwrap_or(eff);
                for (value, lit, cmp) in [(a, b, eff), (b, a, flipped)] {
                    let Some(c) = arithmetic::constant_number(lit, self) else {
                        continue;
                    };
                    if !proves_nonzero(cmp, c) {
                        continue;
                    }
                    let target = match &value.kind {
                        ExprKind::Name(n) => Some(n),
                        ExprKind::MathOp(numeric::MathOp::Abs, args) => match args.as_slice() {
                            [Expr {
                                kind: ExprKind::Name(n),
                                ..
                            }] => Some(n),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(n) = target {
                        if !self.places.contains_key(&n.text) {
                            self.nonzero.insert(n.text.clone());
                        }
                    }
                }
            }
            _ => (),
        }
    }

    fn known_nonzero(&self, e: &Expr) -> bool {
        arithmetic::constant_number(e, self).is_some_and(|x| x != 0.0) || self.nonzero_by_bounds(e)
    }

    fn nonzero_by_bounds(&self, e: &Expr) -> bool {
        if matches!(e.ty, Some(Type::Refined(bounds)) if !bounds.contains(0.0))
            || matches!(&e.kind, ExprKind::Name(n) if self.nonzero.contains(&n.text))
        {
            return true;
        }
        match &e.kind {
            ExprKind::NumericUnary(numeric::Unary::ToNumber, inner) => {
                self.nonzero_by_bounds(inner)
            }
            ExprKind::MathOp(numeric::MathOp::Max, args) if args.len() == 2 => args
                .iter()
                .any(|arg| arithmetic::constant_number(arg, self).is_some_and(|c| c > 0.0)),
            ExprKind::MathOp(numeric::MathOp::Min, args) if args.len() == 2 => args
                .iter()
                .any(|arg| arithmetic::constant_number(arg, self).is_some_and(|c| c < 0.0)),
            ExprKind::MathOp(numeric::MathOp::Clamp, args) if args.len() == 3 => {
                let hi = arithmetic::constant_number(&args[2], self);
                (arithmetic::constant_number(&args[1], self).is_some_and(|c| c > 0.0)
                    && hi.is_some_and(|c| c > 0.0))
                    || hi.is_some_and(|c| c < 0.0)
            }
            _ => false,
        }
    }
}

#[derive(Clone)]
pub(super) struct Signature {
    acquires: bool,
    bounds: Vec<Option<Type>>,
    data_bounds: generic::DataBounds,
    type_params: u8,
    specialize: bool,
    symbol: String,
    effects: EffectContract,
    local_index: Option<usize>,
    params: Vec<Type>,
    inout: Vec<bool>,
    result: Type,
}
struct Checker {
    leading_minus_refs: HashSet<usize>,
    test_services: Option<std::collections::BTreeSet<crate::providers::Service>>,
    enum_aliases: HashMap<String, Type>,
    uses_roblox_enum: bool,
    uses_native: bool,
    constants: HashMap<String, constants::Constant>,
    constant_records: HashSet<usize>,
    references: Vec<(Span, String)>,
    address_taken: HashSet<String>,
    // Construction and deferred registration do not invoke a callable.
    // Keep evidence for its eventual invocation at a synchronous boundary.
    nonacquiring_literals: HashSet<(usize, usize)>,
    acquires: bool,
    realm: packages::Realm,
    bounds: Vec<Option<Type>>,
    data_bounds: generic::DataBounds,
    pending: Option<usize>,
    prefix: String,
    applied: Vec<Applied>,
    enclosing_result: Option<Type>,
    propagates: bool,
    early_returns: bool,
    first_local_declaration: usize,
    imported_enums: HashSet<usize>,
    declarations: HashMap<usize, Declaration>,
    functions: HashMap<String, Signature>,
    scoped_functions: HashMap<String, HashMap<usize, Signature>>,
    current_file: usize,
    context: EffectContract,
    authority: Effects,
}

fn check_deinit_effects(authority: &Effects, acquires: bool, span: Span) -> Result<()> {
    if acquires
        || authority
            .iter()
            .any(|e| !matches!(e, Effect::Reads | Effect::Writes))
    {
        return Err(error(
            "E0232",
            span,
            "deinit may only read or write and cannot acquire or register resources",
        )
        .ownership("invalid_deinit"));
    }
    Ok(())
}

fn matches_type(actual: Type, expected: Type, span: Span) -> Result<()> {
    if actual != expected {
        return Err(error(
            "E0201",
            span,
            format!("expected {expected:?}, found {actual:?}"),
        )
        .with_facts(DiagnosticFacts::PendingTypes { expected, actual }));
    }
    Ok(())
}
fn consume_owner(n: &Name, owned: &[Name], locals: &mut Locals) -> Result<()> {
    locals.require_open(n)?;
    if !owned.iter().any(|local| local.text == n.text) {
        return Err(error(
            "E0232",
            n.span,
            "move the owner in its declaring block",
        ));
    }
    locals
        .scopes
        .insert(n.text.clone(), tasks::ScopeState::Closed(n.span));
    Ok(())
}
fn bind(locals: &mut Locals, name: &Name, ty: Type) -> Result<()> {
    locals.shadow_unused_capture(name);
    locals.nonacquiring_bindings.remove(&name.text);
    if locals.endpoints.contains_key(&name.text)
        || locals.scopes.contains_key(&name.text)
        || locals.types.insert(name.text.clone(), ty).is_some()
    {
        return Err(error(
            "E0202",
            name.span,
            format!("duplicate binding '{}'", name.text),
        ));
    }
    locals.reserve_slots(0, name.span)
}
impl Checker {
    fn check_function(&mut self, f: &mut Function) -> Result<()> {
        self.references.clear();
        realm::check_init(f)?;
        self.bounds = f.bounds.clone();
        self.data_bounds = f.data_bounds;
        if resource::is_affine(f.result, &self.applied, &self.declarations)
            && !self.owned_record(f.result)
            && f.result != Type::Owner(OwnerKind::Connection)
        {
            return Err(error(
                "E0232",
                f.name.span,
                "returning owners requires a consuming result",
            ));
        }
        if self.owned_record(f.result)
            && (f.type_params > 0
                || !f.requires.is_empty()
                || !f.ensures.is_empty()
                || f.effects.invocation.contains(&Effect::Fails))
        {
            return Err(error(
                "E0232",
                f.name.span,
                "owned record result requires unconditional concrete transfer",
            ));
        }
        if f.result == Type::Owner(OwnerKind::Connection)
            && (!f.ensures.is_empty() || f.effects.invocation.contains(&Effect::Fails))
        {
            return Err(error(
                "E0232",
                f.name.span,
                "Connection result requires unconditional transfer",
            ));
        }
        for (n, t) in &f.params {
            if !matches!(Applied::of(*t, &self.applied), Some(Applied::Endpoint(..)))
                && resource::is_affine(*t, &self.applied, &self.declarations)
                && !self.owned_record(*t)
                && !(matches!(t, Type::Owner(_))
                    && f.type_params == 0
                    && f.params.len() == 1
                    && f.result == Type::Unit)
            {
                return Err(error(
                    "E0232",
                    n.span,
                    "expected a single concrete consuming owner parameter",
                )
                .owner(n, "invalid_owner_parameter", None));
            }
        }
        for t in f.params.iter().map(|p| p.1).chain([f.result]) {
            if !generic::supported(t, &self.applied) {
                return Err(error(
                    "E0201",
                    f.name.span,
                    "unsupported open generic representation",
                ));
            }
        }
        let mut locals = Locals::default();
        for ((p, ty), inout) in f.params.iter().zip(&f.inout) {
            if self.owned_record(*ty) {
                if f.type_params > 0
                    || *inout
                    || f.params.len() != 1
                    || !f.requires.is_empty()
                    || !f.ensures.is_empty()
                    || f.effects.invocation.contains(&Effect::Fails)
                {
                    return Err(error(
                        "E0232",
                        p.span,
                        "record requires a single unconditional consuming parameter",
                    ));
                }
                self.bind_payload(&mut locals, p, *ty)?;
                continue;
            }
            if let Some(Applied::Endpoint(kind, item, one)) = Applied::of(*ty, &self.applied) {
                if *inout || !f.requires.is_empty() || !f.ensures.is_empty() {
                    return Err(error(
                        "E0230",
                        p.span,
                        "endpoint requires an unconditional by-value parameter",
                    ));
                }
                self.check_channel_payload(item, p.span)?;
                bind(&mut locals, p, *ty)?;
                locals.types.remove(&p.text);
                locals.endpoints.insert(
                    p.text.clone(),
                    channels::Endpoint {
                        kind,
                        item,
                        one,
                        consumed: false,
                        consumed_at: None,
                    },
                );
                locals.incoming_endpoints.push(p.clone());
                continue;
            }
            if let Type::Owner(kind) = ty {
                if *inout || !f.requires.is_empty() || !f.ensures.is_empty() {
                    return Err(error(
                        "E0232",
                        p.span,
                        "owner requires an unconditional by-value parameter",
                    ));
                }
                if locals
                    .scopes
                    .insert(p.text.clone(), tasks::ScopeState::Open)
                    .is_some()
                    || locals.types.contains_key(&p.text)
                {
                    return Err(error("E0202", p.span, "duplicate owner"));
                }
                locals.owner_types.insert(p.text.clone(), *kind);
                locals.reserve_slots(0, p.span)?;
                locals.incoming.push(p.clone());
                continue;
            }
            bind(&mut locals, p, *ty)?;
            if *inout {
                // Cached get value and the original setter in a host guard.
                locals.reserve_slots(2, p.span)?;
                locals.places.insert(p.text.clone(), 0);
                locals.external_places.insert(p.text.clone());
            }
        }
        self.context = EffectContract::default();
        for pre in &mut f.requires {
            matches_type(
                self.expr(pre, &locals, Some(Type::Bool))?,
                Type::Bool,
                pre.span,
            )?;
        }
        if !f.ensures.is_empty() {
            let mut post = locals.clone();
            if let Some((param, _)) = f.params.iter().find(|(p, _)| p.text == "result") {
                return Err(error(
                    "E0202",
                    param.span,
                    "'result' is reserved in postconditions",
                ));
            }
            let snapshots = std::rc::Rc::new(EntrySnapshots {
                roots: locals.places.keys().cloned().collect(),
                places: Default::default(),
            });
            post.post_snapshots = Some(snapshots.clone());
            post.types.insert("result".into(), f.result);
            for clause in &mut f.ensures {
                matches_type(
                    self.expr(clause, &post, Some(Type::Bool))?,
                    Type::Bool,
                    clause.span,
                )?;
            }
            f.snapshots = snapshots.places.take();
        }
        if f.effects.invocation.contains(&Effect::Fails) {
            locals = locals.speculative();
            // The caller has already checked that each loan is fresh in its failure context.
            for depth in locals.places.values_mut() {
                *depth = locals.failure_depth;
            }
        }
        self.context = f.effects.clone();
        self.enclosing_result = Some(f.result);
        locals.connection_result = f.result == Type::Owner(OwnerKind::Connection);
        let result = self.block(&mut f.body, locals, Some(f.result))?;
        let span = f.body.value.as_ref().map_or(f.body.span, |v| v.span);
        if result.is_none() && f.result != Type::Unit && !block_always_returns(&f.body) {
            return Err(error("E0203", span, "expected a block result"));
        }
        if result.is_some() || !block_always_returns(&f.body) {
            matches_type(result.unwrap_or(Type::Unit), f.result, span)?;
        }
        f.specialize = specialize::needs_instance(f, &self.applied);
        f.references = std::mem::take(&mut self.references);
        f.propagates = std::mem::take(&mut self.propagates);
        f.early_returns = std::mem::take(&mut self.early_returns);
        self.enclosing_result = None;
        Ok(())
    }
    fn has_function(&self, name: &str) -> bool {
        // Even ambiguous names must go through lookup instead of falling back
        // to an unrelated builtin of the same name.
        self.functions.contains_key(name) || self.scoped_functions.contains_key(name)
    }

    fn signature(&self, name: &str) -> Option<&Signature> {
        self.functions
            .get(name)
            .or_else(|| self.scoped_functions.get(name)?.get(&self.current_file))
    }

    fn local_signature_mut(&mut self, name: &str) -> &mut Signature {
        if let Some(files) = self.scoped_functions.get_mut(name) {
            files.get_mut(&self.current_file).unwrap()
        } else {
            self.functions.get_mut(name).unwrap()
        }
    }

    fn lookup_function(&self, n: &Name, extra_hints: &[&str]) -> Result<&Signature> {
        if let Some(sig) = self.signature(&n.text) {
            return Ok(sig);
        }
        if self.scoped_functions.contains_key(&n.text) {
            return Err(error(
                "E0202",
                n.span,
                format!(
                    "ambiguous private function '{}' defined in multiple submodules",
                    n.text
                ),
            ));
        }
        let hint = suggest(
            &n.text,
            self.functions
                .keys()
                .map(String::as_str)
                .chain(extra_hints.iter().copied()),
        );
        Err(error(
            "E0204",
            n.span,
            with_hint(format!("unknown function '{}'", n.text), hint),
        ))
    }

    fn ready_signature(&mut self, n: &Name) -> Result<Signature> {
        let sig = self.lookup_function(n, &[])?.clone();
        if let Some(index) = sig.local_index {
            self.pending = Some(index);
            return Err(error(
                "E0206",
                n.span,
                "recursive calls require a termination measure and are unsupported",
            ));
        }
        self.references.push((n.span, sig.symbol.clone()));
        Ok(sig)
    }

    fn lookup_roblox_property(
        &self,
        class: &str,
        prop_name: &str,
        span: Span,
        require_writable: bool,
    ) -> Result<&'static bindings::properties::PropertySpec> {
        let spec = bindings::properties::lookup(class, prop_name).ok_or_else(|| {
            let hint = bindings::properties::class_properties(class).and_then(|props| {
                suggest(
                    prop_name,
                    props
                        .iter()
                        .filter(|p| !require_writable || p.writable)
                        .map(|p| p.name),
                )
            });
            error(
                "E0204",
                span,
                with_hint(
                    format!("unknown Roblox property '{prop_name}' on {class}"),
                    hint,
                ),
            )
        })?;
        if require_writable && !spec.writable {
            return Err(error(
                "E0231",
                span,
                format!("Roblox property '{class}.{prop_name}' is read-only"),
            ));
        }
        Ok(spec)
    }

    pub(super) fn contains_close_only(&self, ty: Type) -> bool {
        fn walk(
            ty: Type,
            applied: &[Applied],
            decls: &HashMap<usize, Declaration>,
            seen: &mut Vec<Type>,
        ) -> bool {
            if seen.contains(&ty) {
                return false;
            }
            seen.push(ty);
            match ty {
                Type::Owner(k) => k.close_only(),
                Type::Applied(id) => match &applied[id] {
                    Applied::Option(t)
                    | Applied::Array(t)
                    | Applied::Set(t)
                    | Applied::Atom(t)
                    | Applied::Endpoint(_, t, _) => walk(*t, applied, decls, seen),
                    Applied::Result(a, b) | Applied::Map(a, b) => {
                        walk(*a, applied, decls, seen) || walk(*b, applied, decls, seen)
                    }
                    Applied::Tuple(ts) => ts.iter().any(|t| walk(*t, applied, decls, seen)),
                    _ => false,
                },
                Type::Nominal(id) => decls.get(&id).is_some_and(|d| match &d.shape {
                    Shape::Record(fields) => {
                        fields.iter().any(|(_, t)| walk(*t, applied, decls, seen))
                    }
                    Shape::Enum(variants) => variants
                        .iter()
                        .any(|(_, fs)| fs.iter().any(|(_, t)| walk(*t, applied, decls, seen))),
                }),
                _ => false,
            }
        }
        walk(ty, &self.applied, &self.declarations, &mut Vec::new())
    }
    fn key_paths(&self, ty: Type, span: Span) -> Result<maps::KeyPaths> {
        maps::KeyPaths::build(ty, &self.applied, &self.declarations, span)
    }
    fn roblox_property_target(&self, t: Type) -> Option<(HandleClass, &'static str)> {
        match t {
            Type::Engine(class) if class.is_instance_like() => Some((class, class.name())),
            _ => None,
        }
    }
    fn field_type(&self, t: Type, name: &Name, base: Span) -> Result<Type> {
        if let Some(Applied::Tuple(fields)) = Applied::of(t, &self.applied) {
            return name
                .text
                .parse::<usize>()
                .ok()
                .filter(|i| i.to_string() == name.text)
                .and_then(|i| fields.get(i).copied())
                .ok_or_else(|| error("E0204", name.span, "unknown tuple component"));
        }
        if let Some((_, class)) = self.roblox_property_target(t) {
            return Err(error(
                "E0231",
                name.span,
                format!(
                    "use set{}(...) to write Roblox property {class}.{}",
                    name.text, name.text
                ),
            ));
        }
        let Type::Nominal(id) = t else {
            return Err(error("E0201", base, "expected record"));
        };
        let accessible = self.declarations.get(&id).filter(|d| {
            id >= self.first_local_declaration
                || d.wire_fields
                || self.constant_records.contains(&id)
        });
        let Some(Shape::Record(fs)) = accessible.map(|d| &d.shape) else {
            return Err(error("E0201", base, "expected local record"));
        };
        fs.iter()
            .find(|f| f.0.text == name.text)
            .map(|f| f.1)
            .ok_or_else(|| {
                let hint = suggest(&name.text, fs.iter().map(|f| f.0.text.as_str()));
                error("E0204", name.span, with_hint("unknown field", hint))
            })
    }
    fn writable_place(&self, place: &Place, locals: &Locals) -> Result<Type> {
        locals.available(place, place.root.span)?;
        let mut ty = locals.writable(&place.root)?;
        if let Some(access) = locals.arm_places.get(&place.root.text) {
            access.set(Some(Access::Write));
        }
        for field in &place.fields {
            ty = self.field_type(ty, field, place.root.span)?;
        }
        Ok(ty)
    }
    fn visible_enum(&self, id: usize) -> Option<&Vec<(Name, Fields)>> {
        // An alias or a function signature can name a linked type opaquely.
        // Only a direct enum import grants access to its variants.
        if id < self.first_local_declaration && !self.imported_enums.contains(&id) {
            return None;
        }
        match &self.declarations.get(&id)?.shape {
            Shape::Enum(v) => Some(v),
            Shape::Record(_) => None,
        }
    }

    fn variants(&self, ty: Type, span: Span) -> Option<Vec<(Name, Fields)>> {
        let variant = |tag: &str, payload: Option<Type>| {
            let name = Name {
                text: tag.into(),
                span,
            };
            let fields = payload.map(|t| (name.clone(), t)).into_iter().collect();
            (name, fields)
        };
        match ty {
            Type::Nominal(id) => self.visible_enum(id).cloned(),
            Type::Applied(id) => Some(match self.applied[id] {
                Applied::Admission(t) => vec![
                    variant("Ok", Some(t)),
                    variant("Err", Some(Type::Realm(RealmType::Work))),
                ],
                Applied::Outcome(t) => vec![
                    variant("Done", Some(t)),
                    variant("Cancelled", None),
                    variant("Panicked", Some(Type::Realm(RealmType::Panic))),
                ],
                Applied::Completion(_) => return None,
                Applied::Option(t) => vec![variant("Some", Some(t)), variant("None", None)],
                Applied::Atom(_)
                | Applied::Set(_)
                | Applied::Endpoint(..)
                | Applied::Callable(_)
                | Applied::Array(_)
                | Applied::Map(..)
                | Applied::Tuple(_) => return None,
                Applied::Result(t, e) => vec![variant("Ok", Some(t)), variant("Err", Some(e))],
            }),
            _ => None,
        }
    }

    fn map_write(&mut self, expr: &mut Expr, locals: &Locals) -> Result<Option<Statement>> {
        let ExprKind::Method(base, method, args) = &mut expr.kind else {
            return Ok(None);
        };
        if !matches!(method.text.as_str(), "set" | "remove")
            || !self
                .anchor(base, locals)
                .is_some_and(|ty| matches!(Applied::of(ty, &self.applied), Some(Applied::Map(..))))
        {
            return Ok(None);
        }
        let place = Place::from_expr(base).ok_or_else(|| {
            error(
                "E0211",
                base.span,
                format!("{} requires a mutable place", method.text),
            )
        })?;
        let ty = self.writable_place(&place, locals)?;
        let Some(Applied::Map(k, v)) = Applied::of(ty, &self.applied) else {
            unreachable!()
        };
        if method.text == "remove" {
            let [mut key] = std::mem::take(args)
                .try_into()
                .map_err(|_| error("E0205", method.span, "remove requires a key"))?;
            let paths = self.key_paths(k, key.span)?;
            matches_type(self.expr(&mut key, locals, Some(k))?, k, key.span)?;
            return Ok(Some(Statement::MapRemove(place, key, paths)));
        }
        let [mut key, mut value] = std::mem::take(args)
            .try_into()
            .map_err(|_| error("E0205", method.span, "set requires a key and value"))?;
        let paths = self.key_paths(k, key.span)?;
        matches_type(self.expr(&mut key, locals, Some(k))?, k, key.span)?;
        matches_type(self.expr(&mut value, locals, Some(v))?, v, value.span)?;
        Ok(Some(Statement::MapSet(place, key, value, paths)))
    }
}
impl Signature {
    pub(super) fn imported(f: &Function) -> Self {
        Self {
            acquires: f.acquires,
            bounds: f.bounds.clone(),
            data_bounds: f.data_bounds,
            type_params: f.type_params,
            specialize: f.specialize,
            inout: f.inout.clone(),
            effects: f.effects.clone(),
            symbol: f.name.text.clone(),
            local_index: None,
            params: f.params.iter().map(|p| p.1).collect(),
            result: f.result,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn module(
    m: &mut Module,
    imports: HashMap<String, Signature>,
    constants: HashMap<String, constants::Constant>,
    prefix: &str,
    linked: &[Declaration],
    capabilities: Option<&Effects>,
    realm: packages::Realm,
    source: Option<&project::SourceFile>,
    function_symbols: &mut HashSet<String>,
) -> Result<HashSet<String>> {
    if (m.features.has_ui || m.test_features.has_ui) && realm != packages::Realm::Client {
        return Err(error(
            "E0231",
            Span { start: 0, end: 0 },
            "UI requires a client package",
        ));
    }
    let mut constant_records = HashSet::new();
    for constant in constants.values() {
        constants::Constant::collect_types(&constant.value, &mut constant_records)?;
    }
    let mut c = Checker {
        leading_minus_refs: std::mem::take(&mut m.leading_minus_refs),
        test_services: None,
        enum_aliases: HashMap::new(),
        imported_enums: m.imported_enums.values().copied().collect(),
        uses_roblox_enum: false,
        uses_native: false,
        constants,
        constant_records,
        references: vec![],
        address_taken: HashSet::new(),
        nonacquiring_literals: HashSet::new(),
        acquires: false,
        realm,
        bounds: Vec::new(),
        data_bounds: generic::DataBounds::default(),
        prefix: prefix.to_owned(),
        pending: None,
        applied: std::mem::take(&mut m.applied),
        enclosing_result: None,
        propagates: false,
        early_returns: false,
        first_local_declaration: linked.len(),
        declarations: linked
            .iter()
            .map(|d| {
                let Type::Nominal(id) = d.id else {
                    unreachable!()
                };
                (id, d.clone())
            })
            .collect(),
        functions: imports,
        scoped_functions: HashMap::new(),
        current_file: 0,
        context: EffectContract::default(),
        authority: Effects::new(),
    };
    for d in &m.declarations {
        fn unique<'a>(names: impl Iterator<Item = &'a Name>) -> Result<()> {
            let mut seen = HashSet::new();
            for n in names {
                if !seen.insert(&n.text) {
                    return Err(error("E0202", n.span, "duplicate declaration member"));
                }
            }
            Ok(())
        }
        match &d.shape {
            Shape::Record(fs) => unique(fs.iter().map(|f| &f.0))?,
            Shape::Enum(vs) => {
                unique(vs.iter().map(|v| &v.0))?;
                for (_, fs) in vs {
                    unique(fs.iter().map(|f| &f.0))?;
                }
            }
        }
        let Type::Nominal(id) = d.id else {
            unreachable!()
        };
        c.declarations.insert(id, d.clone());
    }
    for (name, binding) in &m.declared_types {
        if let project::TypeBinding::Alias(generic::Alias {
            params: 0,
            body: Type::Nominal(id),
            ..
        }) = *binding
        {
            if c.visible_enum(id).is_some() {
                c.enum_aliases.insert(name.clone(), Type::Nominal(id));
            }
        }
    }
    for remote in &m.remotes {
        if m.has_enum_binding(&remote.name.text) {
            return Err(error(
                "E0202",
                remote.name.span,
                "remote conflicts with enum name",
            ));
        }
        if realm != packages::Realm::Shared {
            return Err(error(
                "E0252",
                remote.name.span,
                "declare the remote schema in a shared crate",
            ));
        }
        let records = remote.validate(&c.declarations, &c.applied)?;
        for decl in &mut m.declarations {
            if matches!(decl.id, Type::Nominal(id) if records.contains(&id)) {
                decl.wire_fields = true;
            }
        }
    }
    c.validate_shared_types(&m.shared_types)?;
    for &(key, span) in &m.map_keys {
        c.key_paths(key, span)?;
    }
    for constant in &mut m.constants {
        let span = constant.name.span;
        let name = &constant.name.text;
        if c.functions.contains_key(name)
            || c.constants.contains_key(name)
            || m.declared_types.contains_key(name)
            || m.imported_enums.contains_key(name)
            || m.declarations.iter().any(|d| d.name.text == *name)
        {
            return Err(error("E0202", span, "duplicate constant name"));
        }
        let ty = c
            .expr(&mut constant.value, &Locals::default(), Some(constant.ty))
            .map_err(|d| c.explain(d))?;
        matches_type(ty, constant.ty, constant.value.span).map_err(|d| c.explain(d))?;
        constants::Constant::collect_types(&constant.value, &mut c.constant_records)?;
        c.constants.insert(name.clone(), constant.clone());
    }
    // Private names are package-visible. A declaration in the caller's file
    // resolves an otherwise ambiguous name. Public and imported names stay unique.
    let file_id = |span: Span| source.map_or(0, |s| s.file_id_at(span.start));
    let mut seen = HashMap::new();
    for f in &m.functions {
        let name = &f.name.text;
        if m.has_enum_binding(name) {
            return Err(error(
                "E0202",
                f.name.span,
                "function conflicts with enum name",
            ));
        }
        if let Some(public) = seen.insert(name, f.public) {
            // The bootstrap has exactly one initializer slot per package.
            if public || f.public || name == "init" {
                return Err(error("E0202", f.name.span, "duplicate function"));
            }
            c.scoped_functions.entry(name.clone()).or_default();
        }
    }
    for (index, f) in m.functions.iter().enumerate() {
        let name = &f.name.text;
        if c.constants.contains_key(name) {
            return Err(error(
                "E0202",
                f.name.span,
                "function conflicts with constant name",
            ));
        }
        if c.functions.contains_key(name) {
            return Err(error("E0202", f.name.span, "duplicate function"));
        }
        let mut sig = Signature::imported(f);
        sig.local_index = Some(index);
        if let Some(files) = c.scoped_functions.get_mut(name) {
            let fid = file_id(f.name.span);
            // Source names cannot start with a digit. The 'm' also separates
            // root-file symbols from dependency prefixes of the form '<id>_'.
            sig.symbol = format!("{prefix}0m{fid}_{name}");
            if files.insert(fid, sig).is_some() {
                return Err(error("E0202", f.name.span, "duplicate function"));
            }
        } else {
            sig.symbol = format!("{prefix}{name}");
            c.functions.insert(name.clone(), sig);
        }
    }
    // Resolve a signature before using its latent authority, including when a
    // forward-declared function is merely copied. References affect ordering
    // and cycle detection. Only invocations and registration charge authority.
    let mut errors: Vec<Diagnostic> = Vec::new();
    let mut active = vec![false; m.functions.len()];
    let mut complete = vec![false; m.functions.len()];
    let mut failed = vec![false; m.functions.len()];
    for start in 0..m.functions.len() {
        if complete[start] {
            continue;
        }
        let mut stack = vec![start];
        active[start] = true;
        while let Some(&i) = stack.last() {
            let mut function = m.functions[i].clone();
            c.current_file = file_id(function.name.span);
            c.context = EffectContract::default();
            c.authority.clear();
            c.acquires = false;
            c.propagates = false;
            c.enclosing_result = None;
            if let Err(diagnostic) = c.check_function(&mut function) {
                let mut is_cycle = false;
                if let Some(next) = c.pending.take() {
                    if !active[next] && !complete[next] {
                        active[next] = true;
                        stack.push(next);
                        continue;
                    }
                    if failed[next] {
                        failed[i] = true;
                        complete[i] = true;
                        active[i] = false;
                        stack.pop();
                        continue;
                    }
                    is_cycle = active[next];
                }
                errors.push(c.explain(diagnostic));
                failed[i] = true;
                complete[i] = true;
                active[i] = false;
                if !is_cycle {
                    // Retain the declared signature as a stub for other bodies.
                    c.local_signature_mut(&function.name.text).local_index = None;
                }
                stack.pop();
                continue;
            }
            let mut fn_failed = false;
            if function.explicit_authority {
                if let Some(missing) = c.authority.difference(&function.effects.authority).next() {
                    errors.push(error(
                        "E0224",
                        function.name.span,
                        format!("declared authority omits '{missing}'"),
                    ));
                    fn_failed = true;
                }
            }
            function.effects.authority.append(&mut c.authority);
            function.acquires = c.acquires;
            if !fn_failed && function.deinit {
                if let Err(d) = check_deinit_effects(
                    &function.effects.authority,
                    function.acquires,
                    function.name.span,
                ) {
                    errors.push(d);
                    fn_failed = true;
                }
            }
            if !fn_failed {
                if let Err(d) = check_capabilities(
                    &function.effects.authority,
                    capabilities,
                    function.name.span,
                ) {
                    errors.push(d);
                    fn_failed = true;
                }
            }
            let sig = c.local_signature_mut(&function.name.text);
            function.name.text.clone_from(&sig.symbol);
            *sig = Signature::imported(&function);
            if fn_failed {
                if let Some(caps) = capabilities {
                    sig.effects.authority.retain(|e| caps.contains(e));
                }
            }
            m.functions[i] = function;
            m.order.push(i);
            failed[i] = fn_failed;
            complete[i] = true;
            active[i] = false;
            stack.pop();
        }
    }
    c.bounds.clear();
    c.data_bounds = generic::DataBounds::default();
    let mut names = HashSet::new();
    if std::mem::take(&mut c.uses_native) {
        m.features.native();
    }
    m.features.has_engine |= c.uses_roblox_enum;
    m.features.has_spatial |= std::mem::take(&mut c.uses_roblox_enum);
    let mut model_names = HashSet::new();
    for model in &mut m.models {
        c.current_file = file_id(model.name.span);
        if !model_names.insert(model.name.text.clone()) {
            errors.push(error("E0202", model.name.span, "duplicate model name"));
        } else if let Err(d) = c.model(model) {
            errors.push(c.explain(d));
        }
    }
    // Tests have ordinary serial entry points and no BindToClose handler.
    let inline_effects: Effects = Effect::ALL
        .into_iter()
        .filter(|e| *e != Effect::Awaits)
        .collect();
    for t in &mut m.tests {
        if !names.insert(&t.name.text) {
            errors.push(error("E0202", t.name.span, "duplicate test name"));
            continue;
        }
        c.current_file = file_id(t.name.span);
        let mut locals = Locals::default();
        c.authority.clear();
        c.acquires = false;
        c.propagates = false;
        c.enclosing_result = None;
        c.context.context = Context::Serial;
        c.context.invocation = inline_effects.clone();
        c.test_services = t.providers.as_ref().map(|config| config.services.clone());
        let test_res: Result<()> = (|| {
            if let Some(config) = &t.providers {
                use crate::providers::Service;
                for service in &config.services {
                    if *service == Service::Input && realm != packages::Realm::Client {
                        return Err(error(
                            "E0231",
                            t.name.span,
                            "Input simulation requires a client crate",
                        ));
                    }
                    if !matches!(service, Service::Clock | Service::Input)
                        && realm != packages::Realm::Server
                    {
                        return Err(error(
                            "E0231",
                            t.name.span,
                            format!("{service:?} simulation requires a server crate"),
                        ));
                    }
                    c.authority.insert(match service {
                        Service::DataStore => Effect::Io("datastore"),
                        Service::Marketplace => Effect::Io("marketplace"),
                        _ => Effect::Reads,
                    });
                }
            }
            if let Some(params) = &t.params {
                c.context.invocation.clear();
                for (name, ty) in params {
                    property::validate(*ty, name, &c.declarations, &c.applied)?;
                    bind(&mut locals, name, *ty)?;
                }
            }
            if c.block(&mut t.body, locals, None)?
                .is_some_and(|ty| ty != Type::Unit)
            {
                return Err(error(
                    "E0203",
                    t.body.value.as_ref().unwrap().span,
                    "a test must finish with a statement",
                ));
            }
            if let Some(unit) = t.body.value.take() {
                t.body.statements.push(Statement::Discard(*unit));
            }
            if t.params.is_some() && (c.acquires || !c.authority.is_empty()) {
                return Err(error(
                    "E0250",
                    t.name.span,
                    "property requires pure logic without resource acquisition",
                ));
            }
            check_capabilities(&c.authority, capabilities, t.name.span)?;
            Ok(())
        })();
        c.authority.clear();
        if let Err(d) = test_res {
            errors.push(c.explain(d));
        }
    }
    if !errors.is_empty() {
        let mut first = errors.remove(0);
        first.peers = errors;
        return Err(first);
    }
    for f in &mut m.functions {
        if !function_symbols.insert(f.name.text.clone()) {
            return Err(error(
                "E0202",
                f.name.span,
                "duplicate internal function symbol",
            ));
        }
    }
    if c.uses_native {
        m.test_features.native();
    }
    m.test_features.has_engine |= c.uses_roblox_enum;
    m.test_features.has_spatial |= c.uses_roblox_enum;
    m.applied = c.applied;
    Ok(c.address_taken)
}

pub(crate) fn check_capabilities(
    authority: &Effects,
    capabilities: Option<&Effects>,
    span: Span,
) -> Result<()> {
    if let Some(missing) = capabilities.and_then(|caps| authority.difference(caps).next()) {
        return Err(error(
            "E0223",
            span,
            format!("crate lacks capability '{}'", missing.capability_name()),
        )
        .with_facts(DiagnosticFacts::Capability {
            required: missing.capability_name(),
        }));
    }
    Ok(())
}
