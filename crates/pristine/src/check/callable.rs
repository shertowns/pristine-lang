use super::*;

impl Checker {
    pub(super) fn callable_type(&self, ty: Type) -> Option<(Type, Callable)> {
        let ty = if let Type::Param(i) = ty {
            self.bounds.get(i as usize).copied().flatten()?
        } else {
            ty
        };
        Some((ty, Callable::of(ty, &self.applied)?))
    }

    pub(super) fn charge(
        &mut self,
        contract: &EffectContract,
        locals: &Locals,
        span: Span,
    ) -> Result<()> {
        if locals.failure_depth != 0 {
            contract.check_speculation().map_err(|why| {
                error("E0222", span, why).effects(
                    &self.context,
                    contract,
                    locals.failure_depth != 0,
                )
            })?;
        }
        self.context.check_call(contract).map_err(|why| {
            error("E0222", span, why).effects(&self.context, contract, locals.failure_depth != 0)
        })?;
        self.authority.extend(&contract.authority);
        Ok(())
    }

    pub(super) fn record_callable(&mut self, span: Span, acquires: bool) {
        let key = (span.start, span.end);
        if acquires {
            self.nonacquiring_literals.remove(&key);
        } else if span.start < span.end {
            self.nonacquiring_literals.insert(key);
        }
    }

    // Only direct literals and their immutable local aliases carry proof.
    // A parameter or a value recovered from an aggregate can be any closure
    // of the erased signature, including one that allocates an affine owner.
    pub(super) fn may_acquire(&self, expr: &Expr, locals: &Locals) -> bool {
        let span = match &expr.kind {
            ExprKind::Closure(..) => expr.span,
            ExprKind::FunctionValue(name) => name.span,
            ExprKind::Rebind(inner) => return self.may_acquire(inner, locals),
            ExprKind::Name(name) => return !locals.nonacquiring_bindings.contains(&name.text),
            _ => return true,
        };
        !self.nonacquiring_literals.contains(&(span.start, span.end))
    }

    pub(super) fn function_value(&mut self, n: &mut Name, hint: Option<Type>) -> Result<Type> {
        let sig = self.ready_signature(n)?;
        if self.owned_record(sig.result)
            || sig
                .params
                .iter()
                .any(|t| matches!(t, Type::Owner(_)) || self.owned_record(*t))
            || sig.type_params > 0
            || sig.inout.contains(&true)
            || sig.effects.invocation.contains(&Effect::Fails)
        {
            return Err(error(
                "E0224",
                n.span,
                "function value requires concrete by-value parameters and ordinary invocation",
            ));
        }
        let source = Callable {
            params: sig.params.clone(),
            result: sig.result,
            effects: sig.effects.clone(),
        };
        let ty = if let Some((ty, target)) = hint.and_then(|t| self.callable_type(t)) {
            source.fits(&target, n.span)?;
            ty
        } else {
            Applied::intern(&mut self.applied, Applied::Callable(source))
        };
        self.record_callable(n.span, sig.acquires);
        self.address_taken.insert(sig.symbol.clone());
        n.text.clone_from(&sig.symbol);
        Ok(ty)
    }

    pub(super) fn arguments(
        &mut self,
        args: &mut [Expr],
        params: &[Type],
        locals: &Locals,
        span: Span,
    ) -> Result<()> {
        if args.len() != params.len() {
            return Err(error("E0205", span, "wrong argument count"));
        }
        for (arg, ty) in args.iter_mut().zip(params) {
            matches_type(self.expr(arg, locals, Some(*ty))?, *ty, arg.span)?;
        }
        Ok(())
    }

    pub(super) fn indirect(
        &mut self,
        base: &mut Expr,
        args: &mut [Expr],
        locals: &Locals,
    ) -> Result<Type> {
        let ty = self.expr(base, locals, None)?;
        self.acquires |= self.may_acquire(base, locals);
        let (bound, callable) = self
            .callable_type(ty)
            .ok_or_else(|| error("E0205", base.span, "scalar binding is not callable"))?;
        self.arguments(args, &callable.params, locals, base.span)?;
        self.charge(&callable.effects, locals, base.span)?;
        base.ty = Some(bound);
        Ok(callable.result)
    }

    // Inferred installer results can become owners after parsing, including
    // calls through imported aliases or trait slots.
    pub(super) fn consume_connection_call(
        &mut self,
        e: &mut Expr,
        locals: &mut Locals,
        owners: &[Name],
    ) -> Result<bool> {
        let (op, args, parent) = match &e.kind {
            ExprKind::Call(op, args)
                if self.has_function(&op.text) && !locals.types.contains_key(&op.text) =>
            {
                (op, args, None)
            }
            ExprKind::Method(base, op, args) if op.text == "own" => {
                let ExprKind::Name(parent) = &base.kind else {
                    return Ok(false);
                };
                (op, args, Some(parent))
            }
            _ => return Ok(false),
        };
        let [Expr {
            kind: ExprKind::Name(child),
            ..
        }] = args.as_slice()
        else {
            return Ok(false);
        };
        if locals.owner_types.get(&child.text) != Some(&OwnerKind::Connection) {
            return Ok(false);
        }
        let stmt = if let Some(parent) = parent {
            if matches!(
                locals.types.get(&parent.text),
                Some(Type::Realm(RealmType::AppScope | RealmType::Lifetime))
            ) {
                self.app_own(parent, child, locals, owners)?;
            } else {
                self.scope_own(parent, child, locals, owners)?;
            }
            Statement::Own(parent.clone(), child.clone())
        } else {
            let mut symbol = op.clone();
            self.pass_owner(&mut symbol, child, locals, owners)?;
            Statement::PassOwner(symbol, child.clone())
        };
        e.checked_statement(stmt);
        Ok(true)
    }

    pub(super) fn connection_capture(
        &mut self,
        e: &mut Expr,
        locals: &mut Locals,
        owners: &[Name],
    ) -> Result<()> {
        let ExprKind::Signal(_, SignalOp::Connect, _, args) = &mut e.kind else {
            return Ok(());
        };
        let [_, capture] = args.as_mut_slice() else {
            return Ok(());
        };
        let ExprKind::Name(n) = &capture.kind else {
            return Err(error(
                "E0232",
                capture.span,
                "expected a local capture owner",
            ));
        };
        let kind = locals
            .owner_types
            .get(&n.text)
            .copied()
            .ok_or_else(|| error("E0232", n.span, "expected a local capture owner"))?;
        if kind.close_only()
            || kind
                .contract()
                .fits(&OwnerKind::Connection.contract())
                .is_err()
        {
            return Err(error(
                "E0232",
                n.span,
                "capture cleanup exceeds Connection bound",
            ));
        }
        consume_owner(n, owners, locals)?;
        capture.ty = Some(Type::Owner(kind));
        capture.kind = ExprKind::MoveField(n.clone());
        Ok(())
    }

    pub(super) fn event_callback_contract(context: Context) -> EffectContract {
        let authority: Effects = Effect::ALL.into_iter().collect();
        let invocation = authority
            .iter()
            .copied()
            .filter(|e| !matches!(e, Effect::Yields | Effect::Awaits | Effect::Fails))
            .collect();
        EffectContract {
            invocation,
            authority,
            context,
        }
    }

    pub(super) fn handler(
        &mut self,
        handler: &mut Expr,
        target: &Callable,
        locals: &Locals,
    ) -> Result<Effects> {
        self.checked_handler(handler, target, locals, false)
    }

    pub(super) fn checked_handler(
        &mut self,
        handler: &mut Expr,
        target: &Callable,
        locals: &Locals,
        retryable: bool,
    ) -> Result<Effects> {
        if let ExprKind::EventHandler(params, body) = &mut handler.kind {
            if params.len() != target.params.len() {
                return Err(error(
                    "E0224",
                    handler.span,
                    if params.is_empty() {
                        "inline handler requires event parameter(s)"
                    } else {
                        "inline handler parameter count does not match event"
                    },
                ));
            }
            let mut capture = self.callback_capture(locals);
            capture.nonzero.clear();
            for (param, parameter) in params.iter().zip(&target.params) {
                if param.text != "_" {
                    bind(&mut capture, param, *parameter)?;
                }
            }
            let saved = std::mem::replace(&mut self.context, target.effects.clone());
            let result = self.enclosing_result.take();
            // The body runs on the event, not while constructing a view.
            // Registration itself is charged separately by the caller.
            let outer_acquires = std::mem::take(&mut self.acquires);
            let outer = std::mem::take(&mut self.authority);
            let body_ty = self.block(body, capture, Some(target.result));
            // Diagnostics may continue in another test after any of the
            // checks below fail. Restore the caller before propagating errors.
            let acquires = std::mem::replace(&mut self.acquires, outer_acquires);
            let authority = std::mem::replace(&mut self.authority, outer);
            self.enclosing_result = result;
            self.context = saved;
            let body_ty = body_ty?;
            if retryable && acquires {
                return Err(error(
                    "E0222",
                    handler.span,
                    "a retryable transform cannot acquire resources",
                ));
            }
            matches_type(body_ty.unwrap_or(Type::Unit), target.result, body.span)?;
            if !authority.is_subset(&target.effects.authority) {
                return Err(error(
                    "E0224",
                    body.span,
                    "event handler exceeds callback authority",
                ));
            }
            handler.ty = Some(Applied::intern(
                &mut self.applied,
                Applied::Callable(target.clone()),
            ));
            Ok(authority)
        } else {
            let actual = self.expr(handler, locals, None)?;
            let (bound, callable) = self.callable_type(actual).ok_or_else(|| {
                let message = if retryable {
                    "UpdateAsync requires a pure fn(Roblox.Tuple) -> Roblox.Tuple transform. Pass the original function or closure"
                } else {
                    "expected signal callback"
                };
                error("E0224", handler.span, message)
            })?;
            callable.fits(target, handler.span)?;
            if retryable && self.may_acquire(handler, locals) {
                return Err(error(
                    "E0222",
                    handler.span,
                    "a retryable transform requires a known non-acquiring function or closure",
                ));
            }
            handler.ty = Some(bound);
            Ok(callable.effects.authority)
        }
    }

    pub(super) fn signal(
        &mut self,
        name: &mut Name,
        op: SignalOp,
        ty: Type,
        args: &mut [Expr],
        locals: &Locals,
    ) -> Result<Type> {
        if locals.types.contains_key(&name.text) {
            return Err(error(
                "E0225",
                name.span,
                "signal is shadowed by a local binding",
            ));
        }
        name.text = format!("{}{}", self.prefix, name.text);
        let sig = Callable::of(ty, &self.applied).unwrap();
        let mut operation = EffectContract {
            context: Context::NoYield,
            invocation: Effects::from([Effect::Writes]),
            authority: Effects::from([Effect::Writes]),
        };
        let result = match op {
            SignalOp::Connect => {
                self.acquires = true;
                let (callbacks, lifetime) = args.split_at_mut(args.len().min(1));
                if !lifetime.is_empty()
                    && !matches!(lifetime, [arg] if matches!(arg.kind, ExprKind::MoveField(_)))
                {
                    return Err(error(
                        "E0232",
                        name.span,
                        "capture a local synchronous resource when binding a Connection",
                    ));
                }
                let [handler] = callbacks else {
                    return Err(error("E0205", name.span, "connect requires one callback"));
                };
                operation
                    .authority
                    .extend(self.handler(handler, &sig, locals)?);
                Type::Owner(OwnerKind::Connection)
            }
            SignalOp::Emit => {
                self.acquires = true; // An event handler can acquire or register resources.
                self.arguments(args, &sig.params, locals, name.span)?;
                operation.invocation.extend(sig.effects.invocation);
                operation.authority.extend(sig.effects.authority);
                Type::Unit
            }
        };
        self.charge(&operation, locals, name.span)?;
        Ok(result)
    }
}
