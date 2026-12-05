mod arithmetic;
mod decoder;
mod remote_events;
mod shared;
mod ui;
mod records;
mod owners;
#[path = "check/callable.rs"]
mod callables;
#[path = "check/engine.rs"]
mod handles;
#[path = "check/generic.rs"]
mod instantiation;
mod spawner;
mod task_scope;
mod realm;
mod channel;
mod payload;
use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
struct CaptureCandidate {
    declaration: usize,
    consumed_at_entry: bool,
    shadowed: bool,
    used: std::rc::Rc<std::cell::Cell<bool>>,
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
    nonzero: HashSet<String>,
    instance_facts: handles::InstanceFacts,
    // Each mutable binding records the failure depth at its introduction.
    places: HashMap<String, usize>,
    failure_depth: usize,
}

// A branch that leaves the iteration never reaches its following statement.
fn exits_iteration(block: &Block) -> bool {
    fn exits(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::LoopExit(_) => true,
            ExprKind::CheckedPayload(inner) => exits(inner),
            ExprKind::Block(body) => exits_iteration(body),
            ExprKind::If(_, yes, no) | ExprKind::IfLet(_, _, yes, no) => {
                exits_iteration(yes) && exits_iteration(no)
            }
            ExprKind::Match(_, arms) => arms.iter().all(|arm| exits_iteration(&arm.body)),
            _ => false,
        }
    }
    block.value.as_deref().is_some_and(exits) || block.statements.iter().any(|stmt| match stmt {
        Statement::Discard(expr) => exits(expr),
        Statement::If(_, _, yes, no) => exits_iteration(yes) && exits_iteration(no),
        _ => false,
    })
}

pub(super) fn literal_number(e: &Expr) -> Option<f64> {
    match &e.kind {
        ExprKind::Int(n) => Some(*n as f64),
        ExprKind::Number(n) => Some(*n),
        ExprKind::Neg(a) => literal_number(a).map(|x| -x),
        _ => None,
    }
}

impl Locals {
    fn require_open(&self, n: &Name) -> Result<()> {
        tasks::require_open(&self.scopes, n)?;
        if let Some(used) = self.arm_owners.get(&n.text) {
            used.set(true);
        }
        Ok(())
    }

    fn record_endpoint_use(&self, n: &Name) {
        if let Some(candidate) = self.capture_uses.get(&n.text).filter(|c| !c.shadowed) {
            candidate.used.set(true);
        }
    }

    fn shadow_unused_capture(&mut self, n: &Name) {
        if let Some(candidate) = self.capture_uses.get_mut(&n.text) {
            if !candidate.shadowed && !candidate.used.get()
                && (candidate.consumed_at_entry || !self.endpoints[&n.text].consumed)
            {
                candidate.shadowed = true;
                self.endpoints.remove(&n.text);
            }
        }
    }

    fn shadows_capture(&self, owner: &Name) -> bool {
        self.capture_uses.get(&owner.text).is_some_and(|c| c.declaration == owner.span.start && c.shadowed)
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
        if truth {
            result.instance_facts.record(cond);
        }
        result
    }

    fn record_guard(&mut self, cond: &Expr, truth: bool) {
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
                let excludes_zero = match op {
                    Op::Ne | Op::Lt | Op::Gt => truth,
                    Op::Eq | Op::Le | Op::Ge => !truth,
                    _ => false,
                };
                if excludes_zero {
                    for (value, zero) in [(a, b), (b, a)] {
                        if let ExprKind::Name(n) = &value.kind {
                            if literal_number(zero) == Some(0.0)
                                && !self.places.contains_key(&n.text)
                            {
                                self.nonzero.insert(n.text.clone());
                            }
                        }
                    }
                }
            }
            _ => (),
        }
    }

    fn known_nonzero(&self, e: &Expr) -> bool {
        literal_number(e).is_some_and(|x| x != 0.0)
            || matches!(e.ty, Some(Type::Refined(bounds)) if !bounds.contains(0.0))
            || matches!(&e.kind, ExprKind::Name(n) if self.nonzero.contains(&n.text))
    }
}

#[derive(Clone)]
pub(super) struct Signature {
    native: bool,
    acquires: bool,
    bound: Option<Type>,
    generic: bool,
    dense: bool,
    symbol: String,
    effects: EffectContract,
    local_index: Option<usize>,
    params: Vec<Type>,
    inout: Vec<bool>,
    result: Type,
}
struct Checker {
    uses_roblox_enum: bool,
    constants: HashMap<String, constants::Constant>,
    constant_records: HashSet<usize>,
    remote_uses: std::collections::BTreeSet<String>,
    references: Vec<(Span, String)>,
    serve_scope: serve::GrantScope,
    address_taken: HashSet<String>,
    acquires: bool,
    realm: packages::Realm,
    bound: Option<Type>,
    pending: Option<usize>,
    prefix: String,
    dense: bool,
    applied: Vec<Applied>,
    enclosing_result: Option<Type>,
    propagates: bool,
    first_local_declaration: usize,
    declarations: HashMap<usize, Declaration>,
    functions: HashMap<String, Signature>,
    context: EffectContract,
    authority: Effects,
}

fn check_deinit_effects(authority: &Effects, acquires: bool, span: Span) -> Result<()> {
    if acquires || authority.iter().any(|e| !matches!(e, Effect::Reads | Effect::Writes)) {
        return Err(error("E0232", span, "deinit may only read or write and cannot acquire or register resources"));
    }
    Ok(())
}

fn matches_type(actual: Type, expected: Type, span: Span) -> Result<()> {
    if actual != expected {
        return Err(error(
            "E0201",
            span,
            format!("expected {expected:?}, found {actual:?}"),
        ));
    }
    Ok(())
}
fn consume_owner(n: &Name, owned: &[Name], locals: &mut Locals) -> Result<()> {
    locals.require_open(n)?;
    if !owned.iter().any(|local| local.text == n.text) {return Err(error("E0232", n.span,"move the owner in its declaring block"));}
    locals.scopes.insert(n.text.clone(), tasks::ScopeState::Closed);
    Ok(())
}
fn bind(locals: &mut Locals, name: &Name, ty: Type) -> Result<()> {
    locals.shadow_unused_capture(name);
    if locals.endpoints.contains_key(&name.text) || locals.scopes.contains_key(&name.text)
        || locals.types.insert(name.text.clone(), ty).is_some()
    {
        return Err(error(
            "E0202",
            name.span,
            format!("duplicate binding '{}'", name.text),
        ));
    }
    Ok(())
}
impl Checker {
    fn check_function(&mut self, f: &mut Function) -> Result<()> {
        self.references.clear();
        self.serve_scope.enter(&f.name.text);
        for ty in f.params.iter().map(|p| p.1).chain([f.result]).chain(f.bound) {
            self.check_grant_scope(ty, f.name.span)?;
        }
        realm::check_init(f)?;
        if f.native_client {
            self.acquires = f.result == Type::Owner(OwnerKind::Connection);
            let bound = native::client::check(
                f,
                &self.applied,
                &self.declarations,
                self.first_local_declaration,
            )?;
            for (id, class) in bound {
                if let Some(decl) = self.declarations.get_mut(&id) {
                    decl.client_class = Some(class);
                }
            }
            return Ok(());
        }
        if f.native {
            return native::check_signature(f, &self.applied, &self.declarations, || {
                self.check_host_schema(
                    decoder::HostSchema::NativeResult, f.result, f.name.span,
                    &mut Vec::new(), &mut Vec::new(),
                )
            });
        }
        self.bound = f.bound;
        if resource::is_affine(f.result, &self.applied, &self.declarations) && !self.owned_record(f.result) && f.result != Type::Owner(OwnerKind::Connection) {
            return Err(error("E0232", f.name.span, "returning owners requires a consuming result"));
        }
        if self.owned_record(f.result) && (f.generic || !f.requires.is_empty() || !f.ensures.is_empty() || f.effects.invocation.contains(&Effect::Fails)) {
            return Err(error("E0232",f.name.span,"owned record result requires unconditional concrete transfer"));
        }
        if f.result == Type::Owner(OwnerKind::Connection) && (!f.ensures.is_empty() || f.effects.invocation.contains(&Effect::Fails)) {
            return Err(error("E0232", f.name.span, "Connection result requires unconditional transfer"));
        }
        for (n,t) in &f.params {
            if !matches!(Applied::of(*t,&self.applied),Some(Applied::Endpoint(..))) && resource::is_affine(*t, &self.applied, &self.declarations) && !self.owned_record(*t) && !(matches!(t,Type::Owner(_)) && !f.generic && f.params.len()==1 && f.result==Type::Unit) {
                return Err(error("E0232",n.span,"expected a single concrete consuming owner parameter"));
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
            f.dense |= generic::requires_dense(t, &self.applied);
        }
        let mut locals = Locals::default();
        for ((p, ty), inout) in f.params.iter().zip(&f.inout) {
            if self.owned_record(*ty) {
                if f.generic || *inout || f.params.len()!=1 || !f.requires.is_empty() || !f.ensures.is_empty() || f.effects.invocation.contains(&Effect::Fails) {
                    return Err(error("E0232",p.span,"record requires a single unconditional consuming parameter"));
                }
                self.bind_payload(&mut locals,p,*ty)?;
                continue;
            }
            if let Some(Applied::Endpoint(kind,item,one))=Applied::of(*ty,&self.applied) {
                if *inout || !f.requires.is_empty() || !f.ensures.is_empty() {return Err(error("E0230",p.span,"endpoint requires an unconditional by-value parameter"));}
                self.check_channel_payload(item,p.span)?;
                bind(&mut locals,p,*ty)?;
                locals.types.remove(&p.text);
                locals.endpoints.insert(p.text.clone(),channels::Endpoint{kind,item,one,consumed:false});
                locals.incoming_endpoints.push(p.clone());
                continue;
            }
            if let Type::Owner(kind) = ty {
                if *inout || !f.requires.is_empty() || !f.ensures.is_empty() { return Err(error("E0232", p.span, "owner requires an unconditional by-value parameter")); }
                if locals.scopes.insert(p.text.clone(), tasks::ScopeState::Open).is_some() || locals.types.contains_key(&p.text) {return Err(error("E0202", p.span, "duplicate owner"));}
                locals.owner_types.insert(p.text.clone(), *kind);
                locals.incoming.push(p.clone());
                continue;
            }
            bind(&mut locals, p, *ty)?;
            if *inout {
                locals.places.insert(p.text.clone(), 0);
                locals.instance_facts.external_place(p);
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
        self.serve_scope.enter_generated_body();
        let result = self.block(&mut f.body, locals, Some(f.result))?;
        let span = f.body.value.as_ref().map_or(f.body.span, |v| v.span);
        if result.is_none() && f.result != Type::Unit {
            return Err(error("E0203", span, "expected a block result"));
        }
        matches_type(result.unwrap_or(Type::Unit), f.result, span)?;
        f.references = std::mem::take(&mut self.references);
        f.propagates = std::mem::take(&mut self.propagates);
        self.enclosing_result = None;
        f.dense |= std::mem::take(&mut self.dense);
        Ok(())
    }
    fn ready_signature(&mut self, n: &Name) -> Result<Signature> {
        if self.serve_scope.reserved(n) {
            return Err(error("E0251", n.span, "serve callback is callable only by the generated receiver"));
        }
        let sig = self
            .functions
            .get(&n.text)
            .ok_or_else(|| error("E0204", n.span, format!("unknown function '{}'", n.text)))?;
        if let Some(index) = sig.local_index {
            self.pending = Some(index);
            return Err(error(
                "E0206",
                n.span,
                "recursive calls require a termination measure and are unsupported",
            ));
        }
        self.references.push((n.span, sig.symbol.clone()));
        Ok(sig.clone())
    }

    fn local_declaration(&self, id: usize) -> Option<&Declaration> {
        self.declarations
            .get(&id)
            .filter(|_| id >= self.first_local_declaration)
    }
    fn key_paths(&self, ty: Type, span: Span) -> Result<maps::KeyPaths> {
        maps::KeyPaths::build(ty, &self.applied, &self.declarations, span)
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
        let Type::Nominal(id) = t else {
            return Err(error("E0201", base, "expected record"));
        };
        if let Some(class) = self.declarations.get(&id).and_then(|d| d.client_class) {
            return Err(error(
                "E0231",
                name.span,
                format!("use set{}(...) to write Roblox property {class}.{}", name.text, name.text),
            ));
        }
        let accessible = self.declarations.get(&id)
            .filter(|d| id >= self.first_local_declaration || d.wire_fields || self.constant_records.contains(&id));
        let Some(Shape::Record(fs)) = accessible.map(|d| &d.shape) else {
            return Err(error("E0201", base, "expected local record"));
        };
        fs.iter()
            .find(|f| f.0.text == name.text)
            .map(|f| f.1)
            .ok_or_else(|| error("E0204", name.span, "unknown field"))
    }
    fn writable_place(&self, place: &Place, locals: &Locals) -> Result<Type> {
        locals.available(place, place.root.span)?;
        let mut ty = locals.writable(&place.root)?;
        if let Some(access) = locals.arm_places.get(&place.root.text) { access.set(Some(Access::Write)); }
        if matches!(ty, Type::Engine(_)) {
            locals.instance_facts.invalidate(&place.root);
        }
        for field in &place.fields {
            ty = self.field_type(ty, field, place.root.span)?;
        }
        Ok(ty)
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
            Type::Nominal(id) => match &self.local_declaration(id)?.shape {
                Shape::Enum(v) => Some(v.clone()),
                _ => None,
            },
            Type::Applied(id) => Some(match self.applied[id] {
                Applied::Admission(t) => vec![variant("Ok", Some(t)), variant("Err", Some(Type::Realm(RealmType::Work)))],
                Applied::Outcome(t) => vec![variant("Done", Some(t)), variant("Cancelled", None), variant("Panicked", Some(Type::Realm(RealmType::Panic)))],
                Applied::Completion(_) => return None,
                Applied::Option(t) => vec![variant("Some", Some(t)), variant("None", None)],
                Applied::Deque(_) | Applied::Atom(_) | Applied::Set(_) | Applied::Endpoint(..) | Applied::Callable(_) | Applied::Array(_) | Applied::Map(..) | Applied::Tuple(_) => {
                    return None
                }
                Applied::Result(t, e) => vec![variant("Ok", Some(t)), variant("Err", Some(e))],
            }),
            _ => None,
        }
    }

    fn map_write(&mut self, expr: &mut Expr, locals: &Locals) -> Result<Option<Statement>> {
        let ExprKind::Method(base, method, args) = &mut expr.kind else {
            return Ok(None);
        };
        if method.text != "set"
            || !self
                .anchor(base, locals)
                .is_some_and(|ty| matches!(Applied::of(ty, &self.applied), Some(Applied::Map(..))))
        {
            return Ok(None);
        }
        let place = Place::from_expr(base)
            .ok_or_else(|| error("E0211", base.span, "set requires a mutable place"))?;
        let [mut key, mut value] = std::mem::take(args)
            .try_into()
            .map_err(|_| error("E0205", method.span, "set requires a key and value"))?;
        let ty = self.writable_place(&place, locals)?;
        let Some(Applied::Map(k, v)) = Applied::of(ty, &self.applied) else {
            unreachable!()
        };
        let paths = self.key_paths(k, key.span)?;
        matches_type(self.expr(&mut key, locals, Some(k))?, k, key.span)?;
        matches_type(self.expr(&mut value, locals, Some(v))?, v, value.span)?;
        Ok(Some(Statement::MapSet(place, key, value, paths)))
    }
    fn branch_endpoints(locals:&Locals, owners:&[Name])->Vec<Name> {
        owners.iter().filter(|n| {
            if locals.shadows_capture(n) { return false; }
            let ep=locals.endpoints[&n.text];
            !ep.consumed && !ep.copyable() && matches!(ep.kind,channels::Kind::Sender|channels::Kind::Payload)
        }).cloned().collect()
    }
    fn block(
        &mut self,
        b: &mut Block,
        locals: Locals,
        hint: Option<Type>,
    ) -> Result<Option<Type>> {
        self.block_moves(b, locals, hint, &[], &mut HashSet::new())
    }

    fn finite_loop(
        &mut self,
        n: &Name,
        item: Type,
        body: &mut Block,
        locals: &Locals,
    ) -> Result<()> {
        let mut inner = locals.clone();
        inner.instance_facts.enter_loop(&inner.places);
        inner
            .nonzero
            .retain(|name| !inner.places.contains_key(name));
        inner.receiver_outer = Some(
            locals
                .endpoints
                .keys()
                .chain(locals.scopes.keys())
                .cloned()
                .collect(),
        );
        bind(&mut inner, n, item)?;
        if let Some(ty) = self.block(body, inner, Some(Type::Unit))? {
            matches_type(ty, Type::Unit, body.span)?;
        }
        if let Some(tail) = body.value.take() {
            body.statements.push(Statement::Discard(*tail));
        }
        Ok(())
    }

    fn block_moves(&mut self, b: &mut Block, mut locals: Locals, hint: Option<Type>,
        inherited: &[Name], moved: &mut HashSet<String>) -> Result<Option<Type>> {
        let connection_result = std::mem::take(&mut locals.connection_result);
        let can_defer = std::mem::take(&mut locals.task_defer);
        let arm_result = std::mem::take(&mut locals.arm_result);
        let mut owned = std::mem::take(&mut locals.incoming);
        for n in &owned { if locals.arm_owners.contains_key(&n.text) { continue; } self.charge(&locals.owner_types[&n.text].contract(), &locals, n.span)?; }
        let mut channel_owners = std::mem::take(&mut locals.incoming_endpoints);
        channel_owners.extend_from_slice(inherited);
        for n in &channel_owners {
            let ep=locals.endpoints[&n.text];
            if !locals.capture_uses.contains_key(&n.text) && ep.kind==channels::Kind::Payload && self.owned_record(ep.item) { self.record_effects(ep.item,&locals,n.span)?; }
        }
        for s in &mut b.statements {
            let mutable_record = match s { Statement::Var(n,_,_) => Some(n.clone()), _ => None };
            if self.record_statement(s,&mut locals,&mut owned,&mut channel_owners)? {
                if let Some(n)=mutable_record {locals.places.insert(n.text,locals.failure_depth);}
                continue;
            }
            if matches!(s, Statement::Channel(..)) { self.acquires = true; }
            if self.channel_statement(s, &mut locals, &mut channel_owners, &owned)? { continue; }
            if let Statement::Discard(e) = s {
                if let Some(write) = self.map_write(e, &locals)? {
                    *s = write;
                    continue;
                }
            }
            let mutable = matches!(s, Statement::Var(..));
            match s {
                Statement::ForReceiver(..) | Statement::ForOwnerMap(..) | Statement::UnpackRecord(..) | Statement::DrainOwnerMap(..) | Statement::MoveEndpoint(..) | Statement::PayloadLet(..) | Statement::Channel(..) | Statement::SenderCopy(..) | Statement::FinishQueue(..) | Statement::ForDrained(..) => unreachable!(),
                Statement::ForMap(key, item, source, body) => {
                    let ty = self.expr(source, &locals, None)?;
                    let Some(Applied::Map(key_ty, value_ty)) = Applied::of(ty, &self.applied) else {
                        return Err(error("E0201", source.span, "pair iteration requires a map"));
                    };
                    if !matches!(key_ty, Type::String | Type::Bytes) {
                        return Err(error("E0201", source.span, "pair iteration requires string or bytes keys"));
                    }
                    let mut inner = locals.clone();
                    bind(&mut inner, key, key_ty)?;
                    self.finite_loop(item, value_ty, body, &inner)?;
                }
                Statement::ForArray(n, source, body) => {
                    let ty = self.expr(source, &locals, None)?;
                    let Some(Applied::Array(item)) = Applied::of(ty, &self.applied) else {
                        return Err(error("E0201", source.span, "expected an array to iterate"));
                    };
                    self.finite_loop(n, item, body, &locals)?;
                }
                Statement::ForRange(n, first, end, body) => {
                    for bound in [first, end] {
                        matches_type(self.expr(bound, &locals, Some(Type::Int))?, Type::Int, bound.span)?;
                    }
                    self.finite_loop(n, Type::Int, body, &locals)?;
                }
                Statement::OpenScope(n, kind, cleanup) => {
                    self.acquire_owner(n, *kind, cleanup.as_mut(), &mut locals, &mut owned)?;
                    if matches!(kind, OwnerKind::Task(_)) {
                        locals.scope_origins.insert(n.text.clone(), n.span.start);
                    }
                }
                Statement::MoveOwner(new, old) => {
                    consume_owner(old, &owned, &mut locals)?;
                    if let Some(origin) = locals.scope_origins.get(&old.text).copied() {
                        locals.scope_origins.insert(new.text.clone(), origin);
                    }
                    locals.introduce_owner(new, locals.owner_types[&old.text], &mut owned)?;
                }
                Statement::Own(parent, child) if locals.types.get(&parent.text) == Some(&Type::Realm(RealmType::AppScope)) => {
                    self.app_own(parent, child, &mut locals, &owned)?;
                }
                Statement::Own(parent, child) => self.scope_own(parent, child, &mut locals, &owned)?,
                Statement::PassOwner(op,n) => self.pass_owner(op,n,&mut locals,&owned)?,
                Statement::Branch(n, body, moved) => {
                    self.charge(&tasks::scope_contract(), &locals, n.span)?;
                    locals.require_open(n)?;
                    let ty = self.arm(
                        n.span,
                        body,
                        &mut locals,
                        &channel_owners,
                        &owned,
                        moved,
                        Some(Type::Unit),
                        true,
                        None,
                    )?;
                    matches_type(ty, Type::Unit, body.span)?;
                }
                Statement::Group {
                    race,
                    arms,
                    bindings,
                    hint: annotation,
                    types,
                } => {
                    let span = arms[0].0.span;
                    self.charge(&tasks::scope_contract(), &locals, span)?;
                    self.acquires = true;
                    let tail_hint = bindings
                        .first()
                        .filter(|n| n.text.starts_with("0group_"))
                        .and(hint);
                    let tuple_hints = match tail_hint.and_then(|t| Applied::of(t, &self.applied)) {
                        Some(Applied::Tuple(items)) => items,
                        _ => vec![],
                    };
                    let mut accesses = HashMap::new();
                    for (index, (body, moved)) in arms.iter_mut().enumerate() {
                        let expected = if *race {
                            annotation.or(tail_hint).or_else(|| types.first().copied())
                        } else {
                            tuple_hints.get(index).copied()
                        };
                        let ty = self.arm(
                            body.span,
                            body,
                            &mut locals,
                            &channel_owners,
                            &owned,
                            moved,
                            expected,
                            true,
                            Some(&mut accesses),
                        )?;
                        if let Some(t) = expected {
                            matches_type(ty, t, body.span)?;
                        }
                        if bindings.is_empty() {
                            matches_type(ty, Type::Unit, body.span)?;
                        }
                        if resource::is_affine(ty, &self.applied, &self.declarations)
                            && !matches!(ty, Type::Owner(_))
                            && !self.owned_record(ty)
                            && self.token_kind(ty).is_none()
                        {
                            return Err(error(
                                "E0232",
                                body.span,
                                "unsupported structured result ownership",
                            ));
                        }
                        types.push(ty);
                    }
                    if !*race
                        && tail_hint == Some(Type::Unit)
                        && types.iter().all(|t| *t == Type::Unit)
                    {
                        if let Some(value) = &mut b.value {
                            value.kind = ExprKind::Unit;
                        }
                    }
                    for (name, ty) in bindings.iter().zip(types) {
                        if let Type::Owner(kind) = *ty {
                            self.charge(&kind.contract(), &locals, name.span)?;
                            locals.introduce_owner(name, kind, &mut owned)?;
                        } else if self.owned_record(*ty) || self.token_kind(*ty).is_some() {
                            if let Some(kind) = self.token_kind(*ty) {
                                self.charge(&kind.contract(), &locals, name.span)?;
                            } else { self.record_effects(*ty, &locals, name.span)?; }
                            channel::introduce(
                                &mut locals,
                                &mut channel_owners,
                                name,
                                channels::Endpoint {
                                    kind: channels::Kind::Payload,
                                    item: *ty,
                                    one: false,
                                    consumed: false,
                                },
                            )?;
                        } else {
                            bind(&mut locals, name, *ty)?;
                        }
                    }
                }
                Statement::Spawn(n, body, moved) => {
                    if !matches!(locals.owner_types.get(&n.text),Some(OwnerKind::Task(_))) {return Err(error("E0232", n.span,"spawn requires a task scope"));}
                    self.spawn(n, body, &mut locals, &channel_owners, moved, None)?;
                }
                Statement::LexicalDeinit(span, body) => {
                    self.lexical_deinit(*span, body, &locals)?;
                }
                Statement::Defer(span, body) => {
                    self.defer(*span, body, &locals, can_defer)?;
                }
                Statement::Drain(n, cancel) => {
                    locals.instance_facts.world_changed();
                    if let Some(kind) = locals.owner_types.get(&n.text) { if !kind.close_only() || (!*cancel && !matches!(kind, OwnerKind::Task(_))) {return Err(error("E0232",n.span,"invalid cleanup operation for this owner"));} }
                    locals.require_open(n)?;
                    if !owned.iter().any(|o| o.text == n.text) {
                        return Err(error(
                            "E0230",
                            n.span,
                            "drain TaskScope in its declaring block",
                        ));
                    }
                    locals
                        .scopes
                        .insert(n.text.clone(), tasks::ScopeState::Closed);
                }
                Statement::Let(name, annot, e) | Statement::Var(name, annot, e) => {
                    let ty = if let ExprKind::Realm(RealmExpr::Submit(owner, body, _, moved)) = &mut e.kind {
                        let ExprKind::Name(n) = &owner.kind else {
                            return Err(error("E0232", owner.span, "expected task scope"));
                        };
                        let Some(kind @ OwnerKind::Task(_)) = locals.owner_types.get(&n.text).copied() else {
                            return Err(error("E0232", owner.span, "immediately match submission and dispose rejected work"));
                        };
                        owner.ty = Some(Type::Owner(kind));
                        let hint = annot.and_then(|t| match Applied::of(t, &self.applied) {
                            Some(Applied::Completion(item)) => Some(item),
                            _ => None,
                        });
                        let ty = self.spawn(n, body, &mut locals, &channel_owners, moved, hint)?;
                        e.ty = Some(ty);
                        ty
                    } else {
                        if !mutable {self.connection_capture(e, &mut locals, &owned)?;}
                        self.expr_result(e, &locals, *annot, !mutable)?
                    };
                    if let Some(expected) = annot {
                        matches_type(ty, *expected, e.span)?;
                    }
                    if ty == Type::Owner(OwnerKind::Connection) {
                        self.acquire_owner(name, OwnerKind::Connection, None, &mut locals, &mut owned)?;
                        continue;
                    }
                    bind(&mut locals, name, ty)?;
                    if !mutable && matches!(ty, Type::Realm(RealmType::Spawner(_))) {
                        if let Some(origin) = locals.spawner_origin(e) {
                            locals.scope_origins.insert(name.text.clone(), origin);
                        }
                    }
                    if mutable {
                        locals
                            .places
                            .insert(name.text.clone(), locals.failure_depth);
                    }
                }
                Statement::MapSet(..) => unreachable!("map writes are lowered during checking"),
                Statement::If(binding, c, a, b) => {
                    let (yes, no) = self.branch_scopes(binding.as_ref(), c, &locals)?;
                    let available = Self::branch_endpoints(&locals, &channel_owners);
                    let mut left = HashSet::new();
                    let mut right = HashSet::new();
                    self.block_moves(a, yes, None, &available, &mut left)?;
                    self.block_moves(b, no, None, &available, &mut right)?;
                    let fallthrough = if locals.receiver_outer.is_some() && exits_iteration(a) {
                        right
                    } else if left == right || locals.receiver_outer.is_some() && exits_iteration(b) {
                        left
                    } else {
                        return Err(error("E0230", c.span, "both branches must consume the same endpoints"));
                    };
                    for name in fallthrough { locals.endpoints.get_mut(&name).unwrap().consumed = true; }
                }
                Statement::Assign(name, e) => {
                    let ty = self.writable_place(name, &locals)?;
                    matches_type(self.expr(e, &locals, Some(ty))?, ty, e.span)?;
                }
                Statement::Discard(e) => {
                    self.expr(e, &locals, None)?;
                }
                Statement::Assert(e) => {
                    matches_type(self.expr(e, &locals, None)?, Type::Bool, e.span)?;
                }
            }
        }
        let hint = hint.or_else(|| {
            if !arm_result {
                return None;
            }
            let e = b.value.as_ref()?;
            let ty = match &e.kind {
                ExprKind::Name(n) => locals.endpoints.get(&n.text)?.item,
                ExprKind::Construct(ty, ..) => *ty,
                _ => self.anchor(e, &locals)?,
            };
            self.owned_record(ty).then_some(ty)
        });
        if let Some(e) = b.value.as_mut() {
            if arm_result {
                self.arm_tail(e, hint, &mut locals, &owned)?;
            }
            if !self.record_tail(e,hint,&mut locals,&owned,&channel_owners)? { self.channel_consume(e, &mut locals, &channel_owners,&owned)?; }
        }
        let value = b
            .value
            .as_mut()
            .map(|e| {
                if connection_result {
                    self.connection_capture(e, &mut locals, &owned)?;
                    if let ExprKind::Name(n) = &e.kind {
                        if locals.owner_types.get(&n.text) == Some(&OwnerKind::Connection) {
                            consume_owner(n, &owned, &mut locals)?;
                            e.kind = ExprKind::MoveField(n.clone());
                            e.ty = Some(Type::Owner(OwnerKind::Connection));
                        }
                    }
                }
                self.expr_result(e, &locals, hint, connection_result)
            })
            .transpose()?;
        for owner in &channel_owners {
            if locals.shadows_capture(owner) { continue; }
            if inherited.iter().any(|n| n.text == owner.text && n.span == owner.span) {
                if locals.endpoints[&owner.text].consumed {moved.insert(owner.text.clone());}
                continue;
            }
            let ep = locals.endpoints[&owner.text];
            if let Some(candidate) = locals.capture_uses.get(&owner.text).filter(|c| c.declaration == owner.span.start) {
                if ep.consumed { candidate.used.set(true); }
                if !candidate.used.get() { continue; }
                if ep.kind == channels::Kind::Payload && self.owned_record(ep.item) {
                    self.record_effects(ep.item, &locals, owner.span)?;
                }
                if ep.kind == channels::Kind::Receiver {
                    if let Some(kind) = self.token_kind(ep.item) {
                        self.charge(&kind.contract(), &locals, owner.span)?;
                    }
                }
            }
            if ep.obligation() || ep.kind==channels::Kind::Drained && !ep.consumed && resource::is_affine(ep.item,&self.applied,&self.declarations) {
                let message = match ep.kind {
                    channels::Kind::Payload => "channel payload must be moved or released",
                    channels::Kind::Drained => "iterate the Drained to handle its owned payloads",
                    _ => "channel endpoint must be consumed",
                };
                return Err(error("E0230", owner.span, message));
            }
        }
        for n in owned {
            if let Some(used) = locals.arm_owners.get(&n.text) {
                if locals.scopes[&n.text] == tasks::ScopeState::Open && used.get() {
                    return Err(error("E0230", n.span,"captured owner must be consumed by its arm"));
                }
                if locals.scopes[&n.text] == tasks::ScopeState::Closed {
                    used.set(true);
                    self.charge(&locals.owner_types[&n.text].contract(), &locals, n.span)?;
                }
                continue;
            }
            if n.text.starts_with("0branches_") { continue; }
            if locals.scopes[&n.text] == tasks::ScopeState::Open {
                return Err(if matches!(locals.owner_types[&n.text],OwnerKind::Task(_)) {error("E0230", n.span, "TaskScope must be closed or joined")} else { error("E0232",n.span,"resource must be consumed") });
            }
        }
        Ok(value)
    }
    fn branch_scopes(
        &mut self,
        binding: Option<&Name>,
        cond: &mut Expr,
        locals: &Locals,
    ) -> Result<(Locals, Locals)> {
        if let Some(name) = binding {
            let ty = self.expr(cond, &locals.speculative(), None)?;
            let mut yes = locals.clone();
            bind(&mut yes, name, ty)?;
            Ok((yes, locals.clone()))
        } else {
            matches_type(self.expr(cond, locals, None)?, Type::Bool, cond.span)?;
            Ok((locals.guarded(cond, true), locals.guarded(cond, false)))
        }
    }

    fn value_block(&mut self, b: &mut Block, locals: Locals, hint: Option<Type>) -> Result<Type> {
        self.block(b, locals, hint)?
            .ok_or_else(|| error("E0203", b.span, "expected a block result"))
    }
    // A literal-only arithmetic tree takes its type from a concrete operand
    // or an annotation. Already-typed bindings and calls keep their own type.
    fn roblox_enum_path<'a>(&self, e: &'a Expr, locals: &Locals) -> Option<(&'a Name, &'a Name)> {
        let ExprKind::Field(base, item) = &e.kind else { return None };
        let ExprKind::Field(root, family) = &base.kind else { return None };
        let ExprKind::Name(n) = &root.kind else { return None };
        (n.text == "Enum" && !locals.types.contains_key(&n.text) && !self.constants.contains_key(&n.text))
            .then_some((family, item))
    }

    fn anchor(&self, e: &Expr, locals: &Locals) -> Option<Type> {
        if let Some((family, _)) = self.roblox_enum_path(e, locals) {
            return spatial::Kind::enum_family(&family.text).map(Type::Spatial);
        }
        match &e.kind {
            ExprKind::MoveField(..)|ExprKind::PackRecord(..)|ExprKind::MoveRecord(..)|ExprKind::ReleaseRecord(..)|ExprKind::OwnerMapNew|ExprKind::OwnerMapContains(..)|ExprKind::OwnerMapOp(..)|ExprKind::TransferredToken(..) | ExprKind::ClosePayload(..) | ExprKind::CheckedPayload(..) | ExprKind::ChannelArg(..) | ExprKind::ChannelOp(..) => e.ty,
            ExprKind::RemoteEvent(_, _, remote::Op::SendTo, _) => Some(Type::Unit),
            ExprKind::RemoteEvent(..) => Some(Type::Owner(OwnerKind::Connection)),
            ExprKind::RemoteSend(..) | ExprKind::Sleep(_) | ExprKind::LoopExit(_) | ExprKind::Unit => Some(Type::Unit),
            ExprKind::ProfileScope(_, body) => self.anchor(body, locals),
            ExprKind::UiBuilder | ExprKind::Realm(..) | ExprKind::EventHandler(..) | ExprKind::Engine(..)
            | ExprKind::Invoke(..)
            | ExprKind::Signal(..)
            | ExprKind::FunctionValue(..)
            | ExprKind::Rebind(..)
            | ExprKind::Implement(..)
            | ExprKind::Method(..)
            | ExprKind::Instantiate(..)
            | ExprKind::Array(_)
            | ExprKind::Inout(_) => None,
            ExprKind::Try(v) => match Applied::of(self.anchor(v, locals)?, &self.applied)? {
                Applied::Result(ok, _) => Some(ok),
                _ => None,
            },
            ExprKind::ConstructionBound(b, ..) => Some(Type::Refined(*b)),
            ExprKind::Atom(..) | ExprKind::InoutTransform(_) | ExprKind::Transform(..) | ExprKind::EmptyDeque | ExprKind::EmptySet | ExprKind::Variant(..) | ExprKind::Tuple(_) | ExprKind::EmptyMap => None,
            ExprKind::ExtractOption(base) => {
                match Applied::of(self.anchor(base, locals)?, &self.applied)? {
                    Applied::Option(v) => Some(v),
                    _ => None,
                }
            }
            ExprKind::MapGet(base, ..) => {
                match Applied::of(self.anchor(base, locals)?, &self.applied)? {
                    Applied::Map(_, v) => Some(v),
                    _ => None,
                }
            }
            ExprKind::Int(_) => None,
            ExprKind::Number(_) => Some(Type::Number),
            ExprKind::NumericUnary(op, _) => Some(op.types().1),
            ExprKind::StringOp(op, _) => Some(op.signature().1),
            ExprKind::Name(n) => locals.types.get(&n.text).copied().or_else(|| self.constants.get(&n.text).map(|c| c.ty)),
            ExprKind::Primitive(op, _) => Some(op.result()),
            ExprKind::Bracket(n, _) if locals.types.contains_key(&n.text) => {
                match Applied::of(locals.types[&n.text], &self.applied)? {
                    Applied::Map(_, v) | Applied::Option(v) => Some(v),
                    _ => None,
                }
            }
            ExprKind::Bracket(n, _) => self
                .functions
                .get(&n.text)
                .map(|s| s.result)
                .or_else(|| failure::Primitive::named(&n.text).map(|op| op.result())),
            ExprKind::Block(b) => b.value.as_ref().and_then(|v| self.anchor(v, locals)),
            ExprKind::OptionBlock(_) => None,
            ExprKind::Default(a, b) => self.anchor(a, locals).or_else(|| self.anchor(b, locals)),
            ExprKind::Call(n, _) => self
                .functions
                .get(&n.text)
                .filter(|s| !s.generic)
                .map(|s| s.result)
                .or_else(|| {
                    if self.functions.contains_key(&n.text) || locals.types.contains_key(&n.text) {
                        return None;
                    }
                    numeric::Unary::named(&n.text).map(|op| op.types().1)
                        .or_else(|| strings::Op::named(&n.text).map(|op| op.signature().1))
                }),
            ExprKind::BitNot(a) | ExprKind::Bin(Op::Word(WordOp::Shl | WordOp::Shr), a, _) => self.anchor(a, locals),
            ExprKind::Neg(a) => self.anchor(a, locals).map(Type::unrefined),
            ExprKind::Bin(Op::Add | Op::Sub | Op::Word(_), a, b) => {
                self.operand_anchor(a, b, locals).map(Type::unrefined)
            }
            ExprKind::Bin(op @ (Op::Mul | Op::Div), a, b) => {
                let left = self.anchor(a, locals);
                let right = self.anchor(b, locals);
                if matches!(left, Some(Type::Measured(_))) || matches!(right, Some(Type::Measured(_))) {
                    let dimension = |ty: Option<Type>, operand: &Expr| {
                        ty.and_then(Type::dimension).or_else(|| literal_number(operand).map(|_| [0; 5]))
                    };
                    quantity::combine(dimension(left, a)?, dimension(right, b)?, matches!(op, Op::Div), e.span)
                        .ok().map(Type::from_dimension)
                } else if matches!(op, Op::Div) {
                    Some(Type::Number)
                } else {
                    left.or(right).map(Type::unrefined)
                }
            }
            ExprKind::If(_, a, b) | ExprKind::IfLet(_, _, a, b) => [a, b]
                .iter()
                .filter_map(|block| block.value.as_ref())
                .find_map(|value| self.anchor(value, locals)),
            ExprKind::Construct(t, ..) => Some(*t),
            ExprKind::Match(value, arms) => {
                let variants = self.variants(self.anchor(value, locals)?, value.span)?;
                self.arm_anchor(arms, &variants, locals)
            }
            ExprKind::Field(base, n) => {
                let base_ty = self.anchor(base, locals)?;
                if let Type::Nominal(id) = base_ty {
                    if let Some(class) = self.declarations.get(&id).and_then(|d| d.client_class) {
                        return bindings::properties::lookup(class, &n.text)
                            .map(|spec| spec.ty.to_type());
                    }
                }
                self.field_type(base_ty, n, base.span).ok()
            }
            ExprKind::ClientPropertyRead(_, _, _, prop) => {
                Some(bindings::properties::get(*prop).ty.to_type())
            }
            ExprKind::ClientPropertyWrite(..) => Some(Type::Unit),
            ExprKind::Scene(scene) => Some(scene.result),
            ExprKind::RobloxEnum(kind, _) => Some(Type::Spatial(*kind)),
            ExprKind::Asset(kind, ..) => Some(Type::Asset(*kind)),
            ExprKind::String(_) => Some(Type::String),
            ExprKind::Bool(_) | ExprKind::Not(_) | ExprKind::Bin(..) => Some(Type::Bool),
        }
    }
    fn arm_anchor(
        &self,
        arms: &[Arm],
        variants: &[(Name, Fields)],
        locals: &Locals,
    ) -> Option<Type> {
        arms.iter().find_map(|arm| {
            let (_, fields) = variants.iter().find(|(n, _)| n.text == arm.variant.text)?;
            let mut scope = locals.clone();
            for (name, (_, ty)) in arm.bindings.iter().zip(fields) {
                scope.types.insert(name.text.clone(), *ty);
            }
            self.anchor(arm.body.value.as_ref()?, &scope)
        })
    }
    fn expr(&mut self, e: &mut Expr, locals: &Locals, hint: Option<Type>) -> Result<Type> {
        self.expr_result(e, locals, hint, false)
    }

    fn expr_result(&mut self, e: &mut Expr, locals: &Locals, hint: Option<Type>, accept_connection: bool) -> Result<Type> {
        let ty = self.expr_in_scope(e, locals, hint, accept_connection)?;
        self.check_grant_scope(ty, e.span)?;
        Ok(ty)
    }

    fn expr_in_scope(&mut self, e: &mut Expr, locals: &Locals, hint: Option<Type>, accept_connection: bool) -> Result<Type> {
        if let Some((family, item)) = self.roblox_enum_path(e, locals) {
            let kind = spatial::Kind::enum_family(&family.text).ok_or_else(||
                error("E0204", family.span, format!("unknown Roblox enum family {}", family.text)))?;
            let code = kind.enum_code(&item.text).ok_or_else(||
                error("E0204", item.span, format!("unknown Roblox enum item Enum.{}.{}", family.text, item.text)))?;
            e.kind = ExprKind::RobloxEnum(kind, code);
            self.uses_roblox_enum = true;
        }
        if let ExprKind::Call(n, args) = &mut e.kind {
            if n.text == "old"
                && (locals.post_snapshots.is_some() || !self.functions.contains_key("old"))
            {
                let invalid = || {
                    error(
                        "E0241",
                        e.span,
                        "old requires a direct scalar, map or set field of an inout parameter in ensures",
                    )
                };
                let snapshots = locals.post_snapshots.as_ref().ok_or_else(invalid)?;
                let [arg] = args.as_mut_slice() else {
                    return Err(invalid());
                };
                let place = Place::from_expr(arg).ok_or_else(invalid)?;
                if place.fields.len() != 1 || !snapshots.roots.contains(&place.root.text) {
                    return Err(invalid());
                }
                let ty = self.expr(arg, locals, None)?;
                if !matches!(
                    ty,
                    Type::Int | Type::Bool | Type::Number | Type::String | Type::I32 | Type::U32
                ) && !matches!(Applied::of(ty, &self.applied), Some(Applied::Map(..) | Applied::Set(_))) {
                    return Err(invalid());
                }
                let mut captures = snapshots.places.borrow_mut();
                let index = captures
                    .iter()
                    .position(|p| {
                        p.root.text == place.root.text && p.fields[0].text == place.fields[0].text
                    })
                    .unwrap_or_else(|| {
                        captures.push(place);
                        captures.len() - 1
                    });
                e.kind = ExprKind::Name(Name {
                    text: format!("$old{index}"),
                    span: e.span,
                });
                e.ty = Some(ty);
                return Ok(ty);
            }
        }
        if let ExprKind::Name(n) | ExprKind::Bracket(n, _) | ExprKind::Call(n, _) = &e.kind {
            if locals.forbidden_spawners.contains(&n.text) {
                return Err(error("E0230", n.span, "task cannot capture its own spawner"));
            }
        }
        match &e.kind {
            ExprKind::Name(n) | ExprKind::Call(n, _) | ExprKind::Bracket(n, _)
                if locals.captured_places.contains(&n.text) =>
            {
                return Err(error(
                    "E0230",
                    n.span,
                    "task cannot capture a mutable place",
                ));
            }
            _ => {}
        }
        if matches!(e.kind,ExprKind::MoveField(..)|ExprKind::PackRecord(..)|ExprKind::MoveRecord(..)|ExprKind::ReleaseRecord(..)|ExprKind::OwnerMapNew|ExprKind::OwnerMapContains(..)|ExprKind::OwnerMapOp(..)) { return Ok(e.ty.unwrap()); }
        if self.owner_map_contains(e,locals)? {return Ok(Type::Bool);}
        if let Some(ty) = self.channel_expr(e, locals)? { e.ty = Some(ty); return Ok(ty); }
        if let ExprKind::Call(op, args) = &e.kind {
            if matches!(op.text.as_str(), "close" | "join")
                && matches!(args.as_slice(), [arg] if self.anchor(arg, locals) == Some(Type::Realm(RealmType::AppScope)))
            {
                return Err(error("E0232", op.span, "only the bootstrap can drain AppScope"));
            }
        }
        if let ExprKind::Name(n) = &e.kind {
            if let Some(access) = locals.arm_places.get(&n.text) { access.set(access.get().max(Some(Access::Read))); }
            if locals.endpoints.contains_key(&n.text) {
                return Err(error("E0230", n.span, "channel endpoint cannot be copied into a value"));
            }
            if locals.scopes.contains_key(&n.text) {
                locals.require_open(n)?;
                return Err(error("E0230", n.span, "resource owner cannot be copied"));
            }
        }
        if let ExprKind::Name(name) = &e.kind {
            if !locals.types.contains_key(&name.text) {
                if let Some(constant) = self.constants.get(&name.text) {
                    e.kind = constant.value.kind.clone();
                    e.ty = Some(constant.ty);
                    return Ok(constant.ty);
                }
            }
        }
        if hint.is_some_and(|t| t.dimension().is_some()) && matches!(e.kind, ExprKind::Neg(_)) {
            if let Some(value) = literal_number(e) {
                e.kind = ExprKind::Number(value);
            }
        }
        if let ExprKind::Neg(a) = &e.kind {
            if let ExprKind::Int(n) = a.kind {
                if hint != Some(Type::Number) {
                    e.kind = ExprKind::Int(-n);
                }
            }
        }
        let explicit = if let ExprKind::Instantiate(n, t, span, args) = &mut e.kind {
            let argument = (*t, *span);
            e.kind = ExprKind::Call(n.clone(), std::mem::take(args));
            Some(argument)
        } else {
            None
        };
        if let ExprKind::Call(name, args) = &mut e.kind {
            if explicit.is_none()
                && !self.functions.contains_key(&name.text)
                && !locals.types.contains_key(&name.text)
            {
                if let Some(op) = numeric::Unary::named(&name.text) {
                    if args.len() != 1 {
                        return Err(error("E0205", e.span, format!("{} expects one argument", name.text)));
                    }
                    e.kind = ExprKind::NumericUnary(op, Box::new(args.pop().unwrap()));
                } else if let Some(op) = strings::Op::named(&name.text) {
                    e.kind = ExprKind::StringOp(op, std::mem::take(args));
                }
            }
        }
        let bracket = matches!(e.kind, ExprKind::Bracket(..));
        if let ExprKind::Bracket(n, args) = &mut e.kind {
            if locals.failure_depth == 0 {
                return Err(error(
                    "E0209",
                    e.span,
                    "failable operation requires a failure context",
                ));
            }
            if matches!(
                locals
                    .types
                    .get(&n.text)
                    .and_then(|t| Applied::of(*t, &self.applied)),
                Some(Applied::Option(_))
            ) {
                if !args.is_empty() {
                    return Err(error(
                        "E0205",
                        e.span,
                        "option extraction takes no arguments",
                    ));
                }
                e.kind = ExprKind::ExtractOption(Box::new(Expr {
                    kind: ExprKind::Name(n.clone()),
                    span: n.span,
                    ty: None,
                }));
            } else if let Some(Applied::Map(..)) = locals
                .types
                .get(&n.text)
                .and_then(|t| Applied::of(*t, &self.applied))
            {
                if args.len() != 1 {
                    return Err(error("E0205", e.span, "map lookup takes one key"));
                }
                e.kind = ExprKind::MapGet(
                    Box::new(Expr {
                        kind: ExprKind::Name(n.clone()),
                        span: n.span,
                        ty: None,
                    }),
                    Box::new(args.pop().unwrap()),
                    Default::default(),
                );
            } else if !self.functions.contains_key(&n.text) && !locals.types.contains_key(&n.text) {
                if let Some(op) = failure::Primitive::named(&n.text) {
                    e.kind = ExprKind::Primitive(op, std::mem::take(args));
                }
            }
        }
        // A projection reads only that path. Its base forms the address.
        let mut unrestricted;
        let locals = if let Some(place) = (!locals.loans.is_empty())
            .then(|| Place::from_expr(e))
            .flatten()
        {
            locals.available(&place, e.span)?;
            unrestricted = locals.clone();
            unrestricted.loans.clear();
            &unrestricted
        } else {
            locals
        };
        match &mut e.kind {
            ExprKind::Name(n)
                if !locals.types.contains_key(&n.text) && self.functions.contains_key(&n.text) =>
            {
                e.kind = ExprKind::FunctionValue(n.clone());
            }
            ExprKind::Call(n, args) if locals.types.contains_key(&n.text) && explicit.is_none() => {
                let base = Expr {
                    kind: ExprKind::Name(n.clone()),
                    span: n.span,
                    ty: None,
                };
                e.kind = ExprKind::Invoke(Box::new(base), std::mem::take(args));
            }
            _ => {}
        }
        if let ExprKind::Method(base, method, args) = &e.kind {
            if method.text == "await" && args.is_empty() && self.anchor(base, locals).is_some_and(|ty| matches!(Applied::of(ty, &self.applied), Some(Applied::Completion(_)))) {
                e.kind = ExprKind::Realm(RealmExpr::Await(base.clone()));
            }
        }
        if let Some(statement) = self.map_write(e, locals)? {
            // A map update is a unit expression whose write-back uses the ordinary place machinery.
            let value = Expr {
                kind: ExprKind::Unit,
                ty: Some(Type::Unit),
                span: e.span,
            };
            e.kind = ExprKind::Block(Block {
                statements: vec![statement],
                value: Some(Box::new(value)),
                span: e.span,
            });
            e.ty = Some(Type::Unit);
            return Ok(Type::Unit);
        }
        let mut rewrite = None;
        let mut ty = match &mut e.kind {
            ExprKind::ConstructionBound(b, _, arg) => {
                let actual = self.expr(arg, locals, Some(Type::Number))?;
                matches_type(actual, Type::Number, arg.span)?;
                Type::Refined(*b)
            }
            ExprKind::MoveField(..)|ExprKind::PackRecord(..)|ExprKind::MoveRecord(..)|ExprKind::ReleaseRecord(..)|ExprKind::OwnerMapNew|ExprKind::OwnerMapContains(..)|ExprKind::OwnerMapOp(..)|ExprKind::TransferredToken(..) | ExprKind::ClosePayload(..) | ExprKind::CheckedPayload(..) | ExprKind::ChannelArg(..) | ExprKind::ChannelOp(..) => unreachable!(),
            ExprKind::LoopExit(_) => {
                let outer = locals.receiver_outer.as_ref().ok_or_else(|| error("E0230",e.span,"loop exit requires an array, range or receiver loop"))?;
                if locals.endpoints.iter().any(|(n,ep)| !outer.contains(n) && (ep.obligation() || ep.kind == channels::Kind::Drained && !ep.consumed && resource::is_affine(ep.item,&self.applied,&self.declarations)))
                    || locals.scopes.iter().any(|(n,s)| !outer.contains(n) && *s == tasks::ScopeState::Open) {
                    return Err(error("E0230",e.span,"consume iteration owners before leaving the iteration"));
                }
                Type::Unit
            }
            ExprKind::UiBuilder => Type::Ui(UiType::Builder),
            ExprKind::Unit => Type::Unit,
            ExprKind::ProfileScope(label, body) => {
                matches_type(self.expr(label, locals, Some(Type::String))?, Type::String, label.span)?;
                let capture = self.callback_capture(locals);
                let outer = self.context.clone();
                self.context.context = outer.context.max(Context::NoYield);
                self.context.invocation.remove(&Effect::Yields);
                self.context.invocation.remove(&Effect::Awaits);
                let result = self.enclosing_result.take();
                let checked = self.expr(body, &capture, hint);
                self.enclosing_result = result;
                self.context = outer;
                checked?
            }
            ExprKind::Realm(op) => self.realm_operation(op, locals, e.span)?,
            ExprKind::EventHandler(..) => return Err(error("E0224", e.span, "expected handler in callback position")),
            ExprKind::RemoteEvent(name, request, op, args) => {
                self.remote_uses.insert(name.text.clone());
                self.remote_event(*request,*op,args,locals,e.span)?
            }
            ExprKind::RemoteSend(name, request, payload) => {
                self.remote_uses.insert(name.text.clone());
                if self.realm != packages::Realm::Client {
                    return Err(error("E0252", e.span, "sending a remote requires a client crate"));
                }
                let io = Effects::from([Effect::Io("remotes")]);
                let contract = EffectContract {
                    invocation: io.clone(), authority: io, context: Context::NoYield,
                };
                self.charge(&contract, locals, e.span)?;
                let actual = self.expr(payload, locals, Some(*request))?;
                matches_type(actual, *request, payload.span)?;
                Type::Unit
            }
            ExprKind::Sleep(seconds) => {
                self.charge(&tasks::scope_contract(), locals, e.span)?;
                if !matches!(self.expr(seconds, locals, None)?, Type::Number | Type::Int) {
                    return Err(error("E0201", seconds.span, "sleep requires numeric seconds"));
                }
                Type::Unit
            }
            ExprKind::Engine(op, args) => self.engine(*op, args, locals, e.span, false)?,
            ExprKind::FunctionValue(n) => self.function_value(n, hint)?,
            ExprKind::Invoke(base, args) => self.indirect(base, None, args, locals)?,
            ExprKind::Atom(item, value) => self.new_atom(*item, value, locals, hint)?,
            ExprKind::InoutTransform(_) | ExprKind::Transform(..) => return Err(error("E0201", e.span, "unexpected transformation")),
            ExprKind::EmptyDeque => self.new_deque(hint, locals, e.span)?,
            ExprKind::EmptySet => hint.filter(|t| matches!(Applied::of(*t,&self.applied), Some(Applied::Set(_))))
                .ok_or_else(|| error("E0201", e.span, "Set.new() needs an expected Set type"))?,
            ExprKind::Method(base, method, args) => {
                let ty = self.expr(base, locals, None)?;
                if let Type::Ui(kind) = ty {
                    self.ui_method(kind, method, args, locals)?
                } else if let Some(result) = self.shared_method(ty, method, args, locals)? {
                    result
                } else if let Type::Nominal(id) = ty {
                    if let Some(class) = self.declarations.get(&id).and_then(|d| d.client_class) {
                        let Some(prop_name) =
                            method.text.strip_prefix("set").filter(|s| !s.is_empty())
                        else {
                            return Err(error(
                                "E0205",
                                method.span,
                                format!("unknown method '{}' on Roblox {} handle", method.text, class),
                            ));
                        };
                        let spec = bindings::properties::lookup(class, prop_name).ok_or_else(|| {
                            error(
                                "E0204",
                                method.span,
                                format!("unknown Roblox property '{}' on {}", prop_name, class),
                            )
                        })?;
                        if !spec.writable {
                            return Err(error(
                                "E0231",
                                method.span,
                                format!("Roblox property '{}.{}' is read-only", class, prop_name),
                            ));
                        }
                        let value_ty = spec.ty.to_type();
                        self.arguments(args, &[value_ty], locals, method.span)?;
                        self.charge(
                            &EffectContract {
                                invocation: Effects::from([Effect::Writes]),
                                authority: Effects::from([Effect::Writes]),
                                context: Context::NoYield,
                            },
                            locals,
                            method.span,
                        )?;
                        if spec.ty.needs_spatial() {
                            self.uses_roblox_enum = true;
                        }
                        let receiver = std::mem::replace(
                            base,
                            Box::new(Expr {
                                kind: ExprKind::Unit,
                                span: base.span,
                                ty: None,
                            }),
                        );
                        let value = Box::new(args.pop().unwrap());
                        rewrite = Some(ExprKind::ClientPropertyWrite(
                            receiver,
                            id,
                            native::client::scope_for_class(class),
                            spec.id,
                            value,
                        ));
                        Type::Unit
                    } else {
                        self.indirect_typed(base, ty, Some(method), args, locals)?
                    }
                } else {
                    self.indirect_typed(base, ty, Some(method), args, locals)?
                }
            }
            ExprKind::Signal(name, op, ty, args) => self.signal(name, *op, *ty, args, locals)?,
            ExprKind::Implement(ty, base) => {
                let mut slot = Callable::of(*ty, &self.applied).unwrap();
                slot.slot = None;
                let expected = Applied::intern(&mut self.applied, Applied::Callable(slot));
                matches_type(
                    self.expr(base, locals, Some(expected))?,
                    expected,
                    base.span,
                )?;
                *ty
            }
            ExprKind::Rebind(_) => unreachable!(),
            ExprKind::Instantiate(..) => unreachable!(),
            ExprKind::Array(items) => {
                let mut element = match hint.and_then(|t| Applied::of(t, &self.applied)) {
                    Some(Applied::Array(t)) => Some(t),
                    _ => None,
                };
                for item in items {
                    let actual = self.expr(item, locals, element)?;
                    generic::element(actual, &self.applied, item.span)?;
                    if let Some(t) = element {
                        matches_type(actual, t, item.span)?;
                    }
                    element = Some(actual);
                }
                let t = element
                    .ok_or_else(|| error("E0201", e.span, "empty array needs an element type"))?;
                self.dense |= t == Type::Param;
                Applied::intern(&mut self.applied, Applied::Array(t))
            }
            ExprKind::ExtractOption(base) => {
                if locals.failure_depth == 0 {
                    return Err(error(
                        "E0209",
                        e.span,
                        "option extraction requires a failure context",
                    ));
                }
                let ty = self.expr(base, locals, None)?;
                let Some(Applied::Option(t)) = Applied::of(ty, &self.applied) else {
                    return Err(error("E0201", base.span, "expected Option"));
                };
                t
            }
            ExprKind::EmptyMap => hint
                .filter(|t| matches!(Applied::of(*t, &self.applied), Some(Applied::Map(..))))
                .ok_or_else(|| error("E0201", e.span, "Map() requires an expected Map type"))?,
            ExprKind::MapGet(base, key, paths) => {
                if locals.failure_depth == 0 {
                    return Err(error(
                        "E0209",
                        e.span,
                        "map lookup requires a failure context",
                    ));
                }
                let ty = self.expr(base, locals, None)?;
                let Some(Applied::Map(k, v)) = Applied::of(ty, &self.applied) else {
                    return Err(error("E0201", base.span, "lookup requires a map"));
                };
                *paths = self.key_paths(k, key.span)?;
                matches_type(self.expr(key, locals, Some(k))?, k, key.span)?;
                v
            }
            ExprKind::Tuple(fields) => {
                let hints = match hint.and_then(|t| Applied::of(t, &self.applied)) {
                    Some(Applied::Tuple(ts)) => ts,
                    _ => Vec::new(),
                };
                let ts = fields
                    .iter_mut()
                    .enumerate()
                    .map(|(i, f)| self.expr(f, locals, hints.get(i).copied()))
                    .collect::<Result<Vec<_>>>()?;
                Applied::intern(&mut self.applied, Applied::Tuple(ts))
            }
            ExprKind::Inout(_) => {
                return Err(error("E0213", e.span, "inout requires an inout parameter"))
            }
            ExprKind::Try(v) => {
                let operand = self.expr(v, locals, None)?;
                let Some(Applied::Result(ok, err)) = Applied::of(operand, &self.applied) else {
                    return Err(error("E0201", v.span, "try expects a Result"));
                };
                let Some(Applied::Result(_, target)) = self
                    .enclosing_result
                    .and_then(|t| Applied::of(t, &self.applied))
                else {
                    return Err(error(
                        "E0201",
                        e.span,
                        "try requires a Result-returning function",
                    ));
                };
                matches_type(err, target, v.span)?;
                self.propagates = true;
                ok
            }
            ExprKind::Variant(name, args) => {
                let tag = name.text.as_str();
                if args.len() != usize::from(tag != "None") {
                    return Err(error("E0205", e.span, "wrong constructor arity"));
                }
                let shape = hint.and_then(|t| Applied::of(t, &self.applied));
                let payload = match (tag, shape) {
                    ("Some" | "None", Some(Applied::Option(t))) => Some(t),
                    ("Ok", Some(Applied::Result(t, _))) | ("Err", Some(Applied::Result(_, t))) => {
                        Some(t)
                    }
                    ("Some", None) if hint.is_none() => None,
                    _ => {
                        return Err(error(
                            "E0201",
                            e.span,
                            "constructor requires a matching Option or Result type",
                        ))
                    }
                };
                if let Some(arg) = args.first_mut() {
                    let actual = self.expr(arg, locals, payload)?;
                    if let Some(expected) = payload {
                        matches_type(actual, expected, arg.span)?;
                    }
                    hint.unwrap_or_else(|| {
                        Applied::intern(&mut self.applied, Applied::Option(actual))
                    })
                } else {
                    hint.unwrap()
                }
            }
            ExprKind::Primitive(op, args) => {
                if locals.failure_depth == 0 {
                    return Err(error("E0209", e.span, "failable operation requires a failure context"));
                }
                let params = op.params();
                let count = params.len();
                if args.len() != count {
                    return Err(error(
                        "E0205",
                        e.span,
                        format!("expected {count} arguments"),
                    ));
                }
                for (arg, &ty) in args.iter_mut().zip(params) {
                    matches_type(self.expr(arg, locals, Some(ty))?, ty, arg.span)?;
                }
                op.result()
            }
            ExprKind::OptionBlock(body) => {
                let payload = match hint.and_then(|t| Applied::of(t, &self.applied)) {
                    Some(Applied::Option(inner)) => Some(inner),
                    _ => None,
                };
                let inner = self.expr(body, &locals.speculative(), payload)?;
                Applied::intern(&mut self.applied, Applied::Option(inner))
            }
            ExprKind::Block(b) => self.value_block(b, locals.clone(), hint)?,
            ExprKind::Default(a, b) => {
                let ty = self.expr(
                    a,
                    &locals.speculative(),
                    hint.or_else(|| self.anchor(b, locals)),
                )?;
                matches_type(self.expr(b, locals, Some(ty))?, ty, b.span)?;
                ty
            }
            ExprKind::IfLet(n, init, a, b) => {
                let (yes, no) = self.branch_scopes(Some(n), init, locals)?;
                let ty = self.value_block(
                    a,
                    yes,
                    hint.or_else(|| b.value.as_ref().and_then(|e| self.anchor(e, locals))),
                )?;
                matches_type(self.value_block(b, no, Some(ty))?, ty, b.span)?;
                ty
            }
            ExprKind::Int(n) => {
                let ty = hint
                    .filter(|t| t.dimension().is_some() || matches!(t, Type::Int | Type::I32 | Type::U32))
                    .unwrap_or(Type::Int);
                if matches!(ty, Type::Refined(bounds) if !bounds.contains(*n as f64)) {
                    return Err(error("E0101", e.span, "literal outside refinement interval"));
                }
                if (ty == Type::I32 && i32::try_from(*n).is_err())
                    || (ty == Type::U32 && u32::try_from(*n).is_err())
                {
                    return Err(error(
                        "E0101",
                        e.span,
                        format!("integer literal outside {ty:?} range"),
                    ));
                }
                ty
            }
            ExprKind::Construct(t, variant, args, base) => {
                let Type::Nominal(id) = t else { unreachable!() };
                if self.declarations[id].opaque { return Err(error("E0240",e.span,"opaque value requires native acquisition")); }
                let shape = &self.declarations[id].shape;
                let fields = match (shape, variant) {
                    (Shape::Record(fs), None) => fs,
                    (Shape::Enum(vs), Some(n)) => {
                        &vs.iter()
                            .find(|v| v.0.text == n.text)
                            .ok_or_else(|| error("E0204", n.span, "unknown variant"))?
                            .1
                    }
                    _ => return Err(error("E0201", e.span, "invalid constructor")),
                }
                .clone();
                let mut seen = HashSet::new();
                for (i, (field, arg)) in args.iter_mut().enumerate() {
                    let (declared, ty) = if let Some(n) = field {
                        if !seen.insert(n.text.clone()) {
                            return Err(error("E0202", n.span, "duplicate field"));
                        }
                        fields
                            .iter()
                            .find(|f| f.0.text == n.text)
                            .ok_or_else(|| error("E0204", n.span, "unknown field"))?
                    } else {
                        fields
                            .get(i)
                            .ok_or_else(|| error("E0205", arg.span, "extra payload"))?
                    };
                    let ty = *ty;
                    let actual = self.expr(arg, locals, Some(ty))?;
                    if let Type::Refined(bounds) = ty {
                        if actual != ty && actual.unrefined() == Type::Number {
                            let inner = std::mem::replace(&mut arg.kind, ExprKind::Unit);
                            let operand = Expr { kind: inner, ty: Some(actual), span: arg.span };
                            arg.kind = ExprKind::ConstructionBound(bounds, declared.text.clone(), Box::new(operand));
                            arg.span = e.span;
                            arg.ty = Some(ty);
                            continue;
                        }
                    }
                    matches_type(actual, ty, arg.span)?;
                }
                if let Some(b) = base {
                    matches_type(self.expr(b, locals, Some(*t))?, *t, b.span)?;
                } else if args.len() != fields.len() {
                    return Err(error("E0205", e.span, "missing constructor fields"));
                }
                *t
            }
            ExprKind::Field(base, n) => {
                let t = self.expr(base, locals, None)?;
                if let Type::Nominal(id) = t {
                    if let Some(class) = self.declarations.get(&id).and_then(|d| d.client_class) {
                        let spec = bindings::properties::lookup(class, &n.text).ok_or_else(|| {
                            error(
                                "E0204",
                                n.span,
                                format!("unknown Roblox property '{}' on {}", n.text, class),
                            )
                        })?;
                        self.charge(
                            &EffectContract {
                                invocation: Effects::from([Effect::Reads]),
                                authority: Effects::from([Effect::Reads]),
                                context: Context::NoYield,
                            },
                            locals,
                            n.span,
                        )?;
                        if spec.ty.needs_spatial() {
                            self.uses_roblox_enum = true;
                        }
                        let receiver = std::mem::replace(
                            base,
                            Box::new(Expr {
                                kind: ExprKind::Unit,
                                span: base.span,
                                ty: None,
                            }),
                        );
                        rewrite = Some(ExprKind::ClientPropertyRead(
                            receiver,
                            id,
                            native::client::scope_for_class(class),
                            spec.id,
                        ));
                        spec.ty.to_type()
                    } else {
                        self.field_type(t, n, base.span)?
                    }
                } else {
                    self.field_type(t, n, base.span)?
                }
            }
            ExprKind::ClientPropertyRead(..) | ExprKind::ClientPropertyWrite(..) => unreachable!(),
            ExprKind::Match(value, arms) => {
                let t = if let ExprKind::Realm(RealmExpr::Submit(owner, body, _, moved)) = &mut value.kind {
                    let t = match value.ty { Some(t) => t, None => self.submission(owner, body, arms, locals, &[], moved)? };
                    value.ty = Some(t);
                    t
                } else if let ExprKind::Engine(engine::Operation::Clone, args) = &mut value.kind {
                    handles::check_clone_arms(arms, value.span)?;
                    let t =
                        self.engine(engine::Operation::Clone, args, locals, value.span, true)?;
                    value.ty = Some(t);
                    t
                } else {
                    self.expr(value, locals, None)?
                };
                let vs = self
                    .variants(t, value.span)
                    .ok_or_else(|| error("E0201", value.span, "expected enum, Option or Result"))?;
                let mut seen = HashSet::new();
                let hint = hint.or_else(|| self.arm_anchor(arms, &vs, locals));
                let mut result = None;
                for arm in arms {
                    let n = &arm.variant;
                    if let Some(owner) = arm.owner {
                        matches_type(owner, t, n.span)?;
                    }
                    let fs = &vs
                        .iter()
                        .find(|v| v.0.text == n.text)
                        .ok_or_else(|| error("E0204", n.span, "unknown variant"))?
                        .1;
                    if !seen.insert(n.text.clone()) {
                        return Err(error("E0202", n.span, "duplicate arm"));
                    }
                    if fs.len() != arm.bindings.len() {
                        return Err(error("E0205", n.span, "wrong pattern arity"));
                    }
                    let mut scope = locals.clone();
                    for (b, (_, ty)) in arm.bindings.iter().zip(fs) {
                        bind(&mut scope, b, *ty)?;
                    }
                    if scope.receiver_outer.is_some() && arm.body.value.is_none() && result.or(hint)==Some(Type::Unit) {
                        arm.body.value=Some(Box::new(Expr {kind:ExprKind::Unit,span:arm.body.span,ty:None}));
                    }
                    let ty = self.value_block(&mut arm.body, scope, result.or(hint))?;
                    if let Some(r) = result {
                        matches_type(ty, r, arm.body.span)?;
                    }
                    result = Some(ty);
                }
                if seen.len() != vs.len() {
                    return Err(error("E0208", e.span, "missing match arm"));
                }
                result.ok_or_else(|| error("E0208", e.span, "empty match"))?
            }
            ExprKind::NumericUnary(op, arg) => {
                let (input, result) = op.types();
                matches_type(self.expr(arg, locals, Some(input))?, input, arg.span)?;
                result
            }
            ExprKind::StringOp(op, args) => {
                let (params, result) = op.signature();
                if args.len() != params.len() {
                    return Err(error(
                        "E0205",
                        e.span,
                        format!("expected {} arguments, found {}", params.len(), args.len()),
                    ));
                }
                for (arg, &ty) in args.iter_mut().zip(params) {
                    matches_type(self.expr(arg, locals, Some(ty))?, ty, arg.span)?;
                }
                result
            }
            ExprKind::Number(n) => {
                let ty = hint.filter(|t| t.dimension().is_some()).unwrap_or(Type::Number);
                if matches!(ty, Type::Refined(bounds) if !bounds.contains(*n)) {
                    return Err(error("E0101", e.span, "literal outside refinement interval"));
                }
                ty
            }
            ExprKind::Scene(scene) => { scene.check(self.realm, e.span)?; scene.result },
            ExprKind::RobloxEnum(kind, _) => Type::Spatial(*kind),
            ExprKind::Asset(kind, ..) => Type::Asset(*kind),
            ExprKind::String(_) => Type::String,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Name(n) => *locals
                .types
                .get(&n.text)
                .ok_or_else(|| error("E0204", n.span, format!("unknown binding '{}'", n.text)))?,
            ExprKind::Call(n, args) | ExprKind::Bracket(n, args) => {
                if locals.types.contains_key(&n.text) {
                    return Err(error("E0205", n.span, "scalar binding is not callable"));
                }
                let sig = self.functions.get(&n.text).ok_or_else(|| {
                    error("E0204", n.span, format!("unknown function '{}'", n.text))
                })?;
                if bracket != sig.effects.invocation.contains(&Effect::Fails) {
                    return Err(error(
                        "E0209",
                        e.span,
                        if sig.effects.invocation.contains(&Effect::Fails) {
                            "failable function requires a bracket call"
                        } else {
                            "ordinary function requires a parenthesized call"
                        },
                    ));
                }
                if sig.params.len() != args.len() {
                    return Err(error(
                        "E0205",
                        e.span,
                        format!(
                            "expected {} arguments, found {}",
                            sig.params.len(),
                            args.len()
                        ),
                    ));
                }
                let mut sig = self.ready_signature(n)?;
                self.acquires |= sig.acquires;
                n.text.clone_from(&sig.symbol);

                let mut scope = locals.clone();
                for (arg, required) in args.iter_mut().zip(&sig.inout) {
                    if let ExprKind::Inout(place) = &arg.kind {
                        if !required {
                            return Err(error("E0213", arg.span, "unexpected inout argument"));
                        }
                        scope.available(place, arg.span)?;
                        arg.ty = Some(self.writable_place(place, locals)?);
                        scope.loans.push(place.clone());
                    } else if *required {
                        return Err(error("E0213", arg.span, "expected explicit inout argument"));
                    }
                }
                self.instantiate(&mut sig, explicit, args, hint, &scope, e.span)?;
                for (arg, t) in args.iter_mut().zip(sig.params) {
                    let actual = match arg.ty {
                        Some(t) => t,
                        None => self.expr(arg, &scope, Some(t))?,
                    };
                    matches_type(actual, t, arg.span)?;
                }
                self.charge(&sig.effects, locals, n.span)?;
                sig.result
            }
            ExprKind::Neg(a) => {
                let ty = self.expr(a, locals, hint)?;
                if ty.dimension().is_none() && !matches!(ty, Type::Int | Type::I32 | Type::U32) {
                    return Err(error("E0201", a.span, "expected numeric operand"));
                }
                ty.unrefined()
            }
            ExprKind::BitNot(a) => self.word_operand(a, locals, hint)?,
            ExprKind::Not(a) => {
                matches_type(self.expr(a, locals, None)?, Type::Bool, a.span)?;
                Type::Bool
            }
            ExprKind::Bin(op, a, b) => self.binary(*op, a, b, locals, hint, e.span)?,
            ExprKind::If(c, a, b) => {
                let (yes_scope, no_scope) = self.branch_scopes(None, c, locals)?;
                let branch_hint =
                    hint.or_else(|| b.value.as_ref().and_then(|v| self.anchor(v, locals)));
                let yes = self.value_block(a, yes_scope, branch_hint)?;
                matches_type(self.value_block(b, no_scope, Some(yes))?, yes, b.span)?;
                yes
            }
        };
        if let Some(kind) = rewrite {
            e.kind = kind;
        }
        if resource::is_affine(ty, &self.applied, &self.declarations) {
            let transfers_connection = accept_connection
                && ty == Type::Owner(OwnerKind::Connection)
                && locals.failure_depth == 0
                && matches!(e.kind, ExprKind::RemoteEvent(..) | ExprKind::Signal(_, SignalOp::Connect, ..)
                    | ExprKind::Call(..) | ExprKind::Invoke(..) | ExprKind::Method(..));
            if !transfers_connection && ty != Type::Engine(HandleClass::OwnedInstance) {
                return Err(error("E0232", e.span, "resource value requires a consuming operation"));
            }
        }
        if !generic::supported(ty, &self.applied) {
            return Err(error(
                "E0201",
                e.span,
                "unsupported open generic representation",
            ));
        }
        if let Some(want) = hint.filter(|want| *want != ty) {
            if let (Some((actual_ty, actual)), Some(target)) =
                (self.callable_type(ty), Callable::of(want, &self.applied))
            {
                actual.fits(&target, e.span)?;
                let value = std::mem::replace(&mut e.kind, ExprKind::Bool(false));
                e.kind = ExprKind::Rebind(Box::new(Expr {
                    kind: value,
                    span: e.span,
                    ty: Some(actual_ty),
                }));
                ty = want;
            }
        }
        e.ty = Some(ty);
        // Widen a by-value read. Inout places and callable signatures stay invariant.
        Ok(if hint == Some(Type::Number) { ty.unrefined() } else { ty })
    }
}
impl Signature {
    pub(super) fn imported(f: &Function) -> Self {
        Self {
            acquires: f.acquires,
            native: f.native,
            bound: f.bound,
            generic: f.generic,
            dense: f.dense,
            inout: f.inout.clone(),
            effects: f.effects.clone(),
            symbol: f.name.text.clone(),
            local_index: None,
            params: f.params.iter().map(|p| p.1).collect(),
            result: f.result,
        }
    }
}

mod serve;

pub(super) fn module(
    m: &mut Module,
    imports: HashMap<String, Signature>,
    constants: HashMap<String, constants::Constant>,
    prefix: &str,
    linked: &[Declaration],
    capabilities: Option<&Effects>,
    realm: packages::Realm,
) -> Result<()> {
    if m.has_ui && realm != packages::Realm::Client {
        return Err(error("E0231", Span { start: 0, end: 0 }, "UI requires a client package"));
    }
    let mut constant_records = HashSet::new();
    for constant in constants.values() {
        constants::Constant::collect_types(&constant.value, &mut constant_records)?;
    }
    let mut c = Checker {
        uses_roblox_enum: false,
        constants,
        constant_records,
        remote_uses: Default::default(),
        references: vec![],
        serve_scope: serve::GrantScope::from_module(m)?,
        address_taken: HashSet::new(),
        acquires: false,
        realm,
        bound: None,
        prefix: prefix.to_owned(),
        pending: None,
        dense: false,
        applied: std::mem::take(&mut m.applied),
        enclosing_result: None,
        propagates: false,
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
    let mut host_names: HashSet<_> = m.functions.iter().map(|f| f.name.text.as_str())
        .chain(m.constants.iter().map(|c| c.name.text.as_str())).collect();
    let mut checked_decoder_types = Vec::new();
    for HostDecoder { name, ty, max_entries } in &m.decoders {
        if max_entries.is_some() && !matches!(*ty, Type::Applied(id) if matches!(c.applied[id], Applied::Map(..))) {
            return Err(error("E0240", name.span, "max_entries requires a dictionary decoder"));
        }
        if !host_names.insert(&name.text) {
            return Err(error("E0202", name.span, "duplicate host export"));
        }
        c.check_grant_scope(*ty, name.span)?;
        c.check_host_schema(decoder::HostSchema::Decoder, *ty, name.span, &mut Vec::new(), &mut checked_decoder_types)?;
    }
    for export in &m.materialized_exports {
        if !host_names.insert(&export.name.text) {
            return Err(error("E0202", export.name.span, "duplicate host export"));
        }
    }
    for &(ty, span) in &m.declaration_types { c.check_grant_scope(ty, span)?; }
    for remote in &m.remotes {
        if realm != packages::Realm::Shared {
            return Err(error("E0252", remote.name.span, "declare the remote schema in a shared crate"));
        }
        let records = remote.validate(&c.declarations, &c.applied)?;
        for decl in &mut m.declarations {
            if matches!(decl.id, Type::Nominal(id) if records.contains(&id)) { decl.wire_fields = true; }
        }
    }
    c.validate_shared_types(&m.shared_types)?;
    for &(key, span) in &m.map_keys {
        c.key_paths(key, span)?;
    }
    for constant in &mut m.constants {
        let span = constant.name.span;
        let name = &constant.name.text;
        if c.functions.contains_key(name) || c.constants.contains_key(name)
            || m.aliases.contains_key(name) || m.declarations.iter().any(|d| d.name.text == *name)
        {
            return Err(error("E0202", span, "duplicate constant name"));
        }
        let ty = c.expr(&mut constant.value, &Locals::default(), Some(constant.ty))?;
        matches_type(ty, constant.ty, constant.value.span)?;
        constants::Constant::collect_types(&constant.value, &mut c.constant_records)?;
        c.constants.insert(name.clone(), constant.clone());
    }
    for decoder in &mut m.decoders {
        if let Some(DecoderLimit::Constant(name)) = &decoder.max_entries {
            let constant = c.constants.get(&name.text).ok_or_else(|| {
                error("E0204", name.span, format!("unknown max_entries constant '{}'", name.text))
            })?;
            let (Type::Int | Type::I32 | Type::U32, ExprKind::Int(n)) =
                (constant.ty, &constant.value.kind)
            else {
                return Err(error("E0240", name.span, "max_entries requires an int, i32, or u32 constant"));
            };
            let count = u32::try_from(*n).map_err(|_| {
                error("E0240", name.span, "max_entries constant must be in 0..=4294967295")
            })?;
            decoder.max_entries = Some(DecoderLimit::Count(count));
        }
    }
    for (index, f) in m.functions.iter().enumerate() {
        if c.constants.contains_key(&f.name.text) {
            return Err(error("E0202", f.name.span, "function conflicts with constant name"));
        }
        let mut sig = Signature::imported(f);
        sig.local_index = Some(index);
        sig.symbol = format!("{prefix}{}", f.name.text);
        if c.functions.insert(f.name.text.clone(), sig).is_some() {
            return Err(error("E0202", f.name.span, "duplicate function"));
        }
    }
    for f in &m.functions {
        if f.native_client {
            if let Ok(bound) = native::client::check(
                f,
                &c.applied,
                &c.declarations,
                c.first_local_declaration,
            ) {
                for (id, class) in bound {
                    if let Some(decl) = c.declarations.get_mut(&id) {
                        decl.client_class = Some(class);
                    }
                }
            }
        }
    }
    // Resolve a signature before using its latent authority, including when a
    // forward-declared function is merely copied. References affect ordering
    // and cycle detection. Only invocations and registration charge authority.
    let mut active = vec![false; m.functions.len()];
    let mut complete = vec![false; m.functions.len()];
    for start in 0..m.functions.len() {
        if complete[start] {
            continue;
        }
        let mut stack = vec![start];
        active[start] = true;
        while let Some(&i) = stack.last() {
            let mut function = m.functions[i].clone();
            c.context = EffectContract::default();
            c.authority.clear();
            c.acquires = false;
            c.propagates = false;
            c.dense = false;
            c.enclosing_result = None;
            if let Err(diagnostic) = c.check_function(&mut function) {
                if let Some(next) = c.pending.take() {
                    if !active[next] {
                        active[next] = true;
                        stack.push(next);
                        continue;
                    }
                }
                return Err(diagnostic);
            }
            if function.explicit_authority {
                if let Some(missing) = c.authority.difference(&function.effects.authority).next() {
                    return Err(error(
                        "E0224",
                        function.name.span,
                        format!("declared authority omits '{missing}'"),
                    ));
                }
            }
            function.effects.authority.append(&mut c.authority);
            function.acquires = c.acquires;
            if function.deinit {
                check_deinit_effects(&function.effects.authority, function.acquires, function.name.span)?;
            }
            check_capabilities(
                &function.effects.authority,
                capabilities,
                function.name.span,
            )?;
            let local = function.name.text.clone();
            function.name.text = format!("{prefix}{local}");
            c.functions.insert(local, Signature::imported(&function));
            m.functions[i] = function;
            m.order.push(i);
            complete[i] = true;
            active[i] = false;
            stack.pop();
        }
    }
    c.serve_scope.leave();
    let mut checked_export_types = Vec::new();
    for export in &mut m.materialized_exports {
        let kind = export.mode.keyword();
        let producer = &mut export.producer;
        let symbol = format!("{prefix}{}", producer.text);
        let f = m.functions.iter().find(|f| f.name.text == symbol)
            .ok_or_else(|| error("E0204", producer.span, format!("expected a local {kind} producer function")))?;
        if f.generic || f.native || f.deinit || f.acquires || !f.params.is_empty()
            || !f.effects.invocation.is_empty() || !f.effects.authority.is_empty()
        {
            return Err(error("E0240", producer.span, format!("{kind} producer must be a pure nongeneric source function with no parameters")));
        }
        c.check_grant_scope(f.result, producer.span)?;
        c.check_host_schema(decoder::HostSchema::Materialized, f.result, producer.span, &mut Vec::new(), &mut checked_export_types)?;
        producer.text = symbol;
    }
    let mut served = HashSet::new();
    for binding in &m.serves {
        if !served.insert(&binding.endpoint.text) { return Err(error("E0251", binding.endpoint.span, "duplicate serve binding")); }
        c.check_serve(binding, prefix, capabilities)?;
        if let Some(f) = c.serve_transition(binding)? {
            m.order.push(m.functions.len());
            m.functions.push(f);
        }
    }
    c.bound = None;
    let mut names = HashSet::new();
    m.remote_uses = std::mem::take(&mut c.remote_uses);
    // Tests have ordinary serial entry points and no BindToClose handler.
    c.context.context = Context::Serial;
    let inline_effects: Effects = Effect::ALL
        .into_iter()
        .filter(|e| *e != Effect::Awaits)
        .collect();
    for t in &mut m.tests {
        if !names.insert(&t.name.text) {
            return Err(error("E0202", t.name.span, "duplicate test name"));
        }
        let mut locals = Locals::default();
        c.authority.clear();
        c.acquires = false;
        c.propagates = false;
        c.enclosing_result = None;
        c.context.invocation = inline_effects.clone();
        if let Some(params) = &t.params {
            c.context.invocation.clear();
            for (name, ty) in params {
                c.check_grant_scope(*ty, name.span)?;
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
            return Err(error("E0250", t.name.span, "property requires pure logic without resource acquisition"));
        }
        check_capabilities(&c.authority, capabilities, t.name.span)?;
        c.authority.clear();
    }
    for f in &mut m.functions {
        f.guard_arguments = f.public || c.address_taken.contains(&f.name.text);
    }
    for d in &mut m.declarations {
        if let Type::Nominal(id) = d.id {
            if let Some(checked) = c.declarations.get(&id) {
                d.client_class = checked.client_class;
            }
        }
    }
    m.has_engine |= c.uses_roblox_enum;
    m.has_spatial |= c.uses_roblox_enum;
    m.applied = c.applied;
    Ok(())
}

fn check_capabilities(
    authority: &Effects,
    capabilities: Option<&Effects>,
    span: Span,
) -> Result<()> {
    if let Some(missing) = capabilities.and_then(|caps| authority.difference(caps).next()) {
        return Err(error(
            "E0223",
            span,
            format!("crate lacks capability '{}'", missing.capability_name()),
        ));
    }
    Ok(())
}
