use super::*;

impl Checker {
    pub(super) fn callable_type(&self, ty: Type) -> Option<(Type, Callable)> {
        let ty = if ty == Type::Param { self.bound? } else { ty };
        Some((ty, Callable::of(ty, &self.applied)?))
    }

    pub(super) fn charge(
        &mut self,
        contract: &EffectContract,
        locals: &Locals,
        span: Span,
    ) -> Result<()> {
        if locals.failure_depth != 0 {
            contract
                .check_speculation()
                .map_err(|why| error("E0222", span, why))?;
        }
        self.context
            .check_call(contract)
            .map_err(|why| error("E0222", span, why))?;
        locals.instance_facts.after_call(&contract.invocation);
        self.authority.extend(&contract.authority);
        Ok(())
    }

    pub(super) fn function_value(&mut self, n: &mut Name, hint: Option<Type>) -> Result<Type> {
        let sig = self.ready_signature(n)?;
        if self.owned_record(sig.result) || sig.params.iter().any(|t| matches!(t,Type::Owner(_)) || self.owned_record(*t)) || sig.generic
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
            slot: None,
        };
        let ty = if let Some((ty, target)) = hint.and_then(|t| self.callable_type(t)) {
            source.fits(&target, n.span)?;
            ty
        } else {
            Applied::intern(&mut self.applied, Applied::Callable(source))
        };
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
        method: Option<&Name>,
        args: &mut [Expr],
        locals: &Locals,
    ) -> Result<Type> {
        let ty = self.expr(base, locals, None)?;
        self.indirect_typed(base, ty, method, args, locals)
    }

    pub(super) fn indirect_typed(&mut self, base: &mut Expr, ty: Type, method: Option<&Name>, args: &mut [Expr], locals: &Locals) -> Result<Type> {
        self.acquires = true; // An erased callable may register a callback.
        let (bound, callable) = self
            .callable_type(ty)
            .ok_or_else(|| error("E0205", base.span, "scalar binding is not callable"))?;
        if method.map(|n| n.text.as_str()) != callable.slot.as_ref().map(|(_, m)| m.as_str()) {
            return Err(error(
                "E0224",
                base.span,
                "call does not match trait dispatch slot",
            ));
        }
        self.arguments(args, &callable.params, locals, base.span)?;
        self.charge(&callable.effects, locals, base.span)?;
        base.ty = Some(bound);
        Ok(callable.result)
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
                let [handler] = args else {
                    return Err(error("E0205", name.span, "connect requires one callback"));
                };
                let actual = self.expr(handler, locals, None)?;
                let (bound, callback) = self
                    .callable_type(actual)
                    .ok_or_else(|| error("E0225", handler.span, "expected signal callback"))?;
                callback.fits(&sig, handler.span)?;
                handler.ty = Some(bound);
                operation.authority.extend(callback.effects.authority);
                Type::Int
            }
            SignalOp::Emit => {
                self.acquires = true; // An event handler can acquire or register resources.
                self.arguments(args, &sig.params, locals, name.span)?;
                operation.invocation.extend(sig.effects.invocation);
                operation.authority.extend(sig.effects.authority);
                Type::Unit
            }
            SignalOp::Disconnect => {
                self.arguments(args, &[Type::Int], locals, name.span)?;
                Type::Unit
            }
        };
        self.charge(&operation, locals, name.span)?;
        Ok(result)
    }
}
