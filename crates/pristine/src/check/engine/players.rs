use super::*;

impl Checker {
    pub(super) fn player_operation(
        &mut self,
        op: Operation,
        (class, member, access): (&str, &str, &str),
        args: &mut [Expr],
        locals: &Locals,
        span: Span,
    ) -> Result<Type> {
        use Operation::*;
        let row =
            bindings::lookup(class, member, access).map_err(|why| error("E0231", span, why))?;
        if self.realm != packages::Realm::Server
            || row.realm != "server"
            || row.adapter.as_deref() != Some("players")
            || row.security != "None"
        {
            return Err(error(
                "E0231",
                span,
                "Player operation requires a server crate",
            ));
        }
        let mut contract = row.contract().map_err(|why| error("E0231", span, why))?;
        let player = Type::Engine(HandleClass::Player);
        let result = match op {
            GetPlayers => {
                self.arguments(args, &[], locals, span)?;
                Applied::intern(&mut self.applied, Applied::Array(player))
            }
            UserId | UnderPlayers => {
                self.arguments(args, &[player], locals, span)?;
                if op == UserId {
                    Type::Int
                } else {
                    Type::Bool
                }
            }
            Character => {
                self.arguments(args, &[player], locals, span)?;
                Applied::intern(
                    &mut self.applied,
                    Applied::Option(Type::Engine(HandleClass::Model)),
                )
            }
            CurrentCharacter | RenameCharacter => {
                let model = Type::Engine(HandleClass::Model);
                if op == CurrentCharacter {
                    self.arguments(args, &[player, model], locals, span)?;
                    Type::Bool
                } else {
                    self.arguments(args, &[player, model, Type::String], locals, span)?;
                    locals
                        .instance_facts
                        .require(CurrentCharacter, args, span)?;
                    Type::Unit
                }
            }
            Kick => {
                self.arguments(args, &[player, Type::String], locals, span)?;
                Type::Unit
            }
            PlayerAdded | PlayerRemoving => {
                self.acquires = true;
                let [owner, handler] = args else {
                    return Err(error("E0205", span, "expected scope and handler"));
                };
                let scope_name = match &owner.kind {
                    ExprKind::Name(n)
                        if locals.owner_types.get(&n.text) == Some(&OwnerKind::Scope) =>
                    {
                        Some(n)
                    }
                    _ => None,
                };
                if let Some(n) = scope_name {
                    locals.require_open(n)?;
                    owner.ty = Some(Type::Owner(OwnerKind::Scope));
                } else {
                    matches_type(
                        self.expr(owner, locals, None)?,
                        Type::Realm(RealmType::AppScope),
                        owner.span,
                    )?;
                }
                let callback = row.callback.as_ref().unwrap();
                let target = Callable {
                    params: vec![player],
                    result: Type::Unit,
                    slot: None,
                    effects: callback
                        .contract()
                        .map_err(|why| error("E0231", span, why))?,
                };
                contract.authority = contract.invocation.clone();
                contract.authority.extend(self.handler(handler, &target, locals)?);
                Type::Unit
            }
            _ => unreachable!(),
        };
        self.charge(&contract, locals, span)?;
        Ok(result)
    }
}
