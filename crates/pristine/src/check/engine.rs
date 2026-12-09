use super::*;
use engine::Operation;
#[path = "engine/spatial.rs"]
mod spatial;
#[path = "engine/players.rs"]
mod players;
#[path = "engine/world.rs"]
mod world;
#[path = "engine/client.rs"]
mod client;

fn expr_mentions(e: &Expr, name: &str) -> bool {
    match &e.kind {
        ExprKind::Name(n) => n.text == name,
        ExprKind::Not(a)
        | ExprKind::Neg(a)
        | ExprKind::BitNot(a)
        | ExprKind::Field(a, _)
        | ExprKind::NumericUnary(_, a)
        | ExprKind::ExtractOption(a)
        | ExprKind::OptionBlock(a)
        | ExprKind::JsonEncode(a)
        | ExprKind::JsonDecode(_, _, a)
        | ExprKind::Sleep(a)
        | ExprKind::Atom(_, a)
        | ExprKind::CheckedPayload(a)
        | ExprKind::Rebind(a)
        | ExprKind::ConstructionBound(_, _, a)
        | ExprKind::RobloxPropertyRead(a, _, _)
        | ExprKind::Try(a)
        | ExprKind::RemoteSend(_, _, a) => expr_mentions(a, name),
        ExprKind::Bin(_, a, b)
        | ExprKind::Default(a, b)
        | ExprKind::MapGet(a, b, _)
        | ExprKind::MapOptionGet(a, b, _)
        | ExprKind::MapContains(a, b, _)
        | ExprKind::RobloxPropertyWrite(a, _, _, b)
        | ExprKind::ArrayGet(a, b) => expr_mentions(a, name) || expr_mentions(b, name),
        ExprKind::Call(callee, args) | ExprKind::Bracket(callee, args) => {
            callee.text == name || args.iter().any(|a| expr_mentions(a, name))
        }
        ExprKind::Instantiate(callee, _, _, args) => {
            callee.text == name || args.iter().any(|a| expr_mentions(a, name))
        }
        ExprKind::Invoke(base, args) | ExprKind::Method(base, _, args) => {
            expr_mentions(base, name) || args.iter().any(|a| expr_mentions(a, name))
        }
        ExprKind::ArrayRepeat(a, b) => expr_mentions(a, name) || expr_mentions(b, name),
        ExprKind::Array(xs)
        | ExprKind::Tuple(xs)
        | ExprKind::Variant(_, xs)
        | ExprKind::Primitive(_, xs)
        | ExprKind::MathOp(_, xs)
        | ExprKind::StringOp(_, xs)
        | ExprKind::Engine(_, xs)
        | ExprKind::Parallel(_, xs)
        | ExprKind::Signal(_, _, _, xs)
        | ExprKind::ChannelOp(_, _, xs)
        | ExprKind::RemoteEvent(_, _, _, xs) => xs.iter().any(|x| expr_mentions(x, name)),
        ExprKind::OwnerMapOp(n, _, key, _, val, extra) => {
            n.text == name
                || expr_mentions(key, name)
                || val.as_deref().is_some_and(|v| expr_mentions(v, name))
                || extra.as_deref().is_some_and(|v| expr_mentions(v, name))
        }
        ExprKind::Construct(_, _, fields, base) => {
            fields.iter().any(|(_, v)| expr_mentions(v, name))
                || base.as_deref().is_some_and(|b| expr_mentions(b, name))
        }
        ExprKind::Inout(place) => place.root.text == name,
        ExprKind::Block(b) => block_mentions(b, name),
        ExprKind::If(c, yes, no) => {
            expr_mentions(c, name) || block_mentions(yes, name) || block_mentions(no, name)
        }
        ExprKind::IfLet(binding, c, yes, no) => {
            expr_mentions(c, name)
                || (binding.text != name && block_mentions(yes, name))
                || block_mentions(no, name)
        }
        ExprKind::Match(v, arms) => {
            expr_mentions(v, name)
                || arms.iter().any(|arm| {
                    !arm.bindings.iter().any(|b| b.text == name)
                        && block_mentions(&arm.body, name)
                })
        }
        ExprKind::Transform(param, body) => param.text != name && expr_mentions(body, name),
        ExprKind::EventHandler(params, body) | ExprKind::Closure(params, body) => {
            !params.iter().any(|p| p.text == name) && block_mentions(body, name)
        }
        ExprKind::ProfileScope(label, body) => expr_mentions(label, name) || expr_mentions(body, name),
        ExprKind::Realm(re) => match re {
            RealmExpr::Spawner(n) => n.text == name,
            RealmExpr::Submit(owner, body, _, _) => {
                expr_mentions(owner, name) || block_mentions(body, name)
            }
            RealmExpr::Register(body) => block_mentions(body, name),
            RealmExpr::Await(a) | RealmExpr::Dispose(a) => expr_mentions(a, name),
        },
        ExprKind::OwnerMapContains(n, key, _) => n.text == name || expr_mentions(key, name),
        ExprKind::MoveField(n)
        | ExprKind::MoveRecord(n)
        | ExprKind::ReleaseRecord(n)
        | ExprKind::ClosePayload(n)
        | ExprKind::ChannelArg(n) => n.text == name,
        ExprKind::TransferredToken(a, b) => a.text == name || b.text == name,
        ExprKind::PackRecord(_, fields) => fields.iter().any(|(_, v)| expr_mentions(v, name)),
        ExprKind::Return(Some(a)) => expr_mentions(a, name),
        ExprKind::Return(None)
        | ExprKind::Int(_)
        | ExprKind::Number(_)
        | ExprKind::Bool(_)
        | ExprKind::String(_)
        | ExprKind::Unit
        | ExprKind::UiBuilder
        | ExprKind::EmptyMap
        | ExprKind::EmptySet
        | ExprKind::OwnerMapNew
        | ExprKind::LoopExit(_)
        | ExprKind::FunctionValue(_)
        | ExprKind::RobloxEnum(..)
        | ExprKind::Scene(_)
        | ExprKind::Asset(..)
        | ExprKind::InoutTransform(_) => false,
    }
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
        Statement::Let(_, _, e)
        | Statement::Var(_, _, e)
        | Statement::LetTuple(_, e)
        | Statement::Discard(e)
        | Statement::Assert(e)
        | Statement::PayloadLet(_, e) => expr_mentions(e, name),
        Statement::Assign(p, e) => p.root.text == name || expr_mentions(e, name),
        Statement::IndexSet(p, k, v)
        | Statement::MapSet(p, k, v, _)
        | Statement::ArraySet(p, k, v) => {
            p.root.text == name || expr_mentions(k, name) || expr_mentions(v, name)
        }
        Statement::MapRemove(p, k, _) => p.root.text == name || expr_mentions(k, name),
        Statement::If(binding, c, yes, no) => {
            expr_mentions(c, name)
                || (binding.as_ref().is_none_or(|b| b.text != name) && block_mentions(yes, name))
                || block_mentions(no, name)
        }
        Statement::ForArray(n, src, body) | Statement::ForSet(n, src, body, _) => {
            expr_mentions(src, name) || (n.text != name && block_mentions(body, name))
        }
        Statement::ForMap(k, v, src, body) => {
            expr_mentions(src, name)
                || (k.text != name && v.text != name && block_mentions(body, name))
        }
        Statement::ForRange(n, lo, hi, body) => {
            expr_mentions(lo, name)
                || expr_mentions(hi, name)
                || (n.text != name && block_mentions(body, name))
        }
        Statement::WhileBounded(cond, bound, body) => {
            expr_mentions(cond, name) || expr_mentions(bound, name) || block_mentions(body, name)
        }
        Statement::ForReceiver(n, src, body) | Statement::ForDrained(n, src, body) => {
            src.text == name || (n.text != name && block_mentions(body, name))
        }
        Statement::ForOwnerMap(k, v, src, body) => {
            src.text == name
                || (k.as_ref().is_none_or(|k| k.text != name)
                    && v.text != name
                    && block_mentions(body, name))
        }
        Statement::Defer(_, body, _) => block_mentions(body, name),
        Statement::OpenScope(_, _, cleanup) => cleanup
            .as_ref()
            .is_some_and(|(_, args)| args.iter().any(|a| expr_mentions(a, name))),
        Statement::MoveOwner(_, old)
        | Statement::Own(_, old)
        | Statement::PassOwner(_, old)
        | Statement::Drain(old, _)
        | Statement::SenderCopy(_, old)
        | Statement::MoveEndpoint(_, old)
        | Statement::DrainOwnerMap(_, old)
        | Statement::FinishQueue(_, old, _)
        | Statement::UnpackRecord(_, _, old) => old.text == name,
        Statement::Spawn(owner, body, _) | Statement::Branch(owner, body, _) => {
            owner.text == name || block_mentions(body, name)
        }
        Statement::Group { arms, .. } => arms.iter().any(|(body, _)| block_mentions(body, name)),
        Statement::Channel(..) => false,
    }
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
    use ExprKind::*;
    match &e.kind {
        LoopExit(_) => include_loop_exit,
        Return(_) => true,
        Closure(..) | EventHandler(..) | Transform(..) => false,
        Block(b) => block_has_exit(b, include_loop_exit),
        If(c, yes, no) | IfLet(_, c, yes, no) => {
            expr_has_exit(c, include_loop_exit)
                || block_has_exit(yes, include_loop_exit)
                || block_has_exit(no, include_loop_exit)
        }
        Match(v, arms) => {
            expr_has_exit(v, include_loop_exit)
                || arms.iter().any(|a| block_has_exit(&a.body, include_loop_exit))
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
        | Rebind(x)
        | Atom(_, x)
        | Sleep(x)
        | JsonEncode(x)
        | JsonDecode(_, _, x)
        | RobloxPropertyRead(x, ..)
        | RemoteSend(_, _, x)
        | OptionBlock(x) => expr_has_exit(x, include_loop_exit),
        Bin(_, a, b)
        | ArrayRepeat(a, b)
        | MapGet(a, b, _)
        | MapOptionGet(a, b, _)
        | MapContains(a, b, _)
        | ArrayGet(a, b)
        | Default(a, b)
        | RobloxPropertyWrite(a, _, _, b)
        | ProfileScope(a, b) => {
            expr_has_exit(a, include_loop_exit) || expr_has_exit(b, include_loop_exit)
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
        | Signal(_, _, _, xs) => xs.iter().any(|x| expr_has_exit(x, include_loop_exit)),
        Method(base, _, args) | Invoke(base, args) => {
            expr_has_exit(base, include_loop_exit)
                || args.iter().any(|x| expr_has_exit(x, include_loop_exit))
        }
        Construct(_, _, fields, base) => {
            fields.iter().any(|(_, v)| expr_has_exit(v, include_loop_exit))
                || base.as_deref().is_some_and(|b| expr_has_exit(b, include_loop_exit))
        }
        PackRecord(_, fields) => fields.iter().any(|(_, v)| expr_has_exit(v, include_loop_exit)),
        OwnerMapContains(_, k, _) => expr_has_exit(k, include_loop_exit),
        OwnerMapOp(_, _, k, _, input, limit) => {
            expr_has_exit(k, include_loop_exit)
                || input.as_deref().is_some_and(|v| expr_has_exit(v, include_loop_exit))
                || limit.as_deref().is_some_and(|v| expr_has_exit(v, include_loop_exit))
        }
        Realm(RealmExpr::Await(x) | RealmExpr::Dispose(x)) => expr_has_exit(x, include_loop_exit),
        _ => false,
    }
}

fn stmt_has_exit(stmt: &Statement, include_loop_exit: bool) -> bool {
    match stmt {
        Statement::Discard(e)
        | Statement::Let(_, _, e)
        | Statement::Var(_, _, e)
        | Statement::LetTuple(_, e)
        | Statement::Assign(_, e)
        | Statement::Assert(e)
        | Statement::PayloadLet(_, e) => expr_has_exit(e, include_loop_exit),
        Statement::MapSet(_, k, v, _) => {
            expr_has_exit(k, include_loop_exit) || expr_has_exit(v, include_loop_exit)
        }
        Statement::MapRemove(_, k, _) => expr_has_exit(k, include_loop_exit),
        Statement::ArraySet(_, i, v) | Statement::IndexSet(_, i, v) => {
            expr_has_exit(i, include_loop_exit) || expr_has_exit(v, include_loop_exit)
        }
        Statement::If(_, c, yes, no) => {
            expr_has_exit(c, include_loop_exit)
                || block_has_exit(yes, include_loop_exit)
                || block_has_exit(no, include_loop_exit)
        }
        Statement::ForArray(_, s, body)
        | Statement::ForSet(_, s, body, _)
        | Statement::ForMap(_, _, s, body) => {
            expr_has_exit(s, include_loop_exit) || block_has_exit(body, false)
        }
        Statement::ForRange(_, a, b, body) | Statement::WhileBounded(a, b, body) => {
            expr_has_exit(a, include_loop_exit)
                || expr_has_exit(b, include_loop_exit)
                || block_has_exit(body, false)
        }
        Statement::ForReceiver(_, _, body)
        | Statement::ForDrained(_, _, body)
        | Statement::ForOwnerMap(_, _, _, body) => block_has_exit(body, false),
        Statement::Defer(_, body, _) => block_has_exit(body, include_loop_exit),
        Statement::OpenScope(_, _, Some((_, args))) => {
            args.iter().any(|a| expr_has_exit(a, include_loop_exit))
        }
        _ => false,
    }
}

fn block_has_exit(b: &Block, include_loop_exit: bool) -> bool {
    b.statements.iter().any(|s| stmt_has_exit(s, include_loop_exit))
        || b.value
            .as_deref()
            .is_some_and(|e| expr_has_exit(e, include_loop_exit))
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
    for arm in arms.iter().filter(|arm| arm.variant.text == "Some") {
        let [owner] = arm.bindings.as_slice() else {
            return Err(error("E0231", span, "bind the clone owner"));
        };
        if owner.text == "_" {
            return Err(error("E0231", span, "bind the clone owner"));
        }
        let mut consumed = false;
        let mut shadowed = false;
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
                if consumed {
                    return Err(error(
                        "E0231",
                        span,
                        "clone owner may only be consumed once by disposal or parent_to",
                    ));
                }
                consumed = true;
            } else {
                if stmt_mentions(stmt, &owner.text) {
                    return Err(error(
                        "E0231",
                        span,
                        if consumed {
                            "clone owner may only be consumed once by disposal or parent_to"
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
                    if consumed {
                        return Err(error(
                            "E0231",
                            span,
                            "clone owner may only be consumed once by disposal or parent_to",
                        ));
                    }
                    consumed = true;
                } else if expr_mentions(val, &owner.text) {
                    return Err(error(
                        "E0231",
                        span,
                        if consumed {
                            "clone owner may only be consumed once by disposal or parent_to"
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
    pub(super) fn engine(
        &mut self,
        op: Operation,
        args: &mut [Expr],
        locals: &Locals,
        span: Span,
        consuming: bool,
    ) -> Result<Type> {
        use Operation::*;
        if let Spatial(op) = op { return self.spatial(op,args,locals,span); }
        if op == GameplaySeed {
            self.arguments(args, &[], locals, span)?;
            let effects = Effects::from([Effect::Io("entropy")]);
            self.charge(&EffectContract { invocation: effects.clone(), authority: effects, context: Context::NoYield }, locals, span)?;
            return Ok(Type::Int);
        }
        if op == LogCustomEvent {
            let row = bindings::lookup("AnalyticsService", "LogCustomEvent", "call")
                .map_err(|why| error("E0231", span, why))?;
            if self.realm != packages::Realm::Server || row.adapter.as_deref() != Some("analytics") {
                return Err(error("E0231", span, "analytics emission requires a server crate"));
            }
            self.arguments(args, &[Type::Engine(HandleClass::Player), Type::String, Type::Number], locals, span)?;
            self.charge(&row.contract().map_err(|why| error("E0231", span, why))?, locals, span)?;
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
            return Err(error("E0231", span, "expected a reviewed CameraSubject operation"));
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
            let lookup_class = if class.is_gui() { "Instance" } else { class.name() };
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
        let lookup_class = if class.is_gui() { "Instance" } else { class.name() };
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
