use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Handlers {
    pub(super) camera: camera::Sessions,
    next: usize,
    pending_frames: std::collections::VecDeque<(bool, f64)>,
    characters: BTreeMap<usize, ModelInstance>,
    priorities: BTreeMap<usize, i32>,
    at_snapshot: Vec<(ModelPlayerEvent, ModelInstance)>,
    entries: BTreeMap<usize, (engine::Operation, Handler)>,
}

#[cfg(test)]
type HostCallback = std::rc::Rc<dyn Fn(&Module, &[Value]) -> Eval<()>>;

#[derive(Clone)]
pub(super) enum Handler {
    Function(Value),
    #[cfg(test)]
    Host(HostCallback),
    Inline(Vec<Name>, Block, Box<Env>),
}

impl Handlers {
    pub(super) fn remove(&mut self, id: usize) {
        self.camera.remove(id);
        self.priorities.remove(&id);
        self.characters.remove(&id);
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
            Handler::Inline(param.clone(), body.clone(), Box::new(captures))
        } else {
            Handler::Function(self.eval(arg, env).await?)
        })
    }

    pub(super) fn receipt_handler(&self) -> Option<(usize, Handler)> {
        use engine::Operation::{BindReceiptHandler, ProcessReceipt};
        self.player_handlers
            .borrow()
            .entries
            .iter()
            .find_map(|(&id, (kind, f))| {
                matches!(kind, BindReceiptHandler | ProcessReceipt).then(|| (id, f.clone()))
            })
    }

    pub(super) async fn deliver_receipt(&self, args: &[Value], env: &Env) -> Eval<Value> {
        let Some((id, f)) = self.receipt_handler() else {
            return Ok(Value::Bool(false));
        };
        let accepted = match self.run_handler(f, args, env).await {
            Err(Exit::Cancelled) => return Err(Exit::Cancelled),
            Ok(Value::Bool(true)) => self.player_handlers.borrow().entries.contains_key(&id),
            _ => false,
        };
        Ok(Value::Bool(accepted))
    }

    pub(super) async fn scope_view(&self, owner: &Expr, env: &Env) -> Eval<Option<Scope>> {
        if let ExprKind::Name(n) = &owner.kind {
            if let Some(scope) = env.scopes.get(&n.text) {
                return Ok(Some(scope.clone()));
            }
        }
        if owner.ty == Some(Type::Realm(RealmType::Lifetime)) {
            let Value::SourceTask(view) = self.eval(owner, env).await? else {
                unreachable!()
            };
            return Ok(view.live_scope());
        }
        Err(error("E0301", owner.span, "AppScope requires a linked place").into())
    }

    pub(super) async fn register_player_handler(
        &self,
        op: engine::Operation,
        args: &[Expr],
        env: &Env,
        span: Span,
    ) -> Eval<Value> {
        let scope = self.scope_view(&args[0], env).await?;
        let character = if op == engine::Operation::CharacterAdded {
            let Value::Engine(player) = self.eval(&args[1], env).await? else {
                unreachable!()
            };
            Some(player)
        } else {
            None
        };
        let priority = if args.len() == 3 && character.is_none() {
            let Value::Int(n) = self.eval(&args[1], env).await? else {
                unreachable!()
            };
            i32::try_from(n).map_err(|_| error("E0301", span, "invalid render priority"))?
        } else {
            0
        };
        let handler = self.event_handler(args.last().unwrap(), env).await?;
        let Some(scope) = scope.filter(Scope::active) else {
            if matches!(
                op,
                engine::Operation::BindReceiptHandler | engine::Operation::ProcessReceipt
            ) {
                return Ok(Value::Bool(false));
            }
            if op == engine::Operation::OnCleanup {
                self.deliver_handler(handler, &[], env).await?;
            }
            return Ok(Value::Unit);
        };
        if op == engine::Operation::OnCleanup {
            scope.own_cleanup(handler);
            return Ok(Value::Unit);
        }
        let mut handlers = self.player_handlers.borrow_mut();
        let id = handlers.next;
        handlers.next += 1;
        if op == engine::Operation::Spatial(spatial::Op::CameraOverride) {
            handlers.camera.insert(id);
        }
        if let Some(player) = character {
            handlers.characters.insert(id, player);
        }
        handlers.priorities.insert(id, priority);
        handlers.entries.insert(id, (op, handler));
        scope.own_connection(id);
        Ok(Value::Unit)
    }

    /// Deliver one queued host pulse at the next successful source sleep, in render-priority order.
    pub fn queue_model_frame(&self, render: bool, dt: f64) -> Result<()> {
        if !dt.is_finite() || dt < 0. {
            return Err(error(
                "E0301",
                Span { start: 0, end: 0 },
                "invalid frame duration",
            ));
        }
        self.player_handlers
            .borrow_mut()
            .pending_frames
            .push_back((render, dt));
        Ok(())
    }

    pub(super) async fn model_frame_event(&self, env: &Env) -> Eval<()> {
        let next = self.player_handlers.borrow_mut().pending_frames.pop_front();
        let Some((render, dt)) = next else {
            return Ok(());
        };
        let op = engine::Operation::Spatial(if render {
            spatial::Op::RenderStep
        } else {
            spatial::Op::Heartbeat
        });
        let mut order: Vec<_> = {
            let handlers = self.player_handlers.borrow();
            handlers
                .entries
                .iter()
                .filter(|(_, (k, _))| {
                    *k == op
                        || render && *k == engine::Operation::Spatial(spatial::Op::CameraOverride)
                })
                .map(|(id, _)| (handlers.priorities[id], *id))
                .collect()
        };
        order.sort_unstable();
        for (_, id) in order {
            let entry = self.player_handlers.borrow().entries.get(&id).cloned();
            if let Some((registered, handler)) = entry {
                if registered == engine::Operation::Spatial(spatial::Op::CameraOverride) {
                    let camera = self.player_handlers.borrow_mut().camera.sample(id);
                    if let Some(camera) = camera {
                        let value = self.run_handler(handler, &[Value::Number(dt)], env).await?;
                        let Value::Spatial(spatial::SpatialValue::Pose(pose)) = value else {
                            unreachable!()
                        };
                        self.player_handlers
                            .borrow_mut()
                            .camera
                            .apply(id, &camera, *pose);
                    }
                } else {
                    self.deliver_handler(handler, &[Value::Number(dt)], env)
                        .await?;
                }
            }
        }
        Ok(())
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

    pub(super) async fn deliver_character(
        &self,
        player: &ModelInstance,
        model: &ModelInstance,
        env: &Env,
    ) -> Eval<()> {
        let ids = self
            .player_handlers
            .borrow()
            .characters
            .iter()
            .filter_map(|(id, target)| (target == player).then_some(*id))
            .collect::<Vec<_>>();
        for id in ids {
            let entry = self.player_handlers.borrow().entries.get(&id).cloned();
            if let Some((_, handler)) = entry {
                self.deliver_handler(handler, &[Value::Engine(model.clone())], env)
                    .await?;
            }
        }
        Ok(())
    }

    pub(super) async fn deliver_model_player(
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
        self.run_handler(handler, values, caller).await.map(drop)
    }

    async fn run_handler(&self, handler: Handler, values: &[Value], caller: &Env) -> Eval<Value> {
        match handler {
            #[cfg(test)]
            Handler::Host(invoke) => {
                invoke(self, values)?;
                Ok(Value::Unit)
            }
            Handler::Function(f) => self.call_value(f, values, caller).await,
            Handler::Inline(params, body, mut env) => {
                env.task = caller.task.clone();
                for (param, value) in params.iter().zip(values) {
                    if param.text != "_" {
                        env.insert(param.text.clone(), value.clone());
                    }
                }
                Ok(self.eval_block(&body, *env).await?.unwrap_or(Value::Unit))
            }
        }
    }
}
