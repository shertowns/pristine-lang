//! Model logical InputAction output. Hardware combinations, priority, and
//! sinking belong to Roblox. A linked client fixture exercises those bindings.
use super::*;
use crate::{
    engine::Operation,
    providers::Op,
    spatial::{Kind, SpatialValue},
};

fn key(value: &Value) -> i32 {
    let Value::Spatial(SpatialValue::Enum(Kind::KeyCode, code)) = value else {
        unreachable!()
    };
    *code
}

fn valid_keys(direction: bool, keys: &[Value], extra: &Aggregate) -> bool {
    let stick = |n| {
        ["Thumbstick1", "Thumbstick2"]
            .iter()
            .any(|name| Kind::KeyCode.enum_code(name) == Some(n))
    };
    if keys.len() > 16 || (keys.is_empty() && extra.fields.is_empty()) {
        return false;
    }
    if direction
        && (!matches!(keys.len(), 0 | 4)
            || extra.fields.first().is_some_and(|(_, v)| !stick(key(v))))
    {
        return false;
    }
    let mut seen = std::collections::BTreeSet::new();
    keys.iter().all(|v| {
        let n = key(v);
        Some(n) != Kind::KeyCode.enum_code("None") && !stick(n) && seen.insert(n)
    })
}

fn neutral(direction: bool) -> Vec<Value> {
    if direction {
        vec![Value::Number(0.0); 2]
    } else {
        vec![Value::Bool(false)]
    }
}

impl Module {
    pub(in crate::eval) async fn register_input(
        &self,
        op: Operation,
        args: &[Expr],
        env: &Env,
        ty: Type,
    ) -> Eval<Value> {
        let scope = self.scope_view(&args[0], env).await?;
        let values = self.eval_args(&args[1..6], env).await?;
        let [Value::String(name), Value::Int(priority), _, Value::Array(keys), Value::Aggregate(extra)] =
            values.as_slice()
        else {
            unreachable!()
        };
        let handler = self.event_handler(&args[6], env).await?;
        let lost = if let Some(lost) = args.get(7) {
            Some(self.event_handler(lost, env).await?)
        } else {
            None
        };
        let direction = op == Operation::BindDirection;
        let err = |message| Ok(self.service_error(ty, message));
        let Some(scope) = scope.filter(Scope::active) else {
            return err("action lifetime ended");
        };
        if name.is_empty()
            || name.len() > 100
            || name.contains('\0')
            || i32::try_from(*priority).is_err()
            || !valid_keys(direction, keys, extra)
        {
            return err("invalid action binding");
        }
        let mut h = self.player_handlers.borrow_mut();
        if !h.simulated_input {
            return err("input simulation not provided");
        }
        if h.inputs.values().any(|(s, _)| s == name) {
            return err("action already bound");
        }
        let id = h.next;
        h.next += 1;
        h.inputs.insert(id, (name.clone(), neutral(direction)));
        if let Some(lost) = lost {
            h.input_lost.insert(id, lost);
        }
        h.entries.insert(id, (op, handler));
        scope.own_connection(id);
        Ok(self.variant_value(ty, "Ok", Some(Value::Unit)))
    }

    pub(in crate::eval) async fn dispatch_input(
        &self,
        op: Op,
        args: &[Value],
        env: &Env,
    ) -> Eval<()> {
        if let (Op::Detach, [Value::String(name)]) = (op, args) {
            // Release the name before notifying user code, which may rebind
            // it synchronously. An unheld binding still owns a lifetime.
            let (handler, values) = {
                let mut h = self.player_handlers.borrow_mut();
                let Some((&id, (_, old))) = h.inputs.iter().find(|(_, (n, _))| n == name) else {
                    return Ok(());
                };
                let zero = neutral(old.len() == 2);
                let next = if let Some(lost) = h.input_lost.get(&id) {
                    Some((lost.clone(), vec![]))
                } else if old != &zero {
                    Some((h.entries[&id].1.clone(), zero))
                } else {
                    None
                };
                h.remove(id);
                let Some(next) = next else { return Ok(()) };
                next
            };
            return self.deliver_handler(handler, &values, env).await;
        }
        let ids = {
            let mut h = self.player_handlers.borrow_mut();
            if matches!(op, Op::Blur | Op::Focus) {
                h.input_blocked = op == Op::Blur;
            }
            if op == Op::Focus || (op != Op::Blur && h.input_blocked) {
                return Ok(());
            }
            h.inputs.keys().copied().collect::<Vec<_>>()
        };
        // A handler may remove the next registration or rebind the same name.
        for id in ids {
            let (handler, next) = {
                let mut h = self.player_handlers.borrow_mut();
                let Some((_, handler)) = h.entries.get(&id).cloned() else {
                    continue;
                };
                let (name, old) = h.inputs.get_mut(&id).unwrap();
                let direction = old.len() == 2;
                let next = match (op, args) {
                    (Op::Blur, _) => neutral(direction),
                    (Op::Press | Op::Release, [Value::String(s)]) if !direction && name == s => {
                        vec![Value::Bool(op == Op::Press)]
                    }
                    (Op::Move, [Value::String(s), x, y]) if direction && name == s => {
                        vec![x.clone(), y.clone()]
                    }
                    _ => continue,
                };
                if *old == next {
                    continue;
                }
                old.clone_from(&next);
                (handler, next)
            };
            self.deliver_handler(handler, &next, env).await?;
        }
        Ok(())
    }
}
