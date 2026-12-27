use super::*;

impl Module {
    // Keep map traversal state out of the recursive statement evaluator's stack frame.
    pub(super) fn iterate_map<'a>(
        &'a self,
        key: &'a Name,
        item: &'a Name,
        source: &'a Expr,
        body: &'a Block,
        env: &'a Env,
    ) -> Evaluation<'a, ()> {
        Box::pin(async move {
            let key_ty = match Applied::of(source.ty.unwrap(), &self.applied) {
                Some(Applied::Map(k, _)) => k,
                _ => unreachable!(),
            };
            let Value::Map(map) = self.eval(source, env).await? else {
                unreachable!()
            };
            for (path, value) in &map.entries {
                let key_value = match path.as_slice() {
                    [maps::Component::Text(text)] => Value::String(text.clone()),
                    [maps::Component::Bytes(bytes)] => Value::Bytes(bytes.clone()),
                    [maps::Component::Integer(n)] => match key_ty {
                        Type::Int => Value::Int(*n),
                        Type::I32 => Value::I32(*n as i32),
                        Type::U32 => Value::U32(*n as u32),
                        _ => unreachable!("checked integer map key"),
                    },
                    [maps::Component::Bool(b)] => Value::Bool(*b),
                    [maps::Component::Instance(p)] => Value::Engine(p.0.clone()),
                    [maps::Component::Tag(t)] => {
                        let Type::Nominal(id) = key_ty else {
                            unreachable!()
                        };
                        self.model_nominal(&self.declarations[id], Some(t.clone()), Vec::new())
                    }
                    _ => unreachable!("checked flat map key"),
                };
                let bindings = [(key, key_value), (item, value.clone())];
                if self.iteration(bindings, body, env).await? {
                    break;
                }
            }
            Ok(())
        })
    }

    pub(super) fn iterate_set<'a>(
        &'a self,
        item: &'a Name,
        source: &'a Expr,
        body: &'a Block,
        paths: Option<&'a maps::KeyPaths>,
        env: &'a Env,
    ) -> Evaluation<'a, ()> {
        Box::pin(async move {
            let Value::Set(set) = self.eval(source, env).await? else {
                unreachable!()
            };
            let mut items = set.members().to_vec();
            if let Some(paths) = paths {
                let mut keyed: Vec<(Vec<maps::Component>, Value)> = items
                    .into_iter()
                    .map(|v| (Self::key_components(&v, paths), v))
                    .collect();
                keyed.sort_by(|a, b| a.0.cmp(&b.0));
                items = keyed.into_iter().map(|(_, v)| v).collect();
            } else {
                items.sort_by(|a, b| a.cmp_scalar(b).unwrap_or(std::cmp::Ordering::Equal));
            }
            for value in items {
                if self.iteration([(item, value)], body, env).await? {
                    break;
                }
            }
            Ok(())
        })
    }

    pub(super) async fn iteration<const N: usize>(
        &self,
        bindings: [(&Name, Value); N],
        body: &Block,
        env: &Env,
    ) -> Eval<bool> {
        let mut inner = env.clone();
        for (name, value) in bindings {
            inner.insert(name.text.clone(), value);
        }
        match self.eval_block(body, inner).await {
            Ok(_) => Ok(false),
            Err(Exit::Loop(stop)) => Ok(stop),
            Err(failure) => Err(failure),
        }
    }

    pub(super) async fn call_env(&self, f: &Function, mut env: Env) -> Eval<Value> {
        env.source.clone_from(&f.source);
        for (name, ty) in &f.params {
            if *ty == Type::Owner(OwnerKind::Connection) && !env.scopes.contains_key(&name.text) {
                let Value::ChannelToken(token) = env.slots[&name.text].read() else {
                    unreachable!()
                };
                let owner = token.0.move_handle();
                env.incoming.push(owner.clone());
                env.scopes.insert(name.text.clone(), owner);
            }
            if matches!(ty, Type::Nominal(_)) {
                if let Value::ChannelToken(token) = env.slots[&name.text].read() {
                    let owner = token.0.move_handle();
                    env.incoming.push(owner.clone());
                    env.insert(
                        name.text.clone(),
                        Value::ChannelToken(channel::Token(owner)),
                    );
                }
            }
            if matches!(Applied::of(*ty,&self.applied),Some(Applied::Endpoint(kind,_,one)) if kind!=channels::Kind::Sender || one)
            {
                let moved = env.endpoint(name).move_owner();
                env.incoming.push(Scope::endpoint(moved.clone()));
                env.channels.insert(name.text.clone(), moved);
            }
        }
        if f.checked_entry || env.replay == Replay::Callee {
            for clause in &f.requires {
                if self
                    .eval(clause, &env)
                    .await
                    .map_err(|exit| exit.diagnostic().at(&f.source))?
                    != Value::Bool(true)
                {
                    return Err(error("R0003", clause.span, "precondition false")
                        .at(&f.source)
                        .into());
                }
            }
        }
        let mut post = (env.checked_caller && f.checked_return).then(|| env.clone());
        env.checked_caller = f.checked_entry;
        if let Some(post) = &mut post {
            for (name, value) in env.capture_entries(f) {
                post.insert(name, value);
            }
        }
        let result = match self.eval_block(&f.body, env).await {
            Ok(value) => Ok(value.unwrap_or(Value::Unit)),
            Err(Exit::Propagate(payload)) => Ok(self.variant_value(f.result, "Err", Some(payload))),
            Err(Exit::Return(val)) => Ok(val),
            Err(Exit::Diagnostic(d)) => Err(d.at(&f.source).into()),
            Err(Exit::Failure(d)) => Err(Exit::Failure(d.at(&f.source))),
            Err(e @ (Exit::Cancelled | Exit::Loop(_))) => Err(e),
        }?;
        if let Some(mut post) = post {
            post.insert("result".into(), result.clone());
            for clause in &f.ensures {
                if self
                    .eval(clause, &post)
                    .await
                    .map_err(|e| e.diagnostic().at(&f.source))?
                    != Value::Bool(true)
                {
                    return Err(error("R0006", clause.span, "postcondition false")
                        .at(&f.source)
                        .into());
                }
            }
        }
        Ok(result)
    }
    pub(super) async fn map_key(
        &self,
        expr: &Expr,
        paths: &maps::KeyPaths,
        env: &Env,
    ) -> Eval<Vec<maps::Component>> {
        let key = self.eval(expr, env).await?;
        Ok(Self::key_components(&key, paths))
    }

    pub(crate) fn key_components(key: &Value, paths: &maps::KeyPaths) -> Vec<maps::Component> {
        let mut components = Vec::new();
        for (fields, tag) in paths.leaves() {
            let mut value = key;
            for field in fields {
                let Value::Aggregate(v) = value else {
                    unreachable!()
                };
                value = &v.fields.iter().find(|f| f.0 == *field).unwrap().1;
            }
            components.push(match value {
                Value::Engine(player) => {
                    maps::Component::Instance(maps::InstanceKey(player.clone()))
                }
                Value::Aggregate(v) if tag => maps::Component::Tag(v.tag.clone().unwrap()),
                Value::Int(n) => maps::Component::Integer(*n),
                Value::I32(n) => maps::Component::Integer((*n).into()),
                Value::U32(n) => maps::Component::Integer((*n).into()),
                Value::String(s) => maps::Component::Text(s.clone()),
                Value::Bytes(b) => maps::Component::Bytes(b.clone()),
                Value::Bool(b) => maps::Component::Bool(*b),
                _ => unreachable!(),
            });
        }
        if components.is_empty() {
            components.push(maps::Component::Bool(true));
        }
        components
    }

    pub(super) fn eval_block<'a>(
        &'a self,
        b: &'a Block,
        env: Env,
    ) -> impl std::future::Future<Output = Eval<Option<Value>>> + 'a {
        poll_with_stack(Box::pin(scheduler::block(self, b, env)))
    }

    pub(super) async fn eval_statements<'a>(
        &self,
        b: &'a Block,
        env: &mut Env,
        actions: &mut Actions<'a>,
    ) -> Eval<Option<Value>> {
        self.charge_model_work(None, b.span)?;
        for stmt in &b.statements {
            match stmt {
                Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                    let v = self.eval(e, env).await?;
                    if e.ty == Some(Type::Owner(OwnerKind::Connection)) {
                        let Value::ChannelToken(token) = v else {
                            unreachable!()
                        };
                        env.scopes.insert(n.text.clone(), token.0.clone());
                        actions.owners.push(token.0);
                    } else {
                        env.insert(n.text.clone(), v);
                    }
                }
                Statement::LetTuple(names, e) => {
                    let Value::Aggregate(v) = self.eval(e, env).await? else {
                        unreachable!()
                    };
                    for (i, n) in names.iter().enumerate() {
                        if n.text != "_" {
                            env.insert(n.text.clone(), v.fields[i].1.clone());
                        }
                    }
                }
                Statement::UnpackRecord(_, fields, source) => {
                    let Value::ChannelToken(record) = env.slots[&source.text].read() else {
                        unreachable!()
                    };
                    for (field, n) in fields {
                        match record.0.field(&field.text) {
                            Value::ChannelToken(t) => {
                                env.scopes.insert(n.text.clone(), t.0);
                            }
                            Value::Sender(s) => {
                                env.channels.insert(n.text.clone(), s.channel);
                            }
                            v => env.insert(n.text.clone(), v),
                        }
                    }
                }
                Statement::ForOwnerMap(key, item, src, body) => {
                    let Value::ChannelToken(map) = env.slots[&src.text].read() else {
                        unreachable!()
                    };
                    let entries = map.0.drain_entries();
                    for (_, v) in &entries {
                        channel::track_payload(v, &mut actions.owners);
                    }
                    for (k, v) in entries {
                        let mut inner = env.clone();
                        if let Some(key) = key {
                            inner.insert(key.text.clone(), k);
                        }
                        inner.insert(item.text.clone(), v);
                        self.eval_block(body, inner).await?;
                    }
                }
                Statement::DrainOwnerMap(n, src) => {
                    let Value::ChannelToken(map) = env.slots[&src.text].read() else {
                        unreachable!()
                    };
                    let values: Vec<_> =
                        map.0.drain_entries().into_iter().map(|(_, v)| v).collect();
                    for v in &values {
                        channel::track_payload(v, &mut actions.owners);
                    }
                    env.drained.insert(n.text.clone(), values);
                }
                Statement::MoveOwner(new, old) => {
                    env.scopes
                        .insert(new.text.clone(), env.scopes[&old.text].clone());
                }
                Statement::Own(parent, child) => {
                    let child = &env.scopes[&child.text];
                    if let Some(owner) = env.scopes.get(&parent.text) {
                        owner.transfer(child, parent.span)?
                    } else if let Value::SourceTask(handle) = env.slots[&parent.text].read() {
                        if let Some(owner) = handle.live_scope() {
                            owner.transfer(child, parent.span)?
                        } else {
                            child.drain(self, &env.task, true).await?;
                        }
                    } else {
                        return Err(error(
                            "E0301",
                            parent.span,
                            "AppScope requires a linked place",
                        )
                        .into());
                    }
                }
                Statement::PassOwner(op, n) => {
                    let owner = &env.scopes[&n.text];
                    if op.text == "dispose" {
                        owner.drain(self, &env.task, true).await?;
                    } else {
                        let f = self
                            .functions
                            .iter()
                            .find(|f| f.name.text == op.text)
                            .unwrap();
                        let mut frame = env.callee();
                        frame.incoming.push(owner.clone());
                        frame
                            .scopes
                            .insert(f.params[0].0.text.clone(), owner.clone());
                        self.call_env(f, frame).await?;
                    }
                }
                Statement::Channel(tx, rx, _, one) => {
                    let (sender, receiver) = channel::Channel::pair(*one);
                    if *one {
                        actions.owners.push(Scope::endpoint(sender.clone()));
                    }
                    actions.owners.push(Scope::endpoint(receiver.clone()));
                    env.channels.insert(tx.text.clone(), sender);
                    env.channels.insert(rx.text.clone(), receiver);
                }
                Statement::MoveEndpoint(n, src) => {
                    let moved = env.endpoint(src).move_owner();
                    actions.owners.push(Scope::endpoint(moved.clone()));
                    env.channels.insert(n.text.clone(), moved);
                }
                Statement::SenderCopy(n, src) => {
                    env.channels.insert(n.text.clone(), env.endpoint(src));
                }
                Statement::PayloadLet(n, e) => {
                    let value = self.eval(e, env).await?;
                    channel::track_payload(&value, &mut actions.owners);
                    env.insert(n.text.clone(), value);
                }
                Statement::FinishQueue(n, src, resource) => {
                    let values = env.endpoint(src).finish();
                    if *resource {
                        for value in &values {
                            channel::track_payload(value, &mut actions.owners);
                        }
                    }
                    env.drained.insert(n.text.clone(), values);
                }
                Statement::ForMap(key, item, source, body) => {
                    self.iterate_map(key, item, source, body, env).await?;
                }
                Statement::ForSet(n, source, body, paths) => {
                    self.iterate_set(n, source, body, paths.as_ref(), env)
                        .await?;
                }
                Statement::ForArray(n, source, body) => {
                    let Value::Array(items) = self.eval(source, env).await? else {
                        unreachable!()
                    };
                    for item in items {
                        if self.iteration([(n, item)], body, env).await? {
                            break;
                        }
                    }
                }
                Statement::ForRange(n, first, end, body) => {
                    let Value::Int(first) = self.eval(first, env).await? else {
                        unreachable!()
                    };
                    let Value::Int(end) = self.eval(end, env).await? else {
                        unreachable!()
                    };
                    for i in first..end {
                        if self.iteration([(n, Value::Int(i))], body, env).await? {
                            break;
                        }
                    }
                }
                Statement::WhileBounded(cond, bound, body) => {
                    let Value::Int(limit) = self.eval(bound, env).await? else {
                        unreachable!()
                    };
                    for _ in 0..limit.max(0) {
                        if self.eval(cond, env).await? != Value::Bool(true) {
                            break;
                        }
                        if self.iteration([], body, env).await? {
                            break;
                        }
                    }
                }
                Statement::ForReceiver(n, src, body) => {
                    let receiver = env.endpoint(src).move_owner();
                    actions.owners.push(Scope::endpoint(receiver.clone()));
                    while let Some(item) = receiver.receive(&env.task, src.span).await? {
                        let mut inner = env.clone();
                        channel::track_payload(&item, &mut inner.incoming);
                        inner.insert(n.text.clone(), item);
                        match self.eval_block(body, inner).await {
                            Ok(_) | Err(Exit::Loop(false)) => {}
                            Err(Exit::Loop(true)) => break,
                            Err(failure) => return Err(failure),
                        }
                    }
                    receiver.drop_owner(self, &env.task).await?;
                }
                Statement::ForDrained(n, src, body) => {
                    for item in env.drained.remove(&src.text).unwrap() {
                        let mut inner = env.clone();
                        inner.insert(n.text.clone(), item);
                        self.eval_block(body, inner).await?;
                    }
                }
                Statement::OpenScope(n, _, cleanup) => {
                    let mut fields = Vec::new();
                    if let Some((name, args)) = cleanup {
                        for arg in args {
                            fields.push(self.eval(arg, env).await?);
                        }
                        self.resource_counts
                            .borrow_mut()
                            .entry(name.text.clone())
                            .or_default()
                            .acquired += 1;
                    }
                    let scope = Scope::token(cleanup.as_ref().map(|(name, _)| name), fields);
                    env.scopes.insert(n.text.clone(), scope.clone());
                    actions.owners.push(scope);
                }
                Statement::Group {
                    race,
                    arms,
                    bindings,
                    types,
                    ..
                } => {
                    let values = Scope::group(self, env, *race, arms).await?;
                    for ((name, ty), value) in bindings.iter().zip(types).zip(values) {
                        channel::track_payload(&value, &mut actions.owners);
                        if matches!(ty, Type::Owner(_)) {
                            let Value::ChannelToken(token) = value else {
                                unreachable!()
                            };
                            env.scopes.insert(name.text.clone(), token.0);
                        } else {
                            env.insert(name.text.clone(), value);
                        }
                    }
                }
                Statement::Branch(n, body, moved) | Statement::Spawn(n, body, moved) => {
                    env.scopes[&n.text].spawn(n.span, body, env, moved)?
                }
                Statement::Drain(n, cancel) => {
                    env.scopes[&n.text].drain(self, &env.task, *cancel).await?
                }
                Statement::Defer(_, body, true) => actions.defers.push((body, env.clone())),
                Statement::Defer(_, body, false) => {
                    actions.owners.push(Scope::lexical_deinit(body, env));
                }
                Statement::MapSet(place, key, value, paths) => {
                    let k = self.map_key(key, paths, env).await?;
                    let v = self.eval(value, env).await?;
                    env.slot(place).update(|slot| {
                        let Value::Map(map) = slot else {
                            unreachable!()
                        };
                        Rc::make_mut(map).entries.insert(k, v);
                    });
                }
                Statement::MapRemove(place, key, paths) => {
                    let k = self.map_key(key, paths, env).await?;
                    env.slot(place).update(|slot| {
                        let Value::Map(map) = slot else {
                            unreachable!()
                        };
                        Rc::make_mut(map).entries.remove(&k);
                    });
                }
                Statement::IndexSet(..) => unreachable!("index writes are lowered during checking"),
                Statement::ArraySet(place, index, value) => {
                    let Value::Int(idx) = self.eval(index, env).await? else {
                        unreachable!()
                    };
                    let val = self.eval(value, env).await?;
                    let mut out_of_bounds = false;
                    env.slot(place).update(|slot| {
                        let Value::Array(items) = slot else {
                            unreachable!()
                        };
                        match usize::try_from(idx).ok().filter(|&i| i < items.len()) {
                            Some(i) => items[i] = val,
                            None => out_of_bounds = true,
                        }
                    });
                    if out_of_bounds {
                        return Err(error("R0001", index.span, "array index out of bounds").into());
                    }
                }
                Statement::If(binding, c, a, b) => {
                    let (success, scope) = self.select(binding.as_ref(), c, env).await?;
                    self.eval_block(if success { a } else { b }, scope).await?;
                }
                Statement::Assign(n, e) => {
                    let v = self.eval(e, env).await?;
                    env.slot(n).write(v);
                }
                Statement::Discard(e) => {
                    self.eval(e, env).await?;
                }
                Statement::Assert(e) => {
                    if self.eval(e, env).await? == Value::Bool(false) {
                        return Err(error("R0002", e.span, "assertion failed").into());
                    }
                }
            }
        }
        match &b.value {
            Some(e) => Ok(Some(self.eval(e, env).await?)),
            None => Ok(None),
        }
    }
}
