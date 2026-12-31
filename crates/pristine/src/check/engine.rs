use super::*;
use engine::Operation;
#[path = "engine/client.rs"]
mod client;
#[path = "engine/players.rs"]
mod players;
#[path = "engine/spatial.rs"]
mod spatial;
#[path = "engine/world.rs"]
mod world;

use std::ops::ControlFlow;

// Engine operations with a fixed number result. Inference and argument
// checking use the same signatures without evaluating arguments twice.
pub(super) fn number_signature(op: Operation) -> Option<(&'static [Type], &'static [Effect])> {
    use crate::spatial::{Kind, Op::*};
    use Operation::*;
    const VECTOR: Type = Type::Spatial(Kind::Vector);
    match op {
        Spatial(X | Y | Z | Magnitude) => Some((&[VECTOR], &[])),
        Spatial(Dot | Distance) => Some((&[VECTOR, VECTOR], &[])),
        Spatial(HitDistance) => Some((&[Type::Spatial(Kind::Hit)], &[])),
        Clock | ServerTime => Some((&[], &[Effect::Reads])),
        _ => None,
    }
}

fn child_mentions(child: AstChild<'_>, name: &str) -> ControlFlow<()> {
    let hit = match child {
        AstChild::Expr(e) => expr_mentions(e, name),
        AstChild::Block(b) => block_mentions(b, name),
    };
    if hit {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(())
    }
}

fn expr_mentions(e: &Expr, name: &str) -> bool {
    match &e.kind {
        ExprKind::Name(n)
        | ExprKind::MoveField(n)
        | ExprKind::MoveRecord(n)
        | ExprKind::ReleaseRecord(n)
        | ExprKind::ClosePayload(n)
        | ExprKind::ChannelArg(n)
        | ExprKind::Realm(RealmExpr::Spawner(n)) => return n.text == name,
        ExprKind::Inout(place) => return place.root.text == name,
        ExprKind::TransferredToken(a, b) => return a.text == name || b.text == name,
        ExprKind::Call(n, _)
        | ExprKind::Bracket(n, _)
        | ExprKind::Instantiate(n, ..)
        | ExprKind::OwnerMapContains(n, ..)
        | ExprKind::OwnerMapOp(n, ..)
            if n.text == name =>
        {
            return true;
        }
        ExprKind::IfLet(binding, c, yes, no) => {
            return expr_mentions(c, name)
                || (binding.text != name && block_mentions(yes, name))
                || block_mentions(no, name);
        }
        ExprKind::Match(v, arms) => {
            return expr_mentions(v, name)
                || arms.iter().any(|arm| {
                    !arm.bindings.iter().any(|b| b.text == name) && block_mentions(&arm.body, name)
                });
        }
        ExprKind::Transform(param, body) => {
            return param.text != name && expr_mentions(body, name);
        }
        ExprKind::EventHandler(params, body) | ExprKind::Closure(params, body) => {
            return !params.iter().any(|p| p.text == name) && block_mentions(body, name);
        }
        _ => {}
    }
    e.try_for_each_child(|c| child_mentions(c, name)).is_break()
}

fn stmt_binds_name(stmt: &Statement, name: &str) -> bool {
    match stmt {
        Statement::Let(n, _, _)
        | Statement::Var(n, _, _)
        | Statement::OpenScope(n, _, _)
        | Statement::MoveOwner(n, _)
        | Statement::PayloadLet(n, _)
        | Statement::SenderCopy(n, _)
        | Statement::MoveEndpoint(n, _)
        | Statement::DrainOwnerMap(n, _)
        | Statement::FinishQueue(n, _, _) => n.text == name,
        Statement::LetTuple(ns, _) => ns.iter().any(|n| n.text == name),
        Statement::Channel(tx, rx, _, _) => tx.text == name || rx.text == name,
        Statement::UnpackRecord(_, bs, _) => bs.iter().any(|(_, b)| b.text == name),
        _ => false,
    }
}

fn stmt_mentions(stmt: &Statement, name: &str) -> bool {
    match stmt {
        Statement::If(binding, c, yes, no) => {
            return expr_mentions(c, name)
                || (binding.as_ref().is_none_or(|b| b.text != name) && block_mentions(yes, name))
                || block_mentions(no, name);
        }
        Statement::ForArray(n, src, body) | Statement::ForSet(n, src, body, _) => {
            return expr_mentions(src, name) || (n.text != name && block_mentions(body, name));
        }
        Statement::ForMap(k, v, src, body) => {
            return expr_mentions(src, name)
                || (k.text != name && v.text != name && block_mentions(body, name));
        }
        Statement::ForRange(n, lo, hi, body) => {
            return expr_mentions(lo, name)
                || expr_mentions(hi, name)
                || (n.text != name && block_mentions(body, name));
        }
        Statement::ForReceiver(n, src, body) | Statement::ForDrained(n, src, body) => {
            return src.text == name || (n.text != name && block_mentions(body, name));
        }
        Statement::ForOwnerMap(k, v, src, body) => {
            return src.text == name
                || (k.as_ref().is_none_or(|k| k.text != name)
                    && v.text != name
                    && block_mentions(body, name));
        }
        Statement::Assign(p, _)
        | Statement::IndexSet(p, ..)
        | Statement::MapSet(p, ..)
        | Statement::ArraySet(p, ..)
        | Statement::MapRemove(p, ..)
            if p.root.text == name =>
        {
            return true;
        }
        Statement::MoveOwner(_, old)
        | Statement::Own(_, old)
        | Statement::PassOwner(_, old)
        | Statement::Drain(old, _)
        | Statement::SenderCopy(_, old)
        | Statement::MoveEndpoint(_, old)
        | Statement::DrainOwnerMap(_, old)
        | Statement::FinishQueue(_, old, _)
        | Statement::UnpackRecord(_, _, old)
        | Statement::Spawn(old, ..)
        | Statement::Branch(old, ..)
            if old.text == name =>
        {
            return true;
        }
        _ => {}
    }
    stmt.try_for_each_child(|c| child_mentions(c, name))
        .is_break()
}

pub(super) fn block_mentions(b: &Block, name: &str) -> bool {
    for stmt in &b.statements {
        if stmt_mentions(stmt, name) {
            return true;
        }
        if stmt_binds_name(stmt, name) {
            return false;
        }
    }
    b.value.as_deref().is_some_and(|v| expr_mentions(v, name))
}

fn expr_has_exit(e: &Expr, include_loop_exit: bool) -> bool {
    match &e.kind {
        ExprKind::LoopExit(_) => include_loop_exit,
        ExprKind::Return(_) => true,
        ExprKind::Closure(..)
        | ExprKind::EventHandler(..)
        | ExprKind::Transform(..)
        | ExprKind::Realm(RealmExpr::Submit(..) | RealmExpr::Register(..)) => false,
        _ => e
            .try_for_each_child(|c| {
                let hit = match c {
                    AstChild::Expr(x) => expr_has_exit(x, include_loop_exit),
                    AstChild::Block(b) => block_has_exit(b, include_loop_exit),
                };
                if hit {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            })
            .is_break(),
    }
}

fn stmt_has_exit(stmt: &Statement, include_loop_exit: bool) -> bool {
    if matches!(
        stmt,
        Statement::Spawn(..) | Statement::Branch(..) | Statement::Group { .. }
    ) {
        return false;
    }
    let block_loop_exit = include_loop_exit
        && !matches!(
            stmt,
            Statement::ForArray(..)
                | Statement::ForSet(..)
                | Statement::ForMap(..)
                | Statement::ForRange(..)
                | Statement::WhileBounded(..)
                | Statement::ForReceiver(..)
                | Statement::ForDrained(..)
                | Statement::ForOwnerMap(..)
        );
    stmt.try_for_each_child(|c| {
        let hit = match c {
            AstChild::Expr(x) => expr_has_exit(x, include_loop_exit),
            AstChild::Block(b) => block_has_exit(b, block_loop_exit),
        };
        if hit {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .is_break()
}

fn block_has_exit(b: &Block, include_loop_exit: bool) -> bool {
    b.try_for_each_child(|n| {
        let hit = match n {
            AstNode::Stmt(s) => stmt_has_exit(s, include_loop_exit),
            AstNode::Expr(e) => expr_has_exit(e, include_loop_exit),
        };
        if hit {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .is_break()
}

fn stmt_has_loop_exit(stmt: &Statement) -> bool {
    stmt_has_exit(stmt, true)
}

fn is_clone_consume(e: &Expr, owner: &str) -> bool {
    match &e.kind {
        ExprKind::Engine(Operation::Dispose, args) => {
            matches!(args.as_slice(), [Expr { kind: ExprKind::Name(n), .. }] if n.text == owner)
        }
        ExprKind::Engine(Operation::ParentTo, args) => {
            matches!(args.first().map(|arg| &arg.kind), Some(ExprKind::Name(n)) if n.text == owner)
                && args[1..].iter().all(|arg| !expr_mentions(arg, owner))
        }
        _ => false,
    }
}

// An owned clone enters an exhaustive match whose Some arm consumes it exactly
// once via parent_to or Engine.dispose; statements may precede or follow consumption.
pub(super) fn check_clone_arms(arms: &[Arm], span: Span) -> Result<()> {
    const DOUBLE_CONSUME: &str = "clone owner may only be consumed once by disposal or parent_to";
    for arm in arms.iter().filter(|arm| arm.variant.text == "Some") {
        let [owner] = arm.bindings.as_slice() else {
            return Err(error("E0231", span, "bind the clone owner"));
        };
        if owner.text == "_" {
            return Err(error("E0231", span, "bind the clone owner"));
        }
        let mut consumed = false;
        let mut shadowed = false;
        let check_consume = |consumed: &mut bool| -> Result<()> {
            if *consumed {
                return Err(error("E0231", span, DOUBLE_CONSUME));
            }
            *consumed = true;
            Ok(())
        };
        for stmt in &arm.body.statements {
            if shadowed {
                break;
            }
            let is_consume = matches!(
                stmt,
                Statement::Let(_, _, e) | Statement::Var(_, _, e) | Statement::Discard(e)
                    if is_clone_consume(e, &owner.text)
            );
            if is_consume {
                check_consume(&mut consumed)?;
            } else {
                if stmt_mentions(stmt, &owner.text) {
                    return Err(error(
                        "E0231",
                        span,
                        if consumed {
                            DOUBLE_CONSUME
                        } else {
                            "clone owner requires disposal or parent_to before other uses"
                        },
                    ));
                }
                if !consumed && stmt_has_loop_exit(stmt) {
                    return Err(error(
                        "E0231",
                        span,
                        "cannot break or continue before consuming clone owner",
                    ));
                }
            }
            if stmt_binds_name(stmt, &owner.text) {
                if !consumed {
                    return Err(error(
                        "E0231",
                        span,
                        "cannot shadow clone owner before consuming it",
                    ));
                }
                shadowed = true;
            }
        }
        if !shadowed {
            if let Some(val) = arm.body.value.as_deref() {
                if is_clone_consume(val, &owner.text) {
                    check_consume(&mut consumed)?;
                } else if expr_mentions(val, &owner.text) {
                    return Err(error(
                        "E0231",
                        span,
                        if consumed {
                            DOUBLE_CONSUME
                        } else {
                            "clone owner requires disposal or parent_to"
                        },
                    ));
                }
            }
        }
        if !consumed {
            return Err(error(
                "E0231",
                span,
                "clone owner requires disposal or parent_to with a local parent",
            ));
        }
    }
    Ok(())
}

impl Checker {
    pub(super) fn check_scope_owner(&mut self, owner: &mut Expr, locals: &Locals) -> Result<()> {
        let scope_name = match &owner.kind {
            ExprKind::Name(n) if locals.owner_types.get(&n.text) == Some(&OwnerKind::Scope) => {
                Some(n)
            }
            _ => None,
        };
        if let Some(n) = scope_name {
            locals.require_open(n)?;
            owner.ty = Some(Type::Owner(OwnerKind::Scope));
            Ok(())
        } else {
            match self.expr(owner, locals, None)? {
                Type::Realm(RealmType::AppScope | RealmType::Lifetime) => Ok(()),
                actual => matches_type(actual, Type::Realm(RealmType::AppScope), owner.span),
            }
        }
    }

    fn require_server(&self, span: Span, msg: &str) -> Result<()> {
        if self.realm != packages::Realm::Server {
            return Err(error("E0231", span, msg));
        }
        Ok(())
    }

    fn charge_effects(
        &mut self,
        effects: &[Effect],
        context: Context,
        locals: &Locals,
        span: Span,
    ) -> Result<()> {
        let invocation: Effects = effects.iter().copied().collect();
        self.charge(
            &EffectContract {
                authority: invocation.clone(),
                invocation,
                context,
            },
            locals,
            span,
        )
    }

    fn charge_binding(
        &mut self,
        class: &str,
        member: &str,
        access: &str,
        locals: &Locals,
        span: Span,
    ) -> Result<()> {
        let row =
            bindings::lookup(class, member, access).map_err(|why| error("E0231", span, why))?;
        self.charge(
            &row.contract().map_err(|why| error("E0231", span, why))?,
            locals,
            span,
        )
    }

    fn binding_event_contract(
        &mut self,
        row: &bindings::Binding,
        handler: &mut Expr,
        params: Vec<Type>,
        result: Type,
        locals: &Locals,
        span: Span,
    ) -> Result<EffectContract> {
        let mut contract = row.contract().map_err(|why| error("E0231", span, why))?;
        let ctx = row
            .callback
            .as_ref()
            .unwrap()
            .contract()
            .map_err(|why| error("E0231", span, why))?
            .context;
        let target = Callable {
            params,
            result,
            effects: Self::event_callback_contract(ctx),
        };
        contract.authority = contract.invocation.clone();
        contract
            .authority
            .extend(self.handler(handler, &target, locals)?);
        Ok(contract)
    }

    // Get*Signal returns a native event. Charge the accessor and the
    // synchronous connection separately and retain the handler's authority.
    fn charge_signal(
        &mut self,
        receiver: &str,
        member: &str,
        handler: &mut Expr,
        params: Vec<Type>,
        locals: &Locals,
        span: Span,
    ) -> Result<()> {
        self.charge_binding(receiver, member, "call", locals, span)?;
        self.realm_write(span, locals)?;
        let target = Callable {
            params,
            result: Type::Unit,
            effects: Self::event_callback_contract(Context::NoYield),
        };
        let effects = self.handler(handler, &target, locals)?;
        self.authority.extend(effects);
        Ok(())
    }

    fn charge_binding_event(
        &mut self,
        (class, member, access): (&str, &str, &str),
        handler: &mut Expr,
        params: Vec<Type>,
        locals: &Locals,
        span: Span,
    ) -> Result<()> {
        let row =
            bindings::lookup(class, member, access).map_err(|why| error("E0231", span, why))?;
        let contract =
            self.binding_event_contract(row, handler, params, Type::Unit, locals, span)?;
        self.charge(&contract, locals, span)
    }

    fn check_arg(&mut self, arg: &mut Expr, expected: Type, locals: &Locals) -> Result<()> {
        matches_type(self.expr(arg, locals, Some(expected))?, expected, arg.span)
    }

    fn check_handle_class(
        &mut self,
        arg: &mut Expr,
        locals: &Locals,
        pred: impl FnOnce(HandleClass) -> bool,
        code: &'static str,
        msg: &str,
    ) -> Result<HandleClass> {
        match self.expr(arg, locals, None)? {
            Type::Engine(c) if pred(c) => Ok(c),
            _ => Err(error(code, arg.span, msg)),
        }
    }

    fn check_any_instance(&mut self, arg: &mut Expr, locals: &Locals) -> Result<HandleClass> {
        self.check_handle_class(
            arg,
            locals,
            HandleClass::is_instance_like,
            "E0231",
            "expected an Instance or typed Roblox handle",
        )
    }

    pub(super) fn engine(
        &mut self,
        op: Operation,
        args: &mut [Expr],
        locals: &Locals,
        span: Span,
        consuming: bool,
    ) -> Result<Type> {
        use Operation::*;
        if let Some((params, effects)) = number_signature(op) {
            self.arguments(args, params, locals, span)?;
            if !effects.is_empty() {
                self.charge_effects(effects, Context::Frame, locals, span)?;
            }
            return Ok(Type::Number);
        }
        if let Spatial(op) = op {
            return self.spatial(op, args, locals, span);
        }
        if let Provider(method) = op {
            use crate::providers::{Op, Service};
            let (service, parameters, result) = method.signature();
            if service == Service::Input && self.realm != packages::Realm::Client {
                return Err(error(
                    "E0231",
                    span,
                    "Input simulation requires a client crate",
                ));
            }
            if !matches!(service, Service::Clock | Service::Input) {
                self.require_server(span, "service simulation requires a server crate")?;
            }
            self.arguments(args, parameters, locals, span)?;
            let access = match method {
                Op::Writes | Op::Prompts | Op::Associated => Effect::Reads,
                _ => Effect::Writes,
            };
            let mut effects = vec![access];
            match service {
                Service::DataStore => effects.push(Effect::Io("datastore")),
                Service::Marketplace => effects.push(Effect::Io("marketplace")),
                _ => {}
            }
            if method.yields() {
                effects.push(Effect::Yields);
            }
            self.charge_effects(&effects, Context::Serial, locals, span)?;
            return Ok(result);
        }
        if op == Guid {
            self.arguments(args, &[], locals, span)?;
            self.charge_binding("HttpService", "GenerateGUID", "call", locals, span)?;
            return Ok(Type::String);
        }
        if op == GameplaySeed {
            self.arguments(args, &[], locals, span)?;
            self.charge_effects(&[Effect::Io("entropy")], Context::NoYield, locals, span)?;
            return Ok(Type::Int);
        }
        if op == LogCustomEvent {
            let row = bindings::lookup("AnalyticsService", "LogCustomEvent", "call")
                .map_err(|why| error("E0231", span, why))?;
            if self.realm != packages::Realm::Server || row.adapter.as_deref() != Some("analytics")
            {
                return Err(error(
                    "E0231",
                    span,
                    "analytics emission requires a server crate",
                ));
            }
            self.arguments(
                args,
                &[
                    Type::Engine(HandleClass::Player),
                    Type::String,
                    Type::Number,
                ],
                locals,
                span,
            )?;
            self.charge(
                &row.contract().map_err(|why| error("E0231", span, why))?,
                locals,
                span,
            )?;
            return Ok(Type::Unit);
        }
        if let Some(review) = op.player_binding() {
            return self.player_operation(op, review, args, locals, span);
        }
        if let Some(ty) = self.world_or_service(op, args, locals, span)? {
            return Ok(ty);
        }
        if let Some(ty) = self.client_op(op, args, locals, span)? {
            return Ok(ty);
        }
        self.acquires |= op == Clone;
        let (receiver, rest) = args
            .split_first_mut()
            .ok_or_else(|| error("E0205", span, "missing engine receiver"))?;
        let Type::Engine(class) = self.expr(receiver, locals, None)? else {
            return Err(error(
                "E0231",
                receiver.span,
                "expected a nominal engine handle",
            ));
        };
        if op == ParentTo {
            let [parent] = rest else {
                return Err(error(
                    "E0205",
                    span,
                    "parent_to requires an owner and parent",
                ));
            };
            if class != HandleClass::OwnedInstance {
                return Err(error("E0231", span, "parent_to requires an owned clone"));
            }
            if !matches!(&parent.kind, ExprKind::Name(n) if !locals.external_places.contains(&n.text))
                || !matches!(
                    self.expr(parent, locals, None)?,
                    Type::Engine(c) if c.is_ordinary()
                )
            {
                return Err(error(
                    "E0231",
                    parent.span,
                    "bind the ordinary parent handle to a local before cloning",
                ));
            }
            let row = bindings::lookup("Instance", "Parent", "write")
                .map_err(|why| error("E0231", span, why))?;
            row.check_ordinary(self.realm)
                .map_err(|why| error("E0231", span, why))?;
            self.charge(
                &row.contract().map_err(|why| error("E0231", span, why))?,
                locals,
                span,
            )?;
            return Ok(Type::Engine(HandleClass::Instance));
        }
        if op == Dispose {
            if class != HandleClass::OwnedInstance || !rest.is_empty() {
                return Err(error("E0231", span, "dispose requires one owned clone"));
            }
            // The immediately enclosing clone charges reads and writes.
            return Ok(Type::Bool);
        }
        if class == HandleClass::OwnedInstance {
            return Err(error("E0231", span, "consume the clone owner"));
        }
        if class == HandleClass::CameraSubject {
            return Err(error(
                "E0231",
                span,
                "expected a reviewed CameraSubject operation",
            ));
        }
        if class == HandleClass::Model {
            return Err(error(
                "E0231",
                span,
                "expected a reviewed character operation",
            ));
        }
        if class == HandleClass::Player {
            return Err(error("E0231", span, "expected a reviewed Player operation"));
        }
        if op == AsInstance {
            self.arguments(rest, &[], locals, span)?;
            return Ok(Type::Engine(HandleClass::Instance));
        }
        if op == Under {
            let (ancestor, tail) = rest
                .split_first_mut()
                .ok_or_else(|| error("E0205", span, "missing ancestor"))?;
            if !matches!(
                self.expr(ancestor, locals, None)?,
                Type::Engine(c) if c.is_ordinary()
            ) {
                return Err(error(
                    "E0231",
                    ancestor.span,
                    "expected an ordinary ancestor",
                ));
            }
            self.arguments(tail, &[], locals, span)?;
            let lookup_class = if class.is_gui() {
                "Instance"
            } else {
                class.name()
            };
            let row = bindings::lookup(lookup_class, "IsDescendantOf", "call")
                .map_err(|why| error("E0231", span, why))?;
            row.check_ordinary(self.realm)
                .map_err(|why| error("E0231", span, why))?;
            self.charge(
                &row.contract().map_err(|why| error("E0231", span, why))?,
                locals,
                span,
            )?;
            return Ok(Type::Bool);
        }
        let (member, access) = match op {
            WaitForChild => ("WaitForChild", "call"),
            Clone => ("Clone", "call"),
            _ => unreachable!(),
        };
        let lookup_class = if class.is_gui() {
            "Instance"
        } else {
            class.name()
        };
        let row = bindings::lookup(lookup_class, member, access)
            .map_err(|why| error("E0231", span, why))?;
        row.check_ordinary(self.realm)
            .map_err(|why| error("E0231", span, why))?;
        let signature = &row.overloads[0];
        let params = signature
            .arguments
            .iter()
            .map(|t| match t.as_str() {
                "string" => Ok(Type::String),
                "bool" => Ok(Type::Bool),
                "finite_positive_seconds" => Ok(Type::Number),
                _ => Err(error("E0231", span, "unsupported engine argument")),
            })
            .collect::<Result<Vec<_>>>()?;
        self.arguments(rest, &params, locals, span)?;
        self.charge(
            &row.contract().map_err(|why| error("E0231", span, why))?,
            locals,
            span,
        )?;
        if op == WaitForChild
            && literal_number(&rest[1]).is_some_and(|n| !n.is_finite() || n <= 0.0)
        {
            return Err(error(
                "E0231",
                rest[1].span,
                "timeout must be finite and positive",
            ));
        }
        match signature.returns.first().map(String::as_str) {
            None => Ok(Type::Unit),
            Some("string") => Ok(Type::String),
            Some("bool") => Ok(Type::Bool),
            Some("Option<Instance>") => Ok(Applied::intern(
                &mut self.applied,
                Applied::Option(Type::Engine(HandleClass::Instance)),
            )),
            Some("Option<OwnedInstance>") if consuming => Ok(Applied::intern(
                &mut self.applied,
                Applied::Option(Type::Engine(HandleClass::OwnedInstance)),
            )),
            Some("Option<OwnedInstance>") => Err(error(
                "E0231",
                span,
                "match the optional clone and dispose or parent its owner",
            )),
            _ => Err(error("E0231", span, "unsupported engine result")),
        }
    }
}
