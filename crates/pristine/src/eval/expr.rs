use super::*;

impl Module {
    pub(crate) fn eval_clause(&self, e: &Expr, bindings: HashMap<String, Value>) -> Result<Value> {
        let env: Env = bindings.into_iter().collect();
        env.task
            .run(self, self.eval(e, &env))
            .map_err(Exit::diagnostic)
    }

    pub(super) async fn select(&self, binding: Option<&Name>, c: &Expr, env: &Env) -> Eval<(bool, Env)> {
        let mut scope = env.clone();
        let yes = if let Some(n) = binding {
            if let Some(v) = self.attempt(c, env).await? {
                scope.insert(n.text.clone(), v);
                true
            } else {
                false
            }
        } else {
            self.eval(c, env).await? == Value::Bool(true)
        };
        Ok((yes, scope))
    }

    pub(super) async fn attempt(&self, e: &Expr, env: &Env) -> Eval<Option<Value>> {
        match self.eval(e, env).await {
            Ok(v) => Ok(Some(v)),
            Err(Exit::Failure(_)) => Ok(None),
            Err(d) => Err(d),
        }
    }

    pub(super) fn eval<'a>(&'a self, e: &'a Expr, env: &'a Env) -> Evaluation<'a, Value> {
        Box::pin(self.eval_expr(e, env))
    }

    pub(super) async fn eval_args(&self, args: &[Expr], env: &Env) -> Eval<Vec<Value>> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(arg, env).await?);
        }
        Ok(values)
    }

    pub(super) async fn eval_expr(&self, e: &Expr, env: &Env) -> Eval<Value> {
        use Value::{Bool, Int};
        Ok(match &e.kind {
            ExprKind::ReleaseRecord(n) => {
                let Value::ChannelToken(t) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                t.0.drain(self, &env.task, true).await?;
                Value::Unit
            }
            ExprKind::MoveRecord(n) => {
                let Value::ChannelToken(record) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                Value::ChannelToken(channel::Token(record.0.move_handle()))
            }
            ExprKind::MoveField(n) => match e.ty.unwrap() {
                Type::Owner(_) => {
                    Value::ChannelToken(channel::Token(env.scopes[&n.text].move_handle()))
                }
                ty => Value::Sender(channel::Sender {
                    channel: env.endpoint(n).move_owner(),
                    module: self.identity.clone(),
                    ty,
                }),
            },
            ExprKind::PackRecord(ty, fields) => {
                // Evaluate expressions that can fail while all source cleanup tickets are live.
                let mut values = Vec::new();
                for (n, arg) in fields {
                    if !matches!(arg.kind, ExprKind::MoveField(_)) {
                        values.push((n.text.clone(), self.eval(arg, env).await?));
                    }
                }
                for (n, arg) in fields {
                    if matches!(arg.kind, ExprKind::MoveField(_)) {
                        values.push((n.text.clone(), self.eval(arg, env).await?));
                    }
                }
                Value::ChannelToken(channel::Token(Scope::record(
                    *ty,
                    self.identity.clone(),
                    values,
                )))
            }
            ExprKind::OwnerMapContains(n, key, paths) => {
                let key = self.map_key(key, paths, env).await?;
                let Value::ChannelToken(map) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                Value::Bool(map.0.contains_key(&key))
            }
            ExprKind::OwnerMapNew => Value::ChannelToken(channel::Token(Scope::default())),
            ExprKind::OwnerMapOp(n, op, key, paths, value, limit) => {
                let raw = self.eval(key, env).await?;
                let key = Self::key_components(&raw, paths);
                let limit = if let Some(limit) = limit {
                    let Value::Int(n) = self.eval(limit, env).await? else {
                        unreachable!()
                    };
                    Some(n)
                } else {
                    None
                };
                let value = if let Some(input) = value {
                    Some(self.eval(input, env).await?)
                } else {
                    None
                };
                let Value::ChannelToken(map) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                let result = map.0.map_edit(key, raw, value, limit);
                let ty = e.ty.unwrap();
                if *op == maps::OwnerOp::TryInsert {
                    if result.is_some() {
                        self.variant_value(ty, "Err", result)
                    } else {
                        self.variant_value(ty, "Ok", Some(Value::Unit))
                    }
                } else {
                    self.option_value(ty, result)
                }
            }
            ExprKind::CheckedPayload(inner) => self.eval(inner, env).await?,
            ExprKind::TransferredToken(tx,n) => {
                let owner=if let Some(source)=env.scopes.get(&n.text){source.clone()} else{
                    let Value::ChannelToken(token)=env.slots[&n.text].read() else{unreachable!()};
                    token.0
                };
                env.endpoint(tx).transfer(&owner)
            }
            ExprKind::ClosePayload(n) => {
                let Value::ChannelToken(token) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                token.0.drain(self, &env.task, true).await?;
                Value::Unit
            }
            ExprKind::ChannelArg(n) => Value::Sender(channel::Sender {
                channel: env.endpoint(n),
                module: self.identity.clone(),
                ty: e.ty.unwrap(),
            }),
            ExprKind::ChannelOp(n, op, args) => {
                let channel = env.endpoint(n);
                let ty = e.ty.unwrap();
                match op {
                    channels::Op::Dispose => {
                        channel.dispose();
                        Value::Unit
                    }
                    channels::Op::Finish => self.option_value(ty, channel.finish().pop()),
                    channels::Op::Receive => {
                        self.option_value(ty, channel.receive(&env.task).await?)
                    }
                    channels::Op::Send => match channel.send(self.eval(&args[0], env).await?) {
                        Ok(()) => self.variant_value(ty, "Ok", Some(Value::Unit)),
                        Err(value) => self.variant_value(ty, "Err", Some(value)),
                    },
                }
            }
            ExprKind::RemoteEvent(name, _, remote::Op::SendTo, args) => {
                let Value::Engine(player) = self.eval(&args[0], env).await? else { unreachable!() };
                let value = self.eval(&args[1], env).await?;
                let data = self.encode_remote(&name.text, &value).map_err(|why| error("R0025",e.span,why))?;
                self.remote_targets.borrow_mut().push((name.text.clone(), player, data));
                Value::Unit
            }
            ExprKind::RemoteEvent(name, _, _, args) => {
                let key = Name {text: format!("$remote.{}",name.text), span: name.span};
                self.signal(&key, SignalOp::Connect, args, env).await?
            }
            ExprKind::RemoteSend(name, _, payload) => {
                let value = self.eval(payload, env).await?;
                let data = self.encode_remote(&name.text, &value).map_err(|why| error("R0025",e.span,why))?;
                self.remote_outbox.borrow_mut().push((name.text.clone(), data));
                Value::Unit
            }
            ExprKind::ProfileScope(label, body) => {
                let Value::String(label) = self.eval(label, env).await? else { unreachable!() };
                self.profile_events.borrow_mut().push(("begin".into(), label.clone()));
                let result = self.eval(body, env).await;
                self.profile_events.borrow_mut().push(("end".into(), label));
                result?
            }
            ExprKind::Sleep(seconds) => {
                let duration = match self.eval(seconds, env).await? {
                    Int(n) => n as f64,
                    Value::Number(n) => n,
                    _ => unreachable!(),
                };
                if duration < 0.0 { return Err(error("R0002", e.span, "negative sleep").into()); }
                env.task.sleep(duration).await?;
                self.model_services.borrow_mut().clock_seconds += duration;
                if self.has_spatial { self.model_frame_event(env).await?; }
                Value::Unit
            }
            ExprKind::LoopExit(stop) => return Err(Exit::Loop(*stop)),
            ExprKind::Return(arg) => {
                let val = match arg {
                    Some(a) => self.eval(a, env).await?,
                    None => Value::Unit,
                };
                return Err(Exit::Return(val));
            }
            ExprKind::UiBuilder => return Err(error("E0301", e.span, "UI requires the Luau client runtime").into()),
            ExprKind::Unit => Value::Unit,
            ExprKind::FunctionValue(n) => Value::Callable(Arc::new(FunctionValue {
                module: self.identity.clone(),
                symbol: n.text.clone(),
                ty: e.ty.unwrap(),
            })),
            ExprKind::Rebind(base) => match self.eval(base, env).await? {
                Value::Callable(mut target) => {
                    Arc::make_mut(&mut target).ty = e.ty.unwrap();
                    Value::Callable(target)
                }
                Value::Closure(mut target) => {
                    Rc::make_mut(&mut target).ty = e.ty.unwrap();
                    Value::Closure(target)
                }
                _ => unreachable!(),
            },
            ExprKind::InoutTransform(_) => unreachable!(),
            ExprKind::Atom(_, value) => self.atom(e.ty.unwrap(), self.eval(value, env).await?),
            ExprKind::EmptySet => self.empty_set(e.ty.unwrap()),
            ExprKind::Transform(..) => unreachable!(),
            ExprKind::Method(base, op, args) if matches!(Applied::of(base.ty.unwrap(), &self.applied), Some(Applied::Atom(_) | Applied::Set(_))) =>
                self.shared_method(base, op, args, env).await?,
            ExprKind::Method(base, op, args) if matches!(Applied::of(base.ty.unwrap(), &self.applied), Some(Applied::Array(_))) => {
                let Value::Array(items) = self.eval(base, env).await? else { unreachable!() };
                let values = self.eval_args(args, env).await?;
                match (op.text.as_str(), values.as_slice()) {
                    ("len", []) => Value::Int(items.len() as i64),
                    ("get", [Value::Int(i)]) => {
                        let found = usize::try_from(*i).ok().and_then(|idx| items.get(idx).cloned());
                        self.option_value(e.ty.unwrap(), found)
                    }
                    ("push", [item]) => {
                        let mut out = items;
                        out.push(item.clone());
                        Value::Array(out)
                    }
                    ("concat", [Value::Array(other)]) => {
                        let mut out = items;
                        out.extend(other.iter().cloned());
                        Value::Array(out)
                    }
                    ("slice", [Value::Int(start), Value::Int(end)]) => {
                        let len = items.len() as i64;
                        let lo = (*start).clamp(0, len) as usize;
                        let hi = (*end).clamp(0, len) as usize;
                        let out = if lo < hi { items[lo..hi].to_vec() } else { Vec::new() };
                        Value::Array(out)
                    }
                    ("set", [Value::Int(idx), val]) => {
                        let updated = usize::try_from(*idx)
                            .ok()
                            .filter(|&i| i < items.len())
                            .map(|i| {
                                let mut copy = items;
                                copy[i] = val.clone();
                                Value::Array(copy)
                            });
                        self.option_value(e.ty.unwrap(), updated)
                    }
                    ("sort", []) => {
                        let mut sorted = items;
                        sorted.sort_by(|a, b| match (a, b) {
                            (Value::Int(x), Value::Int(y)) => x.cmp(y),
                            (Value::U32(x), Value::U32(y)) => x.cmp(y),
                            (Value::I32(x), Value::I32(y)) => x.cmp(y),
                            (Value::Number(x), Value::Number(y)) => x.total_cmp(y),
                            (Value::String(x), Value::String(y)) => x.cmp(y),
                            (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
                            _ => unreachable!("checked sortable scalar"),
                        });
                        Value::Array(sorted)
                    }
                    ("sort_by", [cmp]) => {
                        let n = items.len();
                        if n <= 1 {
                            Value::Array(items)
                        } else {
                            let mut src = items;
                            let mut width = 1usize;
                            while width < n {
                                let mut dst = Vec::with_capacity(n);
                                let mut left = 0usize;
                                while left < n {
                                    let mid = (left + width).min(n);
                                    let right = (left + 2 * width).min(n);
                                    let mut i = left;
                                    let mut j = mid;
                                    while i < mid && j < right {
                                        let Value::Int(ord) = self
                                            .call_value(
                                                cmp.clone(),
                                                &[src[i].clone(), src[j].clone()],
                                                env,
                                            )
                                            .await?
                                        else {
                                            unreachable!("checked int comparator")
                                        };
                                        if ord <= 0 {
                                            dst.push(src[i].clone());
                                            i += 1;
                                        } else {
                                            dst.push(src[j].clone());
                                            j += 1;
                                        }
                                    }
                                    while i < mid {
                                        dst.push(src[i].clone());
                                        i += 1;
                                    }
                                    while j < right {
                                        dst.push(src[j].clone());
                                        j += 1;
                                    }
                                    left += 2 * width;
                                }
                                src = dst;
                                width *= 2;
                            }
                            Value::Array(src)
                        }
                    }
                    _ => unreachable!("checked Array method"),
                }
            }
            ExprKind::Method(base, op, _) if op.text == "len" && matches!(Applied::of(base.ty.unwrap(), &self.applied), Some(Applied::Map(..))) => {
                let Value::Map(m) = self.eval(base, env).await? else { unreachable!() };
                Value::Int(m.entries.len() as i64)
            }
            ExprKind::Invoke(base, args) | ExprKind::Method(base, _, args) => {
                let target = self.eval(base, env).await?;
                let values = self.eval_args(args, env).await?;
                self.call_value(target, &values, env).await?
            }
            ExprKind::Signal(name, op, _, args) => {
                self.signal(name, *op, args, env).await?
            }
            ExprKind::ExtractOption(base) => {
                let Value::Aggregate(v) = self.eval(base, env).await? else {
                    unreachable!()
                };
                v.fields
                    .first()
                    .map(|(_, x)| x.clone())
                    .ok_or_else(|| Exit::Failure(error(failure::FAILED, e.span, "absent option")))?
            }
            ExprKind::EmptyMap => Value::Map(Rc::new(maps::MapValue {
                ty: e.ty.unwrap(),
                module: self.identity.clone(),
                entries: Default::default(),
            })),
            ExprKind::MapGet(base, key, paths) => {
                let Value::Map(m) = self.eval(base, env).await? else {
                    unreachable!()
                };
                let k = self.map_key(key, paths, env).await?;
                m.entries.get(&k).cloned().ok_or_else(|| {
                    Exit::Failure(error(failure::FAILED, e.span, "missing map key"))
                })?
            }
            ExprKind::MapOptionGet(base, key, paths) => {
                let Value::Map(m) = self.eval(base, env).await? else {
                    unreachable!()
                };
                let k = self.map_key(key, paths, env).await?;
                self.option_value(e.ty.unwrap(), m.entries.get(&k).cloned())
            }
            ExprKind::MapContains(base, key, paths) => {
                let Value::Map(m) = self.eval(base, env).await? else {
                    unreachable!()
                };
                let k = self.map_key(key, paths, env).await?;
                Value::Bool(m.entries.contains_key(&k))
            }
            ExprKind::ArrayGet(base, index) => {
                let Value::Array(items) = self.eval(base, env).await? else {
                    unreachable!()
                };
                let Value::Int(i) = self.eval(index, env).await? else {
                    unreachable!()
                };
                usize::try_from(i)
                    .ok()
                    .and_then(|idx| items.get(idx).cloned())
                    .ok_or_else(|| {
                        Exit::Failure(error(failure::FAILED, e.span, "array index out of bounds"))
                    })?
            }
            ExprKind::Tuple(items) => self.tuple_value(e.ty.unwrap(), self.eval_args(items, env).await?),
            ExprKind::Variant(n, args) => {
                let payload = match args.first() {
                    Some(arg) => Some(self.eval(arg, env).await?),
                    None => None,
                };
                if matches!(n.text.as_str(), "None" | "Some") {
                    self.option_value(e.ty.unwrap(), payload)
                } else {
                    self.variant_value(e.ty.unwrap(), &n.text, payload)
                }
            }
            ExprKind::Try(arg) => {
                let Value::Aggregate(v) = self.eval(arg, env).await? else {
                    unreachable!()
                };
                let payload = v.fields[0].1.clone();
                if v.tag.as_deref() == Some("Err") {
                    return Err(Exit::Propagate(payload));
                }
                payload
            }
            ExprKind::Int(n) => match e.ty.unwrap() {
                Type::Int => Int(*n),
                Type::Number | Type::Refined(_) => Value::Number(*n as f64),
                Type::U32 => Value::U32(*n as u32),
                Type::I32 => Value::I32(*n as i32),
                Type::Spatial(_) | Type::Ui(_) | Type::Realm(_) | Type::Owner(_) | Type::Engine(_)
                | Type::Unit
                | Type::String | Type::Bytes | Type::Asset(_)
                | Type::Param(_)
                | Type::Bool
                | Type::Nominal(_)
                | Type::Applied(_) => {
                    unreachable!()
                }
            },
            ExprKind::ConstructionBound(bounds, field, arg) => {
                let v = self.eval(arg, env).await?.into_number();
                if !bounds.contains(v) {
                    return Err(error("R0002", e.span, format!("constructor field {field} outside refinement interval")).into());
                }
                Value::Number(v)
            }
            ExprKind::Construct(t, v, args, base) => Value::Aggregate(Rc::new(Aggregate {
                module: self.identity.clone(),
                name: if let Type::Nominal(id) = t {
                    self.declarations[*id].name.text.clone()
                } else {
                    unreachable!()
                },
                ty: *t,
                tag: v.as_ref().map(|n| n.text.clone()),
                fields: {
                    let mut fields = Vec::with_capacity(args.len());
                    for (i, (name, expr)) in args.iter().enumerate() {
                        fields.push((
                            name.as_ref()
                                .map(|n| n.text.clone())
                                .unwrap_or_else(|| i.to_string()),
                            self.eval(expr, env).await?,
                        ));
                    }
                    if let Some(b) = base {
                        let Value::Aggregate(prior) = self.eval(b, env).await? else {
                            unreachable!()
                        };
                        for f in &prior.fields {
                            if !fields.iter().any(|(name, _)| name == &f.0) {
                                fields.push(f.clone());
                            }
                        }
                    }
                    if v.is_none() {
                        fields.sort_by(|a, b| a.0.cmp(&b.0));
                    }
                    fields
                },
            })),
            ExprKind::Field(base, n) => {
                let Value::Aggregate(v) = self.eval(base, env).await? else {
                    unreachable!()
                };
                v.fields.iter().find(|f| f.0 == n.text).unwrap().1.clone()
            }
            ExprKind::RobloxPropertyRead(base, class, prop) => {
                let receiver = self.eval(base, env).await?;
                self.model_property_read(*class, *prop, &receiver, e.span)
                    .map_err(Exit::Diagnostic)?
            }
            ExprKind::RobloxPropertyWrite(base, class, prop, value) => {
                let receiver = self.eval(base, env).await?;
                let val = self.eval(value, env).await?;
                self.model_property_write(*class, *prop, &receiver, &val, e.span)
                    .map_err(Exit::Diagnostic)?
            }
            ExprKind::Match(value, arms) => {
                let Value::Aggregate(v) = self.eval(value, env).await? else {
                    unreachable!()
                };
                let arm = arms
                    .iter()
                    .find(|a| a.variant.text == "_" || Some(&a.variant.text) == v.tag.as_ref())
                    .unwrap();
                let mut scope = env.clone();
                for (n, (_, val)) in arm.bindings.iter().zip(&v.fields) {
                    if n.text != "_" {
                        scope.insert(n.text.clone(), val.clone());
                    }
                }
                let clone_owner = if matches!(
                    value.kind,
                    ExprKind::Engine(engine::Operation::Clone, _)
                ) && arm.variant.text == "Some"
                {
                    v.fields.first().map(|(_, val)| val.clone())
                } else {
                    None
                };
                match self.eval_block(&arm.body, scope).await {
                    Ok(val) => val.unwrap(),
                    Err(exit) => {
                        if let Some(Value::Engine(owner)) = clone_owner {
                            if owner.is_owned() {
                                let _ = self.model_operation(
                                    engine::Operation::Dispose,
                                    &[Value::Engine(owner)],
                                    Type::Bool,
                                    e.span,
                                );
                            }
                        }
                        return Err(exit);
                    }
                }
            }
            ExprKind::JsonEncode(arg) => {
                let val = self.eval(arg, env).await?;
                let text = json_codec::encode_value(self, arg.ty.unwrap(), &val)
                    .map_err(|why| error("R0001", e.span, why))?;
                Value::String(text)
            }
            ExprKind::JsonDecode(target_ty, _, arg) => {
                let Value::String(src) = self.eval(arg, env).await? else { unreachable!() };
                match json_codec::decode_value(self, *target_ty, &src) {
                    Ok(val) => self.variant_value(e.ty.unwrap(), "Ok", Some(val)),
                    Err(msg) => self.variant_value(e.ty.unwrap(), "Err", Some(Value::String(msg))),
                }
            }
            ExprKind::StringOp(op, args) => op.apply(&self.eval_args(args, env).await?),
            ExprKind::NumericUnary(op, x) => match (op, self.eval(x, env).await?) {
                (numeric::Unary::Sin, Value::Number(n)) => Value::Number(n.sin()),
                (numeric::Unary::Cos, Value::Number(n)) => Value::Number(n.cos()),
                (numeric::Unary::Atan, Value::Number(n)) => Value::Number(n.atan()),
                (numeric::Unary::Rad, Value::Number(n)) => Value::Number(n.to_radians()),
                (numeric::Unary::LowU32, Value::Int(n)) => Value::U32(n as u32),
                (numeric::Unary::U32ToInt, Value::U32(n)) => Value::Int(n.into()),
                (numeric::Unary::LowI32, Value::Int(n)) => Value::I32(n as i32),
                (numeric::Unary::I32ToInt, Value::I32(n)) => Value::Int(n.into()),
                (numeric::Unary::ToNumber, Value::Int(n)) => Value::Number(n as f64),
                _ => unreachable!("checked numeric argument"),
            },
            ExprKind::MathOp(op, args) => {
                let values = self.eval_args(args, env).await?;
                match (op, values.as_slice()) {
                    (numeric::MathOp::Pi, []) => Value::Number(std::f64::consts::PI),
                    (numeric::MathOp::Abs, [Value::Int(x)]) => Value::Int(x.abs()),
                    (numeric::MathOp::Abs, [Value::Number(x)]) => Value::Number(x.abs()),
                    (numeric::MathOp::Sign, [Value::Int(x)]) => Value::Int(x.signum()),
                    (numeric::MathOp::Sign, [Value::Number(x)]) => Value::Number(if *x > 0.0 {
                        1.0
                    } else if *x < 0.0 {
                        -1.0
                    } else {
                        0.0
                    }),
                    (numeric::MathOp::Min, [Value::Int(a), Value::Int(b)]) => Value::Int((*a).min(*b)),
                    (numeric::MathOp::Min, [Value::Number(a), Value::Number(b)]) => {
                        Value::Number(a.min(*b))
                    }
                    (numeric::MathOp::Max, [Value::Int(a), Value::Int(b)]) => Value::Int((*a).max(*b)),
                    (numeric::MathOp::Max, [Value::Number(a), Value::Number(b)]) => {
                        Value::Number(a.max(*b))
                    }
                    (numeric::MathOp::Clamp, [Value::Int(x), Value::Int(lo), Value::Int(hi)]) => {
                        Value::Int((*x).max(*lo).min(*hi))
                    }
                    (
                        numeric::MathOp::Clamp,
                        [Value::Number(x), Value::Number(lo), Value::Number(hi)],
                    ) => Value::Number(x.max(*lo).min(*hi)),
                    (numeric::MathOp::Atan2, [Value::Number(y), Value::Number(x)]) => {
                        Value::Number(y.atan2(*x))
                    }
                    (
                        numeric::MathOp::Noise,
                        [Value::Number(x), Value::Number(y), Value::Number(z)],
                    ) => Value::Number(numeric::perlin_noise(*x, *y, *z)),
                    _ => unreachable!("checked math operation"),
                }
            }
            ExprKind::Number(n) => Value::Number(*n),
            ExprKind::Instantiate(..) => unreachable!(),
            ExprKind::Array(items) => Value::Array(self.eval_args(items, env).await?),
            ExprKind::ArrayRepeat(val, count) => {
                let v = self.eval(val, env).await?;
                let Value::Int(n) = self.eval(count, env).await? else {
                    unreachable!()
                };
                if n > 16_777_216 {
                    return Err(error("R0002", e.span, "array size exceeds runtime limit").into());
                }
                Value::Array(vec![v; n.max(0) as usize])
            }
            ExprKind::Parallel(op, args) => {
                let first = self.eval(&args[0], env).await?;
                let shared = if op.has_shared() {
                    Some(self.eval(&args[1], env).await?)
                } else {
                    None
                };
                let worker = self.eval(&args[args.len() - 1], env).await?;
                if op.is_map() {
                    let Value::Array(items) = first else {
                        unreachable!()
                    };
                    let mut out = Vec::with_capacity(items.len());
                    for item in items {
                        let call_args = match &shared {
                            Some(s) => vec![item, s.clone()],
                            None => vec![item],
                        };
                        out.push(self.call_value(worker.clone(), &call_args, env).await?);
                    }
                    Value::Array(out)
                } else {
                    let Value::Int(count) = first else {
                        unreachable!()
                    };
                    let n = count.max(0) as usize;
                    let mut out = Vec::with_capacity(n.min(4096));
                    for i in 0..n {
                        if i >= 16_777_216 {
                            return Err(error("R0002", e.span, "array size exceeds runtime limit").into());
                        }
                        let idx = Value::Int(i as i64);
                        let call_args = match &shared {
                            Some(s) => vec![idx, s.clone()],
                            None => vec![idx],
                        };
                        out.push(self.call_value(worker.clone(), &call_args, env).await?);
                    }
                    Value::Array(out)
                }
            }
            ExprKind::Scene(scene) => self.option_value(scene.result, self.model_scene.borrow().as_ref()
                .and_then(|root| root.lookup_scene(scene)).map(Value::Engine)),
            ExprKind::RobloxEnum(kind, code) => Value::Spatial(spatial::SpatialValue::Enum(*kind, *code)),
            ExprKind::Asset(_, _, uri) => Value::String(uri.clone()),
            ExprKind::String(s) => Value::String(s.clone()),
            ExprKind::Bool(b) => Bool(*b),
            ExprKind::Name(n) => env.slots[&n.text].read(),
            ExprKind::Inout(_) => unreachable!("checked only as call arguments"),
            ExprKind::Block(b) => self.eval_block(b, env.clone()).await?.unwrap(),
            ExprKind::OptionBlock(body) => {
                self.option_value(e.ty.unwrap(), self.attempt(body, env).await?)
            }
            ExprKind::Default(a, b) => match self.attempt(a, env).await? {
                Some(v) => v,
                None => self.eval(b, env).await?,
            },
            ExprKind::IfLet(n, init, a, b) => {
                let (yes, scope) = self.select(Some(n), init, env).await?;
                self.eval_block(if yes { a } else { b }, scope)
                    .await?
                    .unwrap()
            }
            ExprKind::Realm(RealmExpr::Spawner(n)) => {
                let Some(Type::Realm(RealmType::Spawner(mask))) = e.ty else { unreachable!() };
                env.scopes[&n.text].spawner(self, mask)
            }
            ExprKind::Realm(RealmExpr::Submit(owner, body, _, moved)) if matches!(owner.ty, Some(Type::Realm(RealmType::Spawner(_)))) => {
                let Value::SourceTask(handle) = self.eval(owner, env).await? else { unreachable!() };
                handle.submit(self, e.ty.unwrap(), body, env, moved)
            }
            ExprKind::Realm(RealmExpr::Submit(owner, body, _, moved)) if matches!(owner.ty, Some(Type::Owner(_))) => {
                let ExprKind::Name(n) = &owner.kind else { unreachable!() };
                env.scopes[&n.text].spawn_completion(self, e.ty.unwrap(), body, env, moved)?
            }
            ExprKind::Realm(RealmExpr::Dispose(work)) => {
                let Value::SourceTask(work) = self.eval(work, env).await? else { unreachable!() };
                work.dispose(self, &env.task).await?
            }
            ExprKind::Realm(RealmExpr::Await(completion)) => {
                let Value::SourceTask(completion) = self.eval(completion, env).await? else { unreachable!() };
                completion.observe(self, e.ty.unwrap(), &env.task).await
            }
            ExprKind::Realm(_) => return Err(error("E0301", e.span, "realm operations require a linked place").into()),
            ExprKind::EventHandler(..) => unreachable!("checked only as a Player event handler"),
            ExprKind::Closure(params, body) => {
                let captured = env
                    .slots
                    .iter()
                    .map(|(k, slot)| (k.clone(), slot.read()))
                    .collect();
                Value::Closure(Rc::new(ClosureValue {
                    id: NEXT_CLOSURE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                    module: self.identity.clone(),
                    params: params.clone(),
                    body: body.clone(),
                    captured,
                    channels: env.channels.clone(),
                    ty: e.ty.unwrap(),
                }))
            }
            ExprKind::Engine(op, args) if op.is_subscription() => {
                if op.is_client() {
                    return Err(error(
                        "E0301",
                        e.span,
                        format!("Engine.{} requires the Luau client runtime", op.name()),
                    )
                    .into());
                }
                match op {
                    engine::Operation::OnTouched
                    | engine::Operation::OnPromptTriggered
                    | engine::Operation::CharacterAdded => Value::Unit,
                    engine::Operation::MessagingSubscribe => {
                        self.variant_value(e.ty.unwrap(), "Ok", Some(Value::Unit))
                    }
                    _ => self.register_player_handler(*op, args, env, e.span).await?,
                }
            }
            ExprKind::Engine(engine::Operation::DatastoreUpdate, args) => {
                let Value::String(store) = self.eval(&args[0], env).await? else {
                    unreachable!()
                };
                let Value::String(key) = self.eval(&args[1], env).await? else {
                    unreachable!()
                };
                let ty = e.ty.unwrap();
                let Some(Applied::Result(opt_ty, _)) = Applied::of(ty, &self.applied) else {
                    unreachable!()
                };
                let current = self
                    .model_services
                    .borrow()
                    .datastores
                    .get(&(store.clone(), key.clone()))
                    .cloned()
                    .map(Value::String);
                let cur_opt = self.option_value(opt_ty, current);
                let next_val = if let ExprKind::Transform(param, body) = &args[2].kind {
                    let mut frame = env.clone();
                    frame.insert(param.text.clone(), cur_opt);
                    self.eval(body, &frame).await?
                } else {
                    let f = self.eval(&args[2], env).await?;
                    self.call_value(f, &[cur_opt], env).await?
                };
                let Value::Aggregate(agg) = &next_val else {
                    unreachable!()
                };
                if let Some((_, Value::String(s))) = agg.fields.first() {
                    self.model_services
                        .borrow_mut()
                        .datastores
                        .insert((store, key), s.clone());
                }
                self.variant_value(ty, "Ok", Some(next_val))
            }
            ExprKind::Engine(op, args) => {
                let args = self.eval_args(args, env).await?;
                if *op == engine::Operation::GetPlayers {self.model_snapshot_events(env).await?;}
                if *op == engine::Operation::WaitForChild {
                    env.task.engine_return(self, async {
                        let result = self.model_operation(*op, &args, e.ty.unwrap(), e.span)?;
                        if matches!(&result, Value::Aggregate(a) if a.tag.as_deref() == Some("None")) {
                            env.task.engine_timeout().await;
                        }
                        Ok(result)
                    }).await?
                } else { self.model_operation(*op, &args, e.ty.unwrap(), e.span)? }
            }
            ExprKind::Primitive(op, args) => {
                let args = self.eval_args(args, env).await?;
                op.apply(&args).ok_or_else(|| {
                    Exit::Failure(error(failure::FAILED, e.span, "operation failed"))
                })?
            }
            ExprKind::Call(n, args) | ExprKind::Bracket(n, args) => {
                let f = self
                    .functions
                    .iter()
                    .find(|f| f.name.text == n.text)
                    .unwrap();
                let mut frame = env.callee();
                for ((param, _), arg) in f.params.iter().zip(args) {
                    if let ExprKind::ChannelArg(n)=&arg.kind {
                        frame.channels.insert(param.text.clone(),env.endpoint(n));
                        continue;
                    }
                    let slot = if let ExprKind::Inout(place) = &arg.kind {
                        env.slot(place)
                    } else {
                        Slot::new(self.eval(arg, env).await?)
                    };
                    frame.slots.insert(param.text.clone(), slot);
                }
                self.call_env(f, frame).await.map_err(|exit| {
                    if !(env.replaying && env.checked_caller && f.checked_return) {
                        return exit;
                    }
                    // This proof uses only the callee's normal, release-checked return.
                    // A fault while evaluating the arguments above still belongs to the caller.
                    let cause = exit.diagnostic();
                    let origin = cause.source.as_ref().map(|s| s.path.display().to_string());
                    let message = format!(
                        "dependency returned no checked result ({} at {} bytes {}..{}): {}",
                        cause.code, origin.as_deref().unwrap_or(&n.text), cause.span.start,
                        cause.span.end, cause.message
                    );
                    Exit::Diagnostic(error("V0002", e.span, message).at(&env.source))
                })?
            }
            ExprKind::If(c, a, b) => self
                .eval_block(
                    if self.eval(c, env).await? == Bool(true) {
                        a
                    } else {
                        b
                    },
                    env.clone(),
                )
                .await?
                .unwrap(),
            ExprKind::Neg(a) => match self.eval(a, env).await? {
                Int(n) => Int(-n),
                Value::Number(n) => Value::Number(-n),
                Value::U32(n) => Value::U32(numeric::u32_sub(0, n)),
                Value::I32(n) => Value::I32(numeric::i32_sub(0, n)),
                Value::SourceTask(_) | Value::Callable(_) | Value::Closure(_)
                | Value::String(_) | Value::Bytes(_)
                | Value::Atom(_) | Value::Set(_) | Value::Map(_)
                | Value::Array(_)
                | Bool(_)
                | Value::Sender(_) | Value::ChannelToken(_) | Value::Spatial(_) | Value::Engine(_)
                | Value::Unit
                | Value::Aggregate(_) => unreachable!(),
            },
            ExprKind::BitNot(a) => match self.eval(a, env).await? {
                Value::I32(x) => Value::I32(!x),
                Value::U32(x) => Value::U32(!x),
                _ => unreachable!(),
            },
            ExprKind::Not(a) => Bool(self.eval(a, env).await? == Bool(false)),
            ExprKind::Bin(op, a, b) => {
                let x = self.eval(a, env).await?;
                if matches!(op, Op::And) && x == Bool(false)
                    || matches!(op, Op::Or) && x == Bool(true)
                {
                    return Ok(x);
                }
                let y = self.eval(b, env).await?;
                match op {
                    Op::Word(op) => x.word(*op, y),
                    Op::And | Op::Or => y,
                    Op::Eq => Bool(x == y),
                    Op::Ne => Bool(x != y),
                    Op::Lt | Op::Le | Op::Gt | Op::Ge => Bool(match (x, y) {
                        (Value::Bytes(a), Value::Bytes(b)) => compare(*op, a, b),
                        (a, b) => compare(*op, a.into_number(), b.into_number()),
                    }),
                    Op::Add | Op::Sub | Op::Mul | Op::Div => x.arithmetic(*op, y, e.span)?,
                }
            }
        })
    }
}
