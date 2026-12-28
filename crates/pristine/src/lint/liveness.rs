//! L0006 follows direct handles through a single routine. A suspension
//! invalidates every live handle, and guards discharge only the matching value.
use super::*;
use bindings::{api::Access, native::Op as Native};
use engine::Operation as Engine;
use std::collections::{HashMap, HashSet};

pub(super) struct Warning {
    pub binding: Name,
    pub suspension: Span,
    pub guard: String,
}

pub(super) struct Analysis<'m> {
    effects: HashMap<&'m str, &'m Effects>,
    applied: &'m [Applied],
    warnings: Vec<Warning>,
    loop_exits: Vec<LoopExits>,
    deferred: Vec<Flow>,
    rechecking_loop: bool,
}

struct LoopExits {
    breaks: Flow,
    continues: Flow,
    defer_depth: usize,
}

#[derive(Clone, Copy)]
struct Binding {
    // Copies of a handle share its origin. A merge of different values keeps
    // the risk but drops the identity, so a guard cannot clear both aliases.
    origin: Option<usize>,
    suspension: Option<Span>,
    lifetime: bool,
}

#[derive(Clone, Default)]
struct Flow {
    locals: HashMap<String, Binding>,
    exited: bool,
}

impl Flow {
    fn bind(&mut self, name: &Name, source: Option<&Expr>, ty: Option<Type>) {
        if name.text == "_" {
            return;
        }
        // A pattern may not carry a type annotation. Its eventual use site
        // always has one. Include options so extracting a prior handle keeps
        // its suspension history.
        if !matches!(
            ty,
            None | Some(
                Type::Engine(_)
                    | Type::Roblox(_)
                    | Type::Realm(RealmType::Lifetime)
                    | Type::Applied(_)
            )
        ) {
            self.locals.remove(&name.text);
            return;
        }
        let alias = source
            .and_then(direct)
            .and_then(|(n, _)| self.locals.get(&n.text))
            .copied();
        let mut binding = alias.unwrap_or(Binding {
            origin: Some(source.map_or(name.span.start, |e| e.span.start)),
            suspension: None,
            lifetime: false,
        });
        // An extracted Lifetime shares the option's history, but its own
        // type determines whether it can be the receiver of an `own` call.
        if let Some(ty) = ty {
            binding.lifetime = ty == Type::Realm(RealmType::Lifetime);
        }
        self.locals.insert(name.text.clone(), binding);
    }

    // The checker forbids redeclaration in a live scope. Forget only local
    // declarations, preserving assignments and guards on outer bindings.
    fn leave_block(&mut self, body: &Block) {
        use Statement::*;
        for stmt in &body.statements {
            match stmt {
                Let(n, ..) | Var(n, ..) | PayloadLet(n, _) => {
                    self.locals.remove(&n.text);
                }
                LetTuple(names, _)
                | Group {
                    bindings: names, ..
                } => {
                    for n in names {
                        self.locals.remove(&n.text);
                    }
                }
                _ => {}
            }
        }
    }

    fn ended() -> Self {
        Self {
            exited: true,
            ..Self::default()
        }
    }

    fn suspend(&mut self, span: Span) {
        for value in self.locals.values_mut() {
            value.suspension = Some(span);
        }
    }

    fn guard(&mut self, expr: &Expr) {
        let Some((name, _)) = direct(expr) else {
            return;
        };
        let Some(checked) = self.locals.get_mut(name.text.as_str()) else {
            return;
        };
        checked.suspension = None;
        if let Some(origin) = checked.origin {
            for other in self.locals.values_mut() {
                if other.origin == Some(origin) {
                    other.suspension = None;
                }
            }
        }
    }

    fn merge(&mut self, other: Self) {
        if other.exited {
            return;
        }
        if self.exited {
            *self = other;
            return;
        }
        self.locals.retain(|name, value| {
            let Some(rhs) = other.locals.get(name) else {
                return false;
            };
            value.suspension = value.suspension.or(rhs.suspension);
            if value.origin != rhs.origin {
                value.origin = None;
            }
            true
        });
    }
}

fn direct(expr: &Expr) -> Option<(&Name, Type)> {
    match &expr.kind {
        ExprKind::Name(n) => Some((n, expr.ty?)),
        ExprKind::Inout(p) if p.fields.is_empty() => Some((&p.root, expr.ty?)),
        ExprKind::ExtractOption(value) => direct(value),
        ExprKind::Variant(n, args) if n.text == "Some" => args.first().and_then(direct),
        ExprKind::Engine(
            Engine::AsInstance
            | Engine::Narrow(_)
            | Engine::PartSubject
            | Engine::HumanoidSubject
            | Engine::Native(Native::FromHandle | Native::Cast(_)),
            args,
        ) => args.first().and_then(direct),
        _ => None,
    }
}

fn invocation(effects: &Effects) -> (bool, bool) {
    let suspends = effects.contains(&Effect::Yields) || effects.contains(&Effect::Awaits);
    // These player-facing actions can be declared without 'writes'. Don't
    // mistake other I/O such as a profile lookup for a write to the player.
    let writes = effects.iter().any(|e| {
        matches!(
            e,
            Effect::Writes | Effect::Io("analytics" | "remotes" | "marketplace")
        )
    });
    (suspends, writes)
}

fn parent_receiver(e: &Expr) -> Option<&Expr> {
    let ExprKind::Engine(Engine::Native(Native::Access(slot, Access::Read)), args) = &e.kind else {
        return None;
    };
    if slot.owner() == "Instance" && slot.member().name == "Parent" {
        args.first()
    } else {
        None
    }
}

fn engine_effects(op: Engine, result: Option<Type>) -> (bool, bool) {
    use engine::Operation::*;
    if let Native(native) = op {
        use bindings::native::Op;
        return match native {
            Op::SignalWait => (true, false),
            Op::NewIn(_) | Op::CloneIn => (false, true),
            Op::Access(slot, access) => {
                let member = slot.member();
                // Native calls conservatively charge writes even for queries.
                // Limit this advisory check to assignments and commands.
                let writes = match access {
                    Access::Read => false,
                    Access::Call => matches!(
                        result,
                        Some(Type::Unit | Type::Owner(OwnerKind::Connection))
                    ),
                    Access::Write | Access::Connect | Access::Install => true,
                };
                (member.yields(), writes)
            }
            _ => (false, false),
        };
    }
    let suspends = match op {
        Provider(p) => {
            use providers::Op::*;
            matches!(
                p,
                Simulate | Loading | Connect | Despawn | Leave | Respawn | Deliver
            )
        }
        WaitForChild | HttpGet | HttpPost | MessagingPublish | MessagingSubscribe
        | DatastoreGet | DatastoreGetFresh | DatastoreSet | DatastoreRemove | DatastoreUpdate
        | DatastoreUpdateUser | OrderedBest | OrderedTop | UserOwnsGamePass => true,
        _ => false,
    };
    let writes = op.is_subscription()
        || matches!(
            op,
            Lifetime
                | Kick
                | LogCustomEvent
                | PromptGamePassPurchase
                | PromptProductPurchase
                | ParentTo
                | Create
                | Destroy
                | SetAttrString
                | SetAttrNumber
                | SetAttrBool
                | ClearAttr
                | AddTag
                | RemoveTag
                | TweenNumber
                | TweenColor
                | TweenVector3
                | TweenCFrame
                | TweenUDim2
                | PlaySound
                | StopSound
                | EmitParticles
                | TakeDamage
                | MoveTo
                | ApplyImpulse
                | SetCameraSubject
                | FollowCameraSubject
                | Spatial(spatial::Op::PivotTo)
        );
    (suspends, writes)
}

fn suggested_guard(name: &str, ty: Type) -> Option<String> {
    match ty {
        Type::Realm(RealmType::Lifetime) => Some(format!("Engine.alive({name})")),
        Type::Engine(HandleClass::Player) => Some(format!("Engine.connected({name})")),
        // Client cameras are excluded from the runtime's generic Instance
        // predicate. A CameraSubject cannot be passed to inDataModel either.
        Type::Engine(HandleClass::Camera) => {
            Some("a fresh camera from Engine.currentCamera()".into())
        }
        Type::Engine(HandleClass::CameraSubject) => {
            Some("a fresh camera subject from the current camera or a live target".into())
        }
        Type::Engine(c) if c.is_instance_like() => Some(format!("Engine.inDataModel({name})")),
        Type::Roblox(class)
            if class.class().is_some_and(|c| !c.service())
                && class.name() != "DataModel"
                && class.is_a(bindings::native::NativeType::named("Instance")?) =>
        {
            Some(format!("{name}.IsDescendantOf(Roblox.game())"))
        }
        _ => None,
    }
}

impl<'m> Analysis<'m> {
    fn shape(&self, expr: &Expr) -> Option<&'m Applied> {
        let Type::Applied(id) = expr.ty? else {
            return None;
        };
        self.applied.get(id)
    }

    pub(super) fn new(module: &'m Module) -> Self {
        let effects = module
            .functions
            .iter()
            .chain(module.templates.iter().map(|(_, f)| f))
            .map(|f| (f.name.text.as_str(), &f.effects.invocation))
            .collect();
        Self {
            effects,
            applied: &module.applied,
            warnings: Vec::new(),
            loop_exits: Vec::new(),
            deferred: Vec::new(),
            rechecking_loop: false,
        }
    }

    pub(super) fn check(&mut self, params: &[(Name, Type)], body: &Block) -> Vec<Warning> {
        let mut flow = Flow::default();
        for (name, ty) in params {
            flow.bind(name, None, Some(*ty));
        }
        self.block(body, &mut flow);
        // A write may be reached on both the first and a later iteration.
        let mut seen = HashSet::new();
        self.warnings.retain(|w| seen.insert(w.binding.span.start));
        std::mem::take(&mut self.warnings)
    }

    fn write(&mut self, flow: &Flow, name: &Name, ty: Type) {
        let Some(suspension) = flow
            .locals
            .get(name.text.as_str())
            .and_then(|v| v.suspension)
        else {
            return;
        };
        if let Some(guard) = suggested_guard(&name.text, ty) {
            self.warnings.push(Warning {
                binding: name.clone(),
                suspension,
                guard,
            });
        }
    }

    fn block(&mut self, body: &Block, flow: &mut Flow) {
        let mut deferred = Vec::new();
        for statement in &body.statements {
            if flow.exited {
                break;
            }
            if let Statement::Defer(_, cleanup, _) = statement {
                // Capture names at registration, but use their liveness at
                // exit. A later declaration may reuse a cleanup-local name.
                let visible = flow.locals.keys().cloned().collect::<HashSet<_>>();
                deferred.push((cleanup, visible));
                self.deferred.push(Flow::ended());
            } else {
                self.statement(statement, flow);
            }
        }
        if let Some(value) = &body.value {
            self.expr(value, flow);
        }
        // A suspension after registration runs before deferred writes. Check
        // cleanup in reverse order without exporting its guards to the caller.
        if !deferred.is_empty() {
            let mut exit = flow.clone();
            for (cleanup, visible) in deferred.into_iter().rev() {
                exit.merge(self.deferred.pop().unwrap());
                if !exit.exited {
                    exit.locals.retain(|name, _| visible.contains(name));
                    self.block(cleanup, &mut exit);
                }
            }
        }
        flow.leave_block(body);
    }

    // A return in an event handler or task cannot trigger outer defers.
    fn nested_body(&mut self, body: &Block, mut flow: Flow) {
        let loops = std::mem::take(&mut self.loop_exits);
        let deferred = std::mem::take(&mut self.deferred);
        self.block(body, &mut flow);
        self.deferred = deferred;
        self.loop_exits = loops;
    }

    fn iteration(&mut self, mut iteration: Flow, body: &Block) -> (Flow, Flow) {
        self.loop_exits.push(LoopExits {
            breaks: Flow::ended(),
            continues: Flow::ended(),
            defer_depth: self.deferred.len(),
        });
        self.block(body, &mut iteration);
        let exits = self.loop_exits.pop().unwrap();
        iteration.merge(exits.continues);
        (iteration, exits.breaks)
    }

    fn loop_body(
        &mut self,
        flow: &mut Flow,
        entry: Flow,
        body: &Block,
        condition: Option<&Expr>,
        may_repeat: bool,
    ) {
        let (mut tail, mut breaks) = self.iteration(entry.clone(), body);
        // Only outer bindings survive the back edge. Reapply the while
        // guard and reset loop variables before looking for newly stale uses.
        // Suppress recursive replay to bound the cost of nested loops.
        if may_repeat
            && !self.rechecking_loop
            && !tail.exited
            && flow.locals.keys().any(|name| {
                entry
                    .locals
                    .get(name)
                    .is_some_and(|b| b.suspension.is_none())
                    && tail
                        .locals
                        .get(name)
                        .is_some_and(|b| b.suspension.is_some())
            })
        {
            let mut next = entry;
            for name in flow.locals.keys() {
                if let Some(binding) = tail.locals.get(name) {
                    next.locals.insert(name.clone(), *binding);
                }
            }
            self.rechecking_loop = true;
            if let Some(cond) = condition {
                let (yes, no) = self.condition(cond, next);
                next = yes;
                flow.merge(no);
            }
            let (after, stopped) = self.iteration(next, body);
            self.rechecking_loop = false;
            tail.merge(after);
            breaks.merge(stopped);
        }
        flow.merge(tail);
        flow.merge(breaks);
    }

    fn statement(&mut self, stmt: &Statement, flow: &mut Flow) {
        use Statement::*;
        match stmt {
            Let(name, _, e) | Var(name, _, e) | PayloadLet(name, e) => {
                self.expr(e, flow);
                flow.bind(name, Some(e), e.ty);
            }
            Assign(place, value) if place.fields.is_empty() => {
                self.expr(value, flow);
                flow.bind(&place.root, Some(value), value.ty);
            }
            LetTuple(names, e) => {
                self.expr(e, flow);
                for (i, name) in names.iter().enumerate() {
                    let value = match &e.kind {
                        ExprKind::Tuple(items) => items.get(i),
                        _ => None,
                    };
                    let ty = match self.shape(e) {
                        Some(Applied::Tuple(items)) => items.get(i).copied(),
                        _ => value.and_then(|v| v.ty),
                    };
                    flow.bind(name, value, ty);
                }
            }
            OpenScope(name, ..) | MoveOwner(name, _) => {
                stmt.for_each_child(|child| self.child(child, flow));
                flow.locals.remove(&name.text);
            }
            Own(owner, _) if flow.locals.get(&owner.text).is_some_and(|b| b.lifetime) => {
                self.write(flow, owner, Type::Realm(RealmType::Lifetime));
            }
            PassOwner(op, _) if op.text != "dispose" => {
                if self
                    .effects
                    .get(op.text.as_str())
                    .is_some_and(|effects| invocation(effects).0)
                {
                    flow.suspend(op.span);
                }
            }
            Assert(cond) => *flow = self.condition(cond, std::mem::take(flow)).0,
            If(bind, cond, yes, no) => self.branch(flow, bind.as_ref(), cond, yes, no),
            Drain(owner, _) => flow.suspend(owner.span),
            Spawn(_, body, _) | Branch(_, body, _) => self.nested_body(body, flow.clone()),
            Group {
                arms,
                bindings,
                types,
                ..
            } => {
                for (body, _) in arms {
                    self.nested_body(body, flow.clone());
                }
                if let Some((body, _)) = arms.first() {
                    flow.suspend(body.span);
                }
                for (name, ty) in bindings.iter().zip(types) {
                    flow.bind(name, None, Some(*ty));
                }
            }
            WhileBounded(cond, bound, body) => {
                self.expr(bound, flow);
                let (yes, no) = self.condition(cond, flow.clone());
                flow.merge(no);
                let may_repeat = !matches!(bound.kind, ExprKind::Int(n) if n <= 1);
                self.loop_body(flow, yes, body, Some(cond), may_repeat);
            }
            ForArray(..) | ForSet(..) | ForMap(..) | ForRange(..) | ForDrained(..)
            | ForOwnerMap(..) | ForReceiver(..) => {
                if let ForReceiver(_, receiver, _) = stmt {
                    flow.suspend(receiver.span);
                }
                stmt.for_each_child(|child| match child {
                    AstChild::Expr(e) => self.expr(e, flow),
                    AstChild::Block(body) => {
                        let mut iteration = flow.clone();
                        match stmt {
                            ForArray(n, source, ..) | ForSet(n, source, ..) => {
                                if let Some(Applied::Array(item) | Applied::Set(item)) =
                                    self.shape(source)
                                {
                                    iteration.bind(n, None, Some(*item));
                                }
                            }
                            ForReceiver(n, ..) | ForDrained(n, ..) => iteration.bind(n, None, None),
                            ForMap(k, v, source, ..) => {
                                if let Some(Applied::Map(key, value)) = self.shape(source) {
                                    iteration.bind(k, None, Some(*key));
                                    iteration.bind(v, None, Some(*value));
                                }
                            }
                            _ => {}
                        }
                        let may_repeat = match stmt {
                            ForRange(_, start, end, _) => !matches!((&start.kind, &end.kind),
                                (ExprKind::Int(a), ExprKind::Int(b)) if b.saturating_sub(*a) <= 1),
                            ForArray(_, source, _) => {
                                !matches!(&source.kind, ExprKind::Array(xs) if xs.len() <= 1)
                            }
                            _ => true,
                        };
                        self.loop_body(flow, iteration, body, None, may_repeat);
                    }
                });
            }
            _ => stmt.for_each_child(|child| self.child(child, flow)),
        }
    }

    fn child(&mut self, child: AstChild<'_>, flow: &mut Flow) {
        match child {
            AstChild::Expr(e) => self.expr(e, flow),
            AstChild::Block(b) => self.block(b, flow),
        }
    }

    fn branch(
        &mut self,
        flow: &mut Flow,
        bind: Option<&Name>,
        cond: &Expr,
        yes: &Block,
        no: &Block,
    ) {
        let (mut pass, mut fail) = if let Some(name) = bind {
            self.expr(cond, flow);
            let mut pass = flow.clone();
            pass.bind(name, Some(cond), cond.ty);
            if let ExprKind::ExtractOption(value) = &cond.kind {
                if let Some(receiver) = parent_receiver(value) {
                    pass.guard(receiver);
                }
            }
            (pass, std::mem::take(flow))
        } else {
            self.condition(cond, std::mem::take(flow))
        };
        self.block(yes, &mut pass);
        if let Some(name) = bind {
            pass.locals.remove(&name.text);
        }
        self.block(no, &mut fail);
        pass.merge(fail);
        *flow = pass;
    }

    // Keep distinct facts for true and false paths. A check on one side of
    // || is not sufficient on the other, and a return path cannot rejoin.
    fn condition(&mut self, e: &Expr, mut flow: Flow) -> (Flow, Flow) {
        use ExprKind::*;
        if let Bin(op @ (Op::Eq | Op::Ne), a, b) = &e.kind {
            for (check, literal) in [(a, b), (b, a)] {
                if let Bool(value) = literal.kind {
                    let (yes, no) = self.condition(check, flow);
                    return if value == matches!(op, Op::Eq) {
                        (yes, no)
                    } else {
                        (no, yes)
                    };
                }
                if matches!(&literal.kind, Variant(n, _) if n.text == "None") {
                    if let Some(receiver) = parent_receiver(check) {
                        self.expr(check, &mut flow);
                        let absent = flow.clone();
                        flow.guard(receiver);
                        return if matches!(op, Op::Ne) {
                            (flow, absent)
                        } else {
                            (absent, flow)
                        };
                    }
                }
            }
        }
        match &e.kind {
            Bool(true) => (flow, Flow::ended()),
            Bool(false) => (Flow::ended(), flow),
            Not(cond) => {
                let (yes, no) = self.condition(cond, flow);
                (no, yes)
            }
            Bin(Op::And, a, b) => {
                let (pass, mut fail) = self.condition(a, flow);
                let (yes, no) = self.condition(b, pass);
                fail.merge(no);
                (yes, fail)
            }
            Bin(Op::Or, a, b) => {
                let (mut pass, fail) = self.condition(a, flow);
                let (yes, no) = self.condition(b, fail);
                pass.merge(yes);
                (pass, no)
            }
            _ => {
                self.expr(e, &mut flow);
                let fail = flow.clone();
                if let Engine(op, args) = &e.kind {
                    use engine::Operation::*;
                    let checked = match op {
                        Alive | Connected | UnderPlayers | InDataModel | Under => 1,
                        CurrentCharacter => 2,
                        Native(bindings::native::Op::Access(slot, Access::Call))
                            if slot.owner() == "Instance"
                                && slot.member().name == "IsDescendantOf" =>
                        {
                            1
                        }
                        _ => 0,
                    };
                    for arg in args.iter().take(checked) {
                        flow.guard(arg);
                    }
                }
                (flow, fail)
            }
        }
    }

    fn expression(&mut self, e: &Expr, flow: &mut Flow) {
        use ExprKind::*;
        match &e.kind {
            If(cond, yes, no) => return self.branch(flow, None, cond, yes, no),
            IfLet(n, cond, yes, no) => return self.branch(flow, Some(n), cond, yes, no),
            Bin(Op::And | Op::Or, ..) => {
                let (mut yes, no) = self.condition(e, std::mem::take(flow));
                yes.merge(no);
                *flow = yes;
                return;
            }
            Default(a, b) => {
                self.expr(a, flow);
                let mut fallback = flow.clone();
                self.expr(b, &mut fallback);
                flow.merge(fallback);
                return;
            }
            Match(subject, arms) => {
                self.expr(subject, flow);
                let mut exits = Flow::ended();
                for arm in arms {
                    let mut path = flow.clone();
                    let (source, ty) = match (self.shape(subject), arm.variant.text.as_str()) {
                        (Some(Applied::Option(t)), "Some") => {
                            if let Some(receiver) = parent_receiver(subject) {
                                path.guard(receiver);
                            }
                            (Some(subject.as_ref()), Some(*t))
                        }
                        (Some(Applied::Result(t, _)), "Ok")
                        | (Some(Applied::Result(_, t)), "Err")
                        | (Some(Applied::Outcome(t)), "Done") => (None, Some(*t)),
                        _ => (None, None),
                    };
                    for name in &arm.bindings {
                        path.bind(name, source, ty);
                    }
                    self.block(&arm.body, &mut path);
                    for name in &arm.bindings {
                        path.locals.remove(&name.text);
                    }
                    exits.merge(path);
                }
                *flow = exits;
                return;
            }
            Closure(names, body) | EventHandler(names, body) => {
                let mut local = flow.clone();
                for (i, name) in names.iter().enumerate() {
                    let ty = match self.shape(e) {
                        Some(Applied::Callable(c)) => c.params.get(i).copied(),
                        _ => None,
                    };
                    local.bind(name, None, ty);
                }
                return self.nested_body(body, local);
            }
            Realm(RealmExpr::Submit(owner, body, ..)) => {
                self.expr(owner, flow);
                return self.nested_body(body, flow.clone());
            }
            Realm(RealmExpr::Register(body)) => return self.nested_body(body, flow.clone()),
            LoopExit(stop) => {
                if let Some(exits) = self.loop_exits.last_mut() {
                    for exit in &mut self.deferred[exits.defer_depth..] {
                        exit.merge(flow.clone());
                    }
                    let dest = if *stop {
                        &mut exits.breaks
                    } else {
                        &mut exits.continues
                    };
                    dest.merge(std::mem::replace(flow, Flow::ended()));
                }
                return;
            }
            _ => {}
        }
        // Evaluate arguments before charging the call. A yielding argument can
        // invalidate a previously evaluated receiver on the very same line.
        e.for_each_child(|child| self.child(child, flow));
        if flow.exited {
            return;
        }
        let ((suspends, writes), args) = match &e.kind {
            Return(_) => {
                for exit in &mut self.deferred {
                    exit.merge(flow.clone());
                }
                flow.exited = true;
                return;
            }
            Sleep(_)
            | Realm(RealmExpr::Await(_))
            | ChannelOp(_, channels::Op::Receive, _)
            | Parallel(..) => return flow.suspend(e.span),
            RobloxPropertyWrite(base, ..) => {
                if let Some((n, ty)) = direct(base) {
                    self.write(flow, n, ty);
                }
                return;
            }
            Engine(op, args) => (engine_effects(*op, e.ty), args),
            RemoteEvent(_, _, remote::Op::SendTo, args) => ((false, true), args),
            Call(n, args) | Bracket(n, args) | Instantiate(n, _, _, args) => {
                let Some(effects) = self.effects.get(n.text.as_str()) else {
                    return;
                };
                (invocation(effects), args)
            }
            Invoke(base, args) => {
                let Some(Type::Applied(id)) = base.ty else {
                    return;
                };
                let Applied::Callable(c) = &self.applied[id] else {
                    return;
                };
                (invocation(&c.effects.invocation), args)
            }
            _ => return,
        };
        if writes {
            let mut seen = HashSet::new();
            for arg in args {
                if let Some((n, ty)) = direct(arg) {
                    if seen.insert(n.text.as_str()) {
                        self.write(flow, n, ty);
                    }
                }
            }
        }
        if suspends {
            flow.suspend(e.span);
        }
    }

    fn expr(&mut self, expr: &Expr, flow: &mut Flow) {
        if flow.exited {
            return;
        }
        with_stack(|| self.expression(expr, flow));
    }
}
