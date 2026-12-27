use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Handlers {
    pub(crate) simulated_input: bool,
    input_blocked: bool,
    inputs: BTreeMap<usize, (String, Vec<Value>)>,
    input_lost: BTreeMap<usize, Handler>,
    pub(super) camera: camera::Sessions,
    next: usize,
    pending_frames: std::collections::VecDeque<(bool, f64)>,
    filters: BTreeMap<usize, Value>,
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
        self.inputs.remove(&id);
        self.input_lost.remove(&id);
        self.priorities.remove(&id);
        self.filters.remove(&id);
        self.entries.remove(&id);
    }
}

mod input;

// Roblox delivers signals to independent connections. A fault from one
// listener must not prevent another listener from cleaning up its state.
// Preserve cancellation as control flow unless a listener actually failed.
fn remember(failure: &mut Option<Exit>, next: Exit) {
    match (failure.as_mut(), next) {
        (
            Some(Exit::Diagnostic(first) | Exit::Failure(first)),
            Exit::Diagnostic(other) | Exit::Failure(other),
        ) => first.attached.push(other),
        (None | Some(Exit::Cancelled), next) => *failure = Some(next),
        _ => {}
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
        let mut priority = 0;
        let mut filter = None;
        if args.len() == 3 {
            match self.eval(&args[1], env).await? {
                Value::Int(n) => {
                    priority = i32::try_from(n)
                        .map_err(|_| error("E0301", span, "invalid render priority"))?;
                }
                other => filter = Some(other),
            }
        }
        if op == engine::Operation::OnDestroying
            && matches!(&filter, Some(Value::Engine(node)) if node.disposed())
        {
            return Err(error("E0301", span, "invalid or protected engine receiver").into());
        }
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
        if let Some(value) = filter {
            handlers.filters.insert(id, value);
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

    pub(super) async fn deliver_filtered(
        &self,
        op: engine::Operation,
        target: &Value,
        values: &[Value],
        env: &Env,
    ) -> Eval<()> {
        // Snapshot IDs only. A callback can remove a later subscription or
        // install a new one without changing this delivery's membership.
        let ids = {
            let handlers = self.player_handlers.borrow();
            handlers
                .entries
                .iter()
                .filter_map(|(id, (kind, _))| {
                    (*kind == op && handlers.filters.get(id) == Some(target)).then_some(*id)
                })
                .collect::<Vec<_>>()
        };
        let mut failure = None;
        for id in ids {
            let entry = self.player_handlers.borrow().entries.get(&id).cloned();
            if let Some((_, handler)) = entry {
                if let Err(fault) = self.deliver_handler(handler, values, env).await {
                    remember(&mut failure, fault);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }

    // Mark the whole subtree before firing synchronous callbacks. A callback
    // can destroy the same instance or an ancestor. No node is announced twice.
    pub(super) async fn destroy_tree(&self, target: &ModelInstance, env: &Env) -> Eval<()> {
        use engine::Operation::*;
        let nodes: Vec<_> = target
            .model_tree()
            .into_iter()
            .filter(ModelInstance::begin_destroy)
            .collect();
        if nodes.is_empty() {
            return Ok(());
        }
        let mut failure = None;
        for node in &nodes {
            if let Err(fault) = self
                .deliver_filtered(OnDestroying, &Value::Engine(node.clone()), &[], env)
                .await
            {
                remember(&mut failure, fault);
            }
        }
        let removed = nodes
            .iter()
            .filter(|n| n.is_instance_or_model() && self.in_model_tree(n))
            .map(|n| (Value::Engine(n.clone()), n.model_tags()))
            .collect::<Vec<_>>();
        target.detach_model();
        for (handle, tags) in removed {
            for tag in tags {
                if let Err(fault) = self
                    .deliver_filtered(
                        TagRemoved,
                        &Value::String(tag),
                        std::slice::from_ref(&handle),
                        env,
                    )
                    .await
                {
                    remember(&mut failure, fault);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }

    pub(super) async fn world_edit(
        &self,
        op: engine::Operation,
        args: &[Value],
        env: &Env,
        span: Span,
    ) -> Eval<Value> {
        use engine::Operation::*;
        let Value::Engine(target) = &args[0] else {
            unreachable!()
        };
        if op == Destroy {
            if target.can_destroy() {
                self.destroy_tree(target, env).await?;
                return Ok(Value::Unit);
            }
            return Ok(self.model_operation(op, args, Type::Unit, span)?);
        }
        if op == ParentTo {
            let placed =
                self.model_operation(op, args, Type::Engine(HandleClass::Instance), span)?;
            let mut failure = None;
            for node in target.model_tree() {
                if !node.is_instance_or_model() {
                    continue;
                }
                for tag in node.model_tags() {
                    if self.in_model_tree(&node) && node.has_model_tag(&tag) {
                        if let Err(fault) = self
                            .deliver_filtered(
                                TagAdded,
                                &Value::String(tag),
                                &[Value::Engine(node.clone())],
                                env,
                            )
                            .await
                        {
                            remember(&mut failure, fault);
                        }
                    }
                }
            }
            return failure.map_or(Ok(placed), Err);
        }
        let prior = self.model_operation(HasTag, args, Type::Bool, span)?;
        let result = self.model_operation(op, args, Type::Unit, span)?;
        if prior == Value::Bool(op == RemoveTag) && self.in_model_tree(target) {
            let signal = if op == AddTag { TagAdded } else { TagRemoved };
            self.deliver_filtered(signal, &args[1], &args[..1], env)
                .await?;
        }
        Ok(result)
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
