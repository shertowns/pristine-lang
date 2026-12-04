use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Handlers {
    next: usize,
    at_snapshot: Vec<(ModelPlayerEvent, ModelInstance)>,
    entries: BTreeMap<usize, (engine::Operation, Handler)>,
}

#[derive(Clone)]
pub(super) enum Handler {
    Function(Value),
    #[cfg(test)]
    Host(std::rc::Rc<dyn Fn(&Module, &[Value]) -> Eval<()>>),
    Inline(Name, Block, Env),
}

impl Handlers {
    pub(super) fn remove(&mut self, id: usize) {
        self.entries.remove(&id);
    }
}

impl Module {
    pub(super) async fn event_handler(&self, arg: &Expr, env: &Env) -> Eval<Handler> {
        Ok(if let ExprKind::EventHandler(param, body) = &arg.kind {
            let mut captures = env.clone();
            captures.incoming.clear();
            captures.scopes.clear();
            captures.drained.clear();
            Handler::Inline(param.clone(), body.clone(), captures)
        } else {
            Handler::Function(self.eval(arg, env).await?)
        })
    }

    pub(super) async fn register_player_handler(
        &self,
        op: engine::Operation,
        args: &[Expr],
        env: &Env,
        span: Span,
    ) -> Eval<Value> {
        let ExprKind::Name(n) = &args[0].kind else {
            return Err(error("E0301", span, "AppScope requires a linked place").into());
        };
        let scope = env
            .scopes
            .get(&n.text)
            .ok_or_else(|| error("E0301", span, "AppScope requires a linked place"))?;
        let handler = self.event_handler(&args[1], env).await?;
        let mut handlers = self.player_handlers.borrow_mut();
        let id = handlers.next;
        handlers.next += 1;
        handlers.entries.insert(id, (op, handler));
        scope.own_connection(id);
        Ok(Value::Unit)
    }

    /// Script a host notification at the next GetPlayers call, after subscriptions
    /// are installed and before the snapshot is returned.
    pub fn queue_model_player_at_snapshot(&self, event: ModelPlayerEvent, player: ModelInstance) {
        self.player_handlers
            .borrow_mut()
            .at_snapshot
            .push((event, player));
    }

    pub(super) async fn model_snapshot_events(&self, caller: &Env) -> Eval<()> {
        let events = std::mem::take(&mut self.player_handlers.borrow_mut().at_snapshot);
        for (event, player) in events {
            if player.valid(HandleClass::Player) {
                self.deliver_model_player(event, player, caller).await?;
            }
        }
        Ok(())
    }

    async fn deliver_model_player(
        &self,
        event: ModelPlayerEvent,
        player: ModelInstance,
        caller: &Env,
    ) -> Eval<()> {
        let op = match event {
            ModelPlayerEvent::Added => engine::Operation::PlayerAdded,
            ModelPlayerEvent::Removing => engine::Operation::PlayerRemoving,
        };
        let ids: Vec<_> = self
            .player_handlers
            .borrow()
            .entries
            .iter()
            .filter_map(|(id, (kind, _))| (*kind == op).then_some(*id))
            .collect();
        let value = Value::Engine(player);
        for id in ids {
            let entry = self.player_handlers.borrow().entries.get(&id).cloned();
            if let Some((_, handler)) = entry {
                self.deliver_handler(handler, std::slice::from_ref(&value), caller)
                    .await?;
            }
        }
        Ok(())
    }

    pub(super) async fn deliver_handler(
        &self,
        handler: Handler,
        values: &[Value],
        caller: &Env,
    ) -> Eval<()> {
        match handler {
            #[cfg(test)]
            Handler::Host(invoke) => invoke(self, values)?,
            Handler::Function(f) => {
                self.call_value(f, values, caller).await?;
            }
            Handler::Inline(param, body, mut env) => {
                env.task = caller.task.clone();
                env.insert(param.text, values[0].clone());
                self.eval_block(&body, env).await?;
            }
        }
        Ok(())
    }
}
