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
        let player = Type::Engine(HandleClass::Player);
        let model = Type::Engine(HandleClass::Model);
        if matches!(op, PlayerAdded | PlayerRemoving) {
            self.acquires = true;
            let [owner, handler] = args else {
                return Err(error("E0205", span, "expected scope and handler"));
            };
            self.check_scope_owner(owner, locals)?;
            let contract =
                self.binding_event_contract(row, handler, vec![player], Type::Unit, locals, span)?;
            self.charge(&contract, locals, span)?;
            return Ok(Type::Unit);
        }
        let (params, result): (&[Type], Type) = match op {
            GetPlayers => (
                &[],
                Applied::intern(&mut self.applied, Applied::Array(player)),
            ),
            UserId => (&[player], Type::Int),
            UnderPlayers | Connected => (&[player], Type::Bool),
            Character => (
                &[player],
                Applied::intern(&mut self.applied, Applied::Option(model)),
            ),
            CurrentCharacter => (&[player, model], Type::Bool),
            Kick => (&[player, Type::String], Type::Unit),
            _ => unreachable!(),
        };
        self.arguments(args, params, locals, span)?;
        self.charge(
            &row.contract().map_err(|why| error("E0231", span, why))?,
            locals,
            span,
        )?;
        Ok(result)
    }
}
