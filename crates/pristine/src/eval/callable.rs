use super::*;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Default)]
pub(crate) struct SignalState {
    firing: bool,
    next_id: i64,
    pub(super) handlers: std::collections::BTreeMap<i64, Rc<Registration>>,
}

pub(super) struct Registration {
    handler: RefCell<Option<super::players::Handler>>,
    entered: Cell<usize>,
    connected: Cell<bool>,
    lifetime: RefCell<Option<Scope>>,
    remote_windows: RefCell<HashMap<i64, std::collections::VecDeque<f64>>>,
}

impl Registration {
    async fn release_if_idle(&self, module: &Module, task: &Task) -> Eval<()> {
        if !self.connected.get() && self.entered.get() == 0 {
            self.handler.take();
            let capture = self.lifetime.take();
            if let Some(owner) = capture {
                Box::pin(owner.drain(module, task, true)).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn disconnect(&self, module: &Module, task: &Task) -> Eval<()> {
        self.connected.set(false);
        self.release_if_idle(module, task).await
    }

    async fn deliver(&self, module: &Module, values: &[Value], env: &Env) -> Eval<()> {
        if !self.connected.get() {
            return Ok(());
        }
        self.entered.set(self.entered.get() + 1);
        let handler = self.handler.borrow().as_ref().unwrap().clone();
        let result = module.deliver_handler(handler, values, env).await;
        self.entered.set(self.entered.get() - 1);
        if let Err(cleanup) = self.release_if_idle(module, &env.task).await {
            if let Err(Exit::Diagnostic(mut first)) = result {
                first.attached.push(cleanup.diagnostic());
                return Err(first.into());
            }
            return Err(cleanup);
        }
        result
    }
}

impl Module {
    pub(super) async fn call_value(
        &self,
        target: Value,
        args: &[Value],
        caller: &Env,
    ) -> Eval<Value> {
        match target {
            Value::Callable(v) => {
                let f = self
                    .functions
                    .iter()
                    .find(|f| f.name.text == v.symbol)
                    .unwrap();
                let mut env = caller.callee();
                for ((param, _), value) in f.params.iter().zip(args) {
                    env.insert(param.text.clone(), value.clone());
                }
                self.call_env(f, env).await
            }
            Value::Closure(c) => {
                let mut env = caller.callee();
                env.channels.clone_from(&c.channels);
                for (name, value) in &c.captured {
                    env.insert(name.clone(), value.clone());
                }
                for (param, value) in c.params.iter().zip(args) {
                    if param.text != "_" {
                        env.insert(param.text.clone(), value.clone());
                    }
                }
                match self.eval_block(&c.body, env).await {
                    Ok(v) => Ok(v.unwrap_or(Value::Unit)),
                    Err(Exit::Return(v)) => Ok(v),
                    Err(Exit::Propagate(payload)) => {
                        let Some(Applied::Callable(sig)) = Applied::of(c.ty, &self.applied) else {
                            unreachable!("closure has callable type")
                        };
                        Ok(self.variant_value(sig.result, "Err", Some(payload)))
                    }
                    Err(other) => Err(other),
                }
            }
            _ => unreachable!(),
        }
    }
    pub(super) async fn signal(
        &self,
        name: &Name,
        op: SignalOp,
        args: &[Expr],
        env: &Env,
    ) -> Eval<Value> {
        Ok(match op {
            SignalOp::Connect => {
                let handler = self.event_handler(&args[0], env).await?;
                let id = {
                    let mut signals = self.signal_handlers.borrow_mut();
                    let sig = signals.entry(name.text.clone()).or_default();
                    let id = sig
                        .next_id
                        .checked_add(1)
                        .filter(|n| *n <= MAX_INT)
                        .ok_or_else(|| {
                            error("R0001", name.span, "signal connection IDs exhausted")
                        })?;
                    sig.next_id = id;
                    id
                };
                let lifetime = if let Some(capture) = args.get(1) {
                    let Value::ChannelToken(token) = self.eval(capture, env).await? else {
                        unreachable!()
                    };
                    Some(token.0)
                } else {
                    None
                };
                self.signal_handlers
                    .borrow_mut()
                    .get_mut(&name.text)
                    .unwrap()
                    .handlers
                    .insert(
                        id,
                        Rc::new(Registration {
                            handler: RefCell::new(Some(handler)),
                            entered: Cell::new(0),
                            connected: Cell::new(true),
                            lifetime: RefCell::new(lifetime),
                            remote_windows: Default::default(),
                        }),
                    );
                Value::ChannelToken(channel::Token(Scope::signal_connection(
                    name.text.clone(),
                    id,
                    self.identity.clone(),
                )))
            }
            SignalOp::Emit => {
                let values = self.eval_args(args, env).await?;
                let ids: Vec<_> = {
                    let mut signals = self.signal_handlers.borrow_mut();
                    let Some(signal) = signals.get_mut(&name.text) else {
                        return Ok(Value::Unit);
                    };
                    if signal.firing {
                        return Err(error("R0005", name.span, "recursive signal emission").into());
                    }
                    signal.firing = true;
                    signal.handlers.keys().copied().collect()
                };
                let _emission = Emission(self, &name.text);
                for id in ids {
                    let handler = self.signal_handlers.borrow()[&name.text]
                        .handlers
                        .get(&id)
                        .cloned();
                    if let Some(handler) = handler {
                        handler.deliver(self, &values, env).await?;
                    }
                }
                Value::Unit
            }
        })
    }

    /// Drive the reference endpoint from a trusted host. Server delivery takes the
    /// originating session and monotonic time. Client delivery has no sender argument.
    pub fn deliver_remote(
        &self,
        endpoint: &str,
        sender: Option<&ModelInstance>,
        now: f64,
        bytes: &[u8],
    ) -> Result<bool> {
        let span = Span { start: 0, end: 0 };
        let remote = self
            .remotes
            .iter()
            .find(|r| r.name.text == endpoint)
            .ok_or_else(|| error("R0025", span, "unknown remote"))?;
        if bytes.len() > remote.bytes as usize {
            return Ok(false);
        }
        let mut values = Vec::new();
        let user = match (self.transport_realm, sender) {
            (Some(packages::Realm::Server), Some(player)) => {
                let id = player
                    .model_user_id()
                    .ok_or_else(|| error("R0025", span, "expected authenticated Player"))?;
                if !now.is_finite() {
                    return Err(error("R0025", span, "expected monotonic clock"));
                }
                values.push(Value::Engine(player.clone()));
                Some(id)
            }
            (Some(packages::Realm::Client), None) => None,
            _ => {
                return Err(error(
                    "R0025",
                    span,
                    "wrong remote delivery realm or sender",
                ))
            }
        };
        let handlers: Vec<_> = self
            .signal_handlers
            .borrow()
            .get(&format!("$remote.{endpoint}"))
            .into_iter()
            .flat_map(|s| s.handlers.values())
            .filter(|handler| {
                let Some(id) = user else {
                    return true;
                };
                if remote.rate == 0 {
                    return false;
                }
                let mut windows = handler.remote_windows.borrow_mut();
                windows.retain(|_, arrivals| {
                    while arrivals
                        .front()
                        .is_some_and(|t| *t + f64::from(remote.seconds) <= now)
                    {
                        arrivals.pop_front();
                    }
                    !arrivals.is_empty()
                });
                let arrivals = windows.entry(id).or_default();
                if arrivals.len() >= remote.rate as usize {
                    return false;
                }
                arrivals.push_back(now);
                true
            })
            .cloned()
            .collect();
        if handlers.is_empty() {
            return Ok(false);
        }
        let Ok(payload) = self.decode_remote(endpoint, bytes) else {
            return Ok(false);
        };
        values.push(payload);
        let env = Env::default();
        for handler in handlers {
            env.task
                .run(self, handler.deliver(self, &values, &env))
                .map_err(Exit::diagnostic)?;
        }
        Ok(true)
    }
}

// Reset on normal return, callback failure, or cancellation of the enclosing task.
struct Emission<'a>(&'a Module, &'a str);
impl Drop for Emission<'_> {
    fn drop(&mut self) {
        self.0
            .signal_handlers
            .borrow_mut()
            .get_mut(self.1)
            .unwrap()
            .firing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::players::Handler;

    #[test]
    fn nested_disconnect_keeps_an_entered_callback_and_skips_a_queued_one() {
        for deferred in [false, true] {
            for fault in [false, true] {
                for panic_body in [false, true] {
                    let module =
                        crate::compile(include_str!("../../tests/fixtures/installer/lifetime.pr"))
                            .unwrap();
                    let state = module.run("state", &[]).unwrap();
                    let a = module
                        .run(
                            if fault { "install_fault" } else { "install_a" },
                            &[state.clone(), Value::Bool(panic_body)],
                        )
                        .unwrap();
                    let b = module.run("install_b", &[]).unwrap();
                    let bridge = module.run("install_bridge", &[]).unwrap();
                    let pending = module.signal_handlers.borrow()["first"].handlers[&1].clone();
                    let hook = module.signal_handlers.borrow()["bridge"].handlers[&1].clone();
                    let observed = state.clone();
                    hook.handler
                        .replace(Some(Handler::Host(Rc::new(move |module, args| {
                            assert_eq!(args, &[Value::Int(7)]);
                            module.run("stop", std::slice::from_ref(&a))?;
                            assert_eq!(
                                module.run("read", std::slice::from_ref(&observed))?,
                                Value::Int(1)
                            );
                            assert_eq!(
                                module.resource_counts().values().next().unwrap().released,
                                0
                            );
                            Ok(())
                        }))));
                    let env = Env::default();
                    let deliver = || {
                        env.task
                            .run(&module, pending.deliver(&module, &[Value::Int(7)], &env))
                            .map_err(Exit::diagnostic)
                    };
                    let result = if deferred {
                        deliver()
                    } else {
                        module.run("fire", &[]).map(|_| ())
                    };
                    assert_eq!(result.is_err(), fault || panic_body);
                    if fault && panic_body {
                        assert_eq!(result.unwrap_err().attached.len(), 1);
                    }
                    deliver().unwrap();
                    module.run("fire", &[]).unwrap();
                    assert_eq!(module.run("read", &[state]).unwrap(), Value::Int(11));
                    let counts = module.resource_counts();
                    assert_eq!(counts.values().next().unwrap().released, 1);
                    assert!(pending.handler.borrow().is_none());
                    module.run("stop", &[b]).unwrap();
                    module.run("stop", &[bridge]).unwrap();
                }
            }
        }
    }
}
