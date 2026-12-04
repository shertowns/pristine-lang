use super::*;

impl Checker {
    pub(super) fn remote_event(
        &mut self,
        request: Type,
        op: remote::Op,
        args: &mut [Expr],
        locals: &Locals,
        span: Span,
    ) -> Result<Type> {
        let realm = if op == remote::Op::OnClient {
            packages::Realm::Client
        } else {
            packages::Realm::Server
        };
        if self.realm != realm {
            return Err(error(
                "E0252",
                span,
                format!("remote operation requires a {realm:?} crate"),
            ));
        }
        let io = Effects::from([Effect::Io("remotes")]);
        let mut contract = EffectContract {
            context: Context::NoYield,
            invocation: io.clone(),
            authority: io,
        };
        let result = if op == remote::Op::SendTo {
            self.arguments(
                args,
                &[Type::Engine(HandleClass::Player), request],
                locals,
                span,
            )?;
            Type::Unit
        } else {
            let [handler] = args else {
                return Err(error("E0205", span, "expected one remote handler"));
            };
            let params = if op == remote::Op::OnClient {
                vec![request]
            } else {
                vec![Type::Engine(HandleClass::Player), request]
            };
            let authority: Effects = Effect::ALL.into_iter().collect();
            let invocation = authority
                .iter()
                .copied()
                .filter(|e| !matches!(e, Effect::Yields | Effect::Awaits | Effect::Fails))
                .collect();
            let target = Callable {
                params,
                result: Type::Unit,
                slot: None,
                effects: EffectContract {
                    invocation,
                    authority,
                    context: Context::NoYield,
                },
            };
            contract.invocation.insert(Effect::Writes);
            contract.authority.insert(Effect::Writes);
            contract
                .authority
                .extend(self.handler(handler, &target, locals)?);
            self.acquires = true;
            Type::Owner(OwnerKind::Connection)
        };
        self.charge(&contract, locals, span)?;
        Ok(result)
    }
}
