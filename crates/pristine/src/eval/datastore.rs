use super::*;

impl Module {
    pub(super) async fn update_data_store(
        &self,
        args: &[Expr],
        env: &Env,
        ty: Type,
    ) -> Eval<Value> {
        let Value::String(store) = self.eval(&args[0], env).await? else {
            unreachable!()
        };
        let Value::String(key) = self.eval(&args[1], env).await? else {
            unreachable!()
        };
        let address = (store, key);
        let user = if args.len() == 4 {
            let Value::Int(id) = self.eval(&args[2], env).await? else {
                unreachable!()
            };
            Some(id)
        } else {
            None
        };
        let transform = args.last().unwrap();
        let callback = if matches!(transform.kind, ExprKind::Transform(..)) {
            None
        } else {
            Some(self.eval(transform, env).await?)
        };
        let Some(Applied::Result(opt_ty, _)) = Applied::of(ty, &self.applied) else {
            unreachable!()
        };
        if user.is_some_and(|id| id <= 0) {
            return Ok(self.service_error(ty, "invalid user ID"));
        }
        if let Some(err) = self.model_services.borrow_mut().faults.before_write() {
            return Ok(self.service_error(ty, err));
        }
        loop {
            let current = self
                .model_services
                .borrow()
                .datastores
                .get(&address)
                .cloned()
                .map(Value::String);
            let current = self.option_value(opt_ty, current);
            let next = if let ExprKind::Transform(param, body) = &transform.kind {
                let mut frame = env.clone();
                frame.insert(param.text.clone(), current);
                self.eval(body, &frame).await?
            } else {
                self.call_value(callback.clone().unwrap(), &[current], env)
                    .await?
            };
            let Value::Aggregate(agg) = &next else {
                unreachable!()
            };
            if let Some((_, Value::String(value))) = agg.fields.first() {
                let mut state = self.model_services.borrow_mut();
                if let Some(conflict) = state.faults.conflict.take() {
                    state.datastores.insert(address.clone(), conflict);
                    continue;
                }
                if let Some(id) = user {
                    let ids = state.user_ids.entry(address.clone()).or_default();
                    if !ids.contains(&id) {
                        ids.push(id)
                    }
                }
                state.datastores.insert(address, value.clone());
                if let Some(err) = state.faults.committed() {
                    return Ok(self.service_error(ty, err));
                }
            }
            return Ok(self.variant_value(ty, "Ok", Some(next)));
        }
    }
}
