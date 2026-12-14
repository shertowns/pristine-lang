use super::*;
use channels::{Endpoint, Kind, Op};

pub(super) fn endpoint_call(e: &Expr) -> Option<(&Name, Op)> {
    match &e.kind {
        ExprKind::Method(base, method, _) => {
            let ExprKind::Name(n) = &base.kind else {
                return None;
            };
            let op = match method.text.as_str() {
                "send" => Op::Send,
                "receive" => Op::Receive,
                "finish" => Op::Finish,
                "dispose" => Op::Dispose,
                _ => return None,
            };
            Some((n, op))
        }
        ExprKind::Call(method, args) if method.text == "dispose" && args.len() == 1 => {
            let ExprKind::Name(n) = &args[0].kind else {
                return None;
            };
            Some((n, Op::Dispose))
        }
        _ => None,
    }
}

pub(super) fn introduce(
    locals: &mut Locals,
    owners: &mut Vec<Name>,
    name: &Name,
    ep: Endpoint,
) -> Result<()> {
    bind(locals, name, Type::Unit)?;
    locals.types.remove(&name.text);
    locals.endpoints.insert(name.text.clone(), ep);
    owners.push(name.clone());
    Ok(())
}

impl Checker {
    pub(super) fn check_channel_payload(&self, item: Type, span: Span) -> Result<()> {
        if generic::open(item, &self.applied) {
            return Err(error(
                "E0230",
                span,
                "channel payload requires a concrete ownership shape",
            ));
        }
        match resource::ownership(item, &self.applied, &self.declarations) {
            resource::Ownership::Copyable => Ok(()),
            resource::Ownership::Token if self.token_kind(item).is_some() => Ok(()),
            resource::Ownership::Token => Err(error(
                "E0230",
                span,
                "channel supports a token or Option<Token> as an owned payload",
            )
            .ownership("invalid_channel_payload")),
            resource::Ownership::OtherOwner => Err(error(
                "E0230",
                span,
                "channel payload can own a scope, receiver, or unsupported resource",
            )
            .ownership("invalid_channel_payload")),
        }
    }

    fn channel_arguments(&self, e: &mut Expr, locals: &mut Locals, owners: &[Name]) -> Result<()> {
        let ExprKind::Call(callee, args) = &mut e.kind else {
            return Ok(());
        };
        if locals.types.contains_key(&callee.text) {
            return Ok(());
        }
        let Some(sig) = self.signature(&callee.text) else {
            return Ok(());
        };
        for (arg, param) in args.iter_mut().zip(&sig.params) {
            let Some(Applied::Endpoint(kind, item, one)) = Applied::of(*param, &self.applied)
            else {
                continue;
            };
            let ExprKind::Name(n) = &arg.kind else {
                continue;
            };
            let Some(ep) = locals.endpoints.get_mut(&n.text) else {
                continue;
            };
            if (kind, item, one) != (ep.kind, ep.item, ep.one)
                || ep.consumed
                || (!ep.copyable() && !owners.iter().any(|o| o.text == n.text))
                || locals.failure_depth != 0
            {
                return Err(ep.unavailable(
                    "E0230",
                    n,
                    "endpoint parameter requires a matching available owner",
                ));
            }
            if !ep.copyable() {
                ep.consume(n.span);
            }
            arg.ty = Some(*param);
            arg.kind = ExprKind::ChannelArg(n.clone());
        }
        Ok(())
    }

    pub(super) fn endpoint_shape(&self, locals: &Locals, name: &Name) -> Result<Option<Endpoint>> {
        let endpoint = locals.endpoints.get(&name.text).copied().or_else(|| {
            match Applied::of(*locals.types.get(&name.text)?, &self.applied)? {
                Applied::Endpoint(Kind::Sender, item, false) => Some(Endpoint {
                    kind: Kind::Sender,
                    item,
                    one: false,
                    consumed: false,
                    consumed_at: None,
                }),
                _ => None,
            }
        });
        if endpoint.is_some() && locals.captured_places.contains(&name.text) {
            return Err(
                error("E0230", name.span, "task cannot capture a mutable place")
                    .owner(name, "capture", None),
            );
        }
        Ok(endpoint)
    }

    fn lower_channel(
        &mut self,
        e: &mut Expr,
        locals: &Locals,
        consume: bool,
    ) -> Result<Option<Type>> {
        let Some((name, op)) = endpoint_call(e) else {
            return Ok(None);
        };
        let Some(ep) = self.endpoint_shape(locals, name)? else {
            return Ok(None);
        };
        locals.record_endpoint_use(name);
        let name = name.clone();
        if self.token_kind(ep.item).is_some() && op != Op::Dispose {
            return Err(error(
                "E0230",
                name.span,
                "bind the owned channel result and handle its payload",
            ));
        }
        if ep.consumed {
            return Err(ep.unavailable("E0230", &name, "channel endpoint already consumed"));
        }
        if locals.failure_depth != 0 {
            return Err(error(
                "E0222",
                e.span,
                "channel operation in failure context",
            ));
        }
        let args = match &mut e.kind {
            ExprKind::Method(_, _, args) => std::mem::take(args),
            _ => Vec::new(),
        };
        self.charge(&channels::mutation_contract(), locals, name.span)?;
        let mut args = args;
        let ty = match (op, ep.kind, args.len()) {
            (Op::Send, Kind::Sender, 1) => {
                matches_type(
                    self.expr(&mut args[0], locals, Some(ep.item))?,
                    ep.item,
                    args[0].span,
                )?;
                Applied::intern(&mut self.applied, Applied::Result(Type::Unit, ep.item))
            }
            (Op::Receive, Kind::Receiver, 0) => {
                self.charge(&tasks::scope_contract(), locals, e.span)?;
                Applied::intern(&mut self.applied, Applied::Option(ep.item))
            }
            (Op::Finish, Kind::Receiver, 0) if ep.one => {
                Applied::intern(&mut self.applied, Applied::Option(ep.item))
            }
            (Op::Dispose, Kind::Sender, 0) if ep.one => Type::Unit,
            _ => {
                return Err(error(
                    "E0230",
                    name.span,
                    "invalid channel operation or argument count",
                ))
            }
        };
        if (op == Op::Finish || ep.one && matches!(op, Op::Dispose | Op::Send)) && !consume {
            return Err(error(
                "E0230",
                name.span,
                "consume endpoint directly in its declaring block",
            ));
        }
        e.kind = ExprKind::ChannelOp(name, op, args);
        e.ty = Some(ty);
        Ok(Some(ty))
    }

    pub(super) fn channel_expr(&mut self, e: &mut Expr, locals: &Locals) -> Result<Option<Type>> {
        if matches!(
            e.kind,
            ExprKind::CheckedPayload(..)
                | ExprKind::ClosePayload(..)
                | ExprKind::ChannelOp(..)
                | ExprKind::ChannelArg(..)
        ) {
            return Ok(e.ty);
        }
        if let ExprKind::Name(n) = &e.kind {
            if let Some(ep) = locals.endpoints.get(&n.text).filter(|ep| ep.copyable()) {
                let ty = Applied::intern(
                    &mut self.applied,
                    Applied::Endpoint(ep.kind, ep.item, ep.one),
                );
                e.kind = ExprKind::ChannelArg(n.clone());
                return Ok(Some(ty));
            }
        }
        self.lower_channel(e, locals, false)
    }

    fn consume_unconditional_endpoints(
        &mut self,
        e: &mut Expr,
        locals: &mut Locals,
        owners: &[Name],
    ) -> Result<()> {
        if let Some((n, op)) = endpoint_call(e) {
            let name = n.text.clone();
            let at = n.span;
            if let Some(ep) = locals.endpoints.get(&name).copied() {
                if op == Op::Finish || ep.one && matches!(op, Op::Dispose | Op::Send) {
                    self.lower_channel(e, locals, owners.iter().any(|o| o.text == name))?;
                    locals.endpoints.get_mut(&name).unwrap().consume(at);
                    return Ok(());
                }
            }
        }
        match &mut e.kind {
            ExprKind::Match(subject, _) => {
                self.consume_unconditional_endpoints(subject, locals, owners)?;
            }
            ExprKind::If(cond, _, _) => {
                self.consume_unconditional_endpoints(cond, locals, owners)?;
            }
            ExprKind::Not(a)
            | ExprKind::Neg(a)
            | ExprKind::BitNot(a)
            | ExprKind::Field(a, _)
            | ExprKind::NumericUnary(_, a) => {
                self.consume_unconditional_endpoints(a, locals, owners)?;
            }
            ExprKind::Bin(op, a, b) => {
                self.consume_unconditional_endpoints(a, locals, owners)?;
                if !matches!(op, crate::Op::And | crate::Op::Or) {
                    self.consume_unconditional_endpoints(b, locals, owners)?;
                }
            }
            ExprKind::Return(Some(a)) => {
                self.consume_unconditional_endpoints(a, locals, owners)?;
            }
            ExprKind::ArrayRepeat(val, count) => {
                self.consume_unconditional_endpoints(val, locals, owners)?;
                self.consume_unconditional_endpoints(count, locals, owners)?;
            }
            ExprKind::Tuple(xs)
            | ExprKind::Array(xs)
            | ExprKind::Variant(_, xs)
            | ExprKind::Call(_, xs)
            | ExprKind::Instantiate(_, _, _, xs) => {
                for x in xs {
                    self.consume_unconditional_endpoints(x, locals, owners)?;
                }
            }
            ExprKind::Method(base, _, args) | ExprKind::Invoke(base, args) => {
                self.consume_unconditional_endpoints(base, locals, owners)?;
                for arg in args {
                    self.consume_unconditional_endpoints(arg, locals, owners)?;
                }
            }
            ExprKind::Construct(_, _, fields, base) => {
                for (_, val) in fields {
                    self.consume_unconditional_endpoints(val, locals, owners)?;
                }
                if let Some(base) = base {
                    self.consume_unconditional_endpoints(base, locals, owners)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn channel_consume(
        &mut self,
        e: &mut Expr,
        locals: &mut Locals,
        owners: &[Name],
        scopes: &[Name],
    ) -> Result<()> {
        if let ExprKind::Match(subject, arms) = &mut e.kind {
            if let ExprKind::Realm(RealmExpr::Submit(owner, body, _, moved)) = &mut subject.kind {
                let admission = self.submission(owner, body, arms, locals, owners, moved)?;
                for name in moved {
                    locals
                        .endpoints
                        .get_mut(&name.text)
                        .unwrap()
                        .consume(name.span);
                }
                subject.ty = Some(admission);
                return Ok(());
            }
        }
        if self.channel_match(e, locals, owners, scopes)? {
            return Ok(());
        }
        if self.consume_payload(e, locals, owners)? {
            return Ok(());
        }
        self.channel_arguments(e, locals, owners)?;
        self.consume_unconditional_endpoints(e, locals, owners)
    }

    pub(super) fn channel_statement(
        &mut self,
        s: &mut Statement,
        locals: &mut Locals,
        owners: &mut Vec<Name>,
        scope_owners: &[Name],
    ) -> Result<bool> {
        if let Statement::Let(n, None, e) = s {
            if self.bind_channel_result(n, e, locals, owners, scope_owners)? {
                *s = Statement::PayloadLet(n.clone(), e.clone());
                return Ok(true);
            }
        }
        match s {
            Statement::MoveOwner(new, old) if locals.endpoints.contains_key(&old.text) => {
                let ep = locals.endpoints[&old.text];
                if ep.consumed
                    || !owners.iter().any(|o| o.text == old.text)
                    || ep.copyable()
                    || !matches!(ep.kind, Kind::Receiver | Kind::Sender)
                    || locals.failure_depth != 0
                {
                    return Err(ep.unavailable(
                        "E0230",
                        old,
                        "move requires an available endpoint owner",
                    ));
                }
                locals
                    .endpoints
                    .get_mut(&old.text)
                    .unwrap()
                    .consume(old.span);
                introduce(locals, owners, new, ep)?;
                *s = Statement::MoveEndpoint(new.clone(), old.clone());
            }
            Statement::Channel(tx, rx, item, one) => {
                self.check_channel_payload(*item, rx.span)?;
                self.charge(&channels::mutation_contract(), locals, rx.span)?;
                if let Some(kind) = self.token_kind(*item) {
                    self.charge(&kind.contract(), locals, rx.span)?;
                }
                self.acquires = true;
                for kind in [Kind::Sender, Kind::Receiver] {
                    Applied::intern(&mut self.applied, Applied::Endpoint(kind, *item, *one));
                }
                let ep = Endpoint {
                    kind: Kind::Sender,
                    item: *item,
                    one: *one,
                    consumed: false,
                    consumed_at: None,
                };
                introduce(locals, owners, tx, ep)?;
                introduce(
                    locals,
                    owners,
                    rx,
                    Endpoint {
                        kind: Kind::Receiver,
                        ..ep
                    },
                )?;
            }
            Statement::Let(n, None, e) if matches!(&e.kind, ExprKind::Name(src) if locals.endpoints.get(&src.text).is_some_and(|ep| ep.copyable())) =>
            {
                let ExprKind::Name(src) = &e.kind else {
                    unreachable!()
                };
                introduce(locals, owners, n, locals.endpoints[&src.text])?;
                *s = Statement::SenderCopy(n.clone(), src.clone());
            }
            Statement::Let(n, None, e)
                if endpoint_call(e).is_some_and(|(r, op)| {
                    op == Op::Finish
                        && locals
                            .endpoints
                            .get(&r.text)
                            .is_some_and(|ep| ep.kind == Kind::Receiver && !ep.one)
                }) =>
            {
                let (r, _) = endpoint_call(e).unwrap();
                let ep = locals.endpoints[&r.text];
                self.charge(&channels::mutation_contract(), locals, r.span)?;
                if ep.consumed {
                    return Err(ep.unavailable("E0230", r, "channel endpoint already consumed"));
                }
                if !owners.iter().any(|o| o.text == r.text)
                    || !matches!(&e.kind,ExprKind::Method(_,_,args) if args.is_empty())
                    || locals.failure_depth != 0
                {
                    return Err(error(
                        "E0230",
                        r.span,
                        "finish requires an open local receiver",
                    ));
                }
                locals.endpoints.get_mut(&r.text).unwrap().consume(r.span);
                introduce(
                    locals,
                    owners,
                    n,
                    Endpoint {
                        kind: Kind::Drained,
                        ..ep
                    },
                )?;
                *s = Statement::FinishQueue(
                    n.clone(),
                    r.clone(),
                    self.token_kind(ep.item).is_some(),
                );
            }
            Statement::ForDrained(item, queue, body) => {
                if !locals.endpoints.contains_key(&queue.text)
                    && locals.types.get(&queue.text).is_some_and(|ty| {
                        matches!(
                            Applied::of(*ty, &self.applied),
                            Some(Applied::Array(_) | Applied::Set(_))
                        )
                    })
                {
                    let source = Expr {
                        kind: ExprKind::Name(queue.clone()),
                        span: queue.span,
                        ty: None,
                    };
                    *s = Statement::ForArray(item.clone(), source, body.clone());
                    return Ok(false);
                }
                if let Some(ep) = locals
                    .endpoints
                    .get(&queue.text)
                    .copied()
                    .filter(|ep| ep.kind == Kind::Receiver && !ep.one)
                {
                    if ep.consumed
                        || locals.failure_depth != 0
                        || !owners.iter().any(|n| n.text == queue.text)
                    {
                        return Err(error(
                            "E0230",
                            queue.span,
                            "receiver loop requires an available local receiver",
                        ));
                    }
                    locals.record_endpoint_use(queue);
                    self.charge(&channels::mutation_contract(), locals, queue.span)?;
                    self.charge(&tasks::scope_contract(), locals, queue.span)?;
                    if let Some(kind) = self.token_kind(ep.item) {
                        self.charge(&kind.contract(), locals, queue.span)?;
                    }
                    locals
                        .endpoints
                        .get_mut(&queue.text)
                        .unwrap()
                        .consume(queue.span);
                    let mut inner = locals.clone();
                    inner.receiver_outer = Some(
                        locals
                            .endpoints
                            .keys()
                            .chain(locals.scopes.keys())
                            .cloned()
                            .collect(),
                    );
                    self.bind_payload(&mut inner, item, ep.item)?;
                    if let Some(t) = self.block(body, inner, Some(Type::Unit))? {
                        matches_type(t, Type::Unit, body.span)?;
                    }
                    *s = Statement::ForReceiver(item.clone(), queue.clone(), body.clone());
                    return Ok(true);
                }
                let ep = locals
                    .endpoints
                    .get_mut(&queue.text)
                    .filter(|e| e.kind == Kind::Drained && !e.consumed)
                    .ok_or_else(|| error("E0230", queue.span, "expected an unconsumed Drained"))?;
                if !owners.iter().any(|o| o.text == queue.text) {
                    return Err(error(
                        "E0230",
                        queue.span,
                        "iterate Drained in its declaring block",
                    ));
                }
                ep.consume(queue.span);
                let ty = ep.item;
                let mut inner = locals.clone();
                inner.receiver_outer = None;
                self.bind_payload(&mut inner, item, ty)?;

                if self.block(body, inner, None)?.is_some() {
                    return Err(error("E0201", body.span, "loop body requires statements"));
                }
            }
            Statement::Let(_, _, e)
            | Statement::LetTuple(_, e)
            | Statement::Var(_, _, e)
            | Statement::Assign(_, e)
            | Statement::Discard(e)
            | Statement::If(None, e, _, _) => {
                self.channel_consume(e, locals, owners, scope_owners)?;
                return Ok(false);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
