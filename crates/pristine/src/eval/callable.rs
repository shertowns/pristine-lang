use super::*;

impl Module {
    pub(super) async fn call_value(
        &self,
        target: Value,
        args: &[Value],
        caller: &Env,
    ) -> Eval<Value> {
        let Value::Callable(v) = target else {
            unreachable!()
        };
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
    pub(super) async fn signal(
        &self,
        name: &Name,
        op: SignalOp,
        values: Vec<Value>,
        env: &Env,
    ) -> Eval<Value> {
        use Value::Int;
        Ok(match op {
            SignalOp::Connect => {
                let mut signals = self.signal_handlers.borrow_mut();
                let sig = signals.entry(name.text.clone()).or_default();
                let id = sig
                    .next_id
                    .checked_add(1)
                    .filter(|n| *n <= MAX_INT)
                    .ok_or_else(|| error("R0001", name.span, "signal connection IDs exhausted"))?;
                sig.next_id = id;
                sig.handlers.insert(id, values.into_iter().next().unwrap());
                Int(id)
            }
            SignalOp::Disconnect => {
                let Int(id) = values[0] else { unreachable!() };
                if let Some(sig) = self.signal_handlers.borrow_mut().get_mut(&name.text) {
                    sig.handlers.remove(&id);
                }
                Value::Unit
            }
            SignalOp::Emit => {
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
                        self.call_value(handler, &values, env).await?;
                    }
                }
                Value::Unit
            }
        })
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
