use super::*;

impl Module {
    pub(crate) fn eval_clause(&self, e: &Expr, bindings: HashMap<String, Value>) -> Result<Value> {
        let mut env: Env = bindings.into_iter().collect();
        env.replay = Replay::Target;
        env.task
            .run(self, self.eval(e, &env))
            .map_err(Exit::diagnostic)
    }

    pub(super) async fn select(
        &self,
        binding: Option<&Name>,
        c: &Expr,
        env: &Env,
    ) -> Eval<(bool, Env)> {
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

    pub(super) async fn eval_args(&self, args: &[Expr], env: &Env) -> Eval<Vec<Value>> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(arg, env).await?);
        }
        Ok(values)
    }

    pub(super) fn eval<'a>(
        &'a self,
        e: &'a Expr,
        env: &'a Env,
    ) -> impl std::future::Future<Output = Eval<Value>> + 'a {
        let result = self.eval_inner(e, env);
        let monitored: Evaluation<'a, Value> = if self.model_budget.get().is_some() {
            Box::pin(async move {
                let value = result.await?;
                self.charge_model_work(Some(&value), e.span)?;
                Ok(value)
            })
        } else {
            result
        };
        poll_with_stack(monitored)
    }

    // Dispatch before boxing. One async function spanning all the match arms
    // reserves stack space for every operation on each recursive poll in debug
    // builds. Separate futures keep each poll local to its operation.
    fn eval_inner<'a>(&'a self, e: &'a Expr, env: &'a Env) -> Evaluation<'a, Value> {
        use Value::{Bool, Int};
        match &e.kind {
            ExprKind::ReleaseRecord(n) | ExprKind::ClosePayload(n) => Box::pin(async move {
                let Value::ChannelToken(t) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                t.0.drain(self, &env.task, true).await?;
                Ok(Value::Unit)
            }),
            ExprKind::MoveRecord(n) => Box::pin(async move {
                let Value::ChannelToken(record) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                Ok(Value::ChannelToken(channel::Token(record.0.move_handle())))
            }),
            ExprKind::MoveField(n) => Box::pin(async move {
                Ok(match e.ty.unwrap() {
                    Type::Owner(_) => {
                        Value::ChannelToken(channel::Token(env.scopes[&n.text].move_handle()))
                    }
                    ty => Value::Sender(channel::Sender {
                        channel: env.endpoint(n).move_owner(),
                        module: self.identity.clone(),
                        ty,
                    }),
                })
            }),
            ExprKind::PackRecord(ty, fields) => Box::pin(async move {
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
                Ok(Value::ChannelToken(channel::Token(Scope::record(
                    *ty,
                    self.identity.clone(),
                    values,
                ))))
            }),
            ExprKind::OwnerMapContains(n, key, paths) => Box::pin(async move {
                let key = self.map_key(key, paths, env).await?;
                let Value::ChannelToken(map) = env.slots[&n.text].read() else {
                    unreachable!()
                };
                Ok(Value::Bool(map.0.contains_key(&key)))
            }),
            ExprKind::OwnerMapNew => {
                Box::pin(async move { Ok(Value::ChannelToken(channel::Token(Scope::default()))) })
            }
            ExprKind::OwnerMapOp(n, op, key, paths, value, limit) => Box::pin(async move {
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
                Ok(if *op == maps::OwnerOp::TryInsert {
                    if result.is_some() {
                        self.variant_value(ty, "Err", result)
                    } else {
                        self.variant_value(ty, "Ok", Some(Value::Unit))
                    }
                } else {
                    self.option_value(ty, result)
                })
            }),
            ExprKind::CheckedPayload(inner) => Box::pin(async move { self.eval(inner, env).await }),
            ExprKind::TransferredToken(tx, n) => Box::pin(async move {
                let owner = if let Some(source) = env.scopes.get(&n.text) {
                    source.clone()
                } else {
                    let Value::ChannelToken(token) = env.slots[&n.text].read() else {
                        unreachable!()
                    };
                    token.0
                };
                Ok(env.endpoint(tx).transfer(&owner))
            }),
            ExprKind::ChannelArg(n) => Box::pin(async move {
                Ok(Value::Sender(channel::Sender {
                    channel: env.endpoint(n),
                    module: self.identity.clone(),
                    ty: e.ty.unwrap(),
                }))
            }),
            ExprKind::ChannelOp(n, op, args) => Box::pin(async move {
                let channel = env.endpoint(n);
                let ty = e.ty.unwrap();
                Ok(match op {
                    channels::Op::Dispose => {
                        channel.dispose();
                        Value::Unit
                    }
                    channels::Op::Finish => self.option_value(ty, channel.finish().pop()),
                    channels::Op::Receive => {
                        self.option_value(ty, channel.receive(&env.task, e.span).await?)
                    }
                    channels::Op::Send => match channel.send(self.eval(&args[0], env).await?) {
                        Ok(()) => self.variant_value(ty, "Ok", Some(Value::Unit)),
                        Err(value) => self.variant_value(ty, "Err", Some(value)),
                    },
                })
            }),
            ExprKind::RemoteEvent(name, _, remote::Op::SendTo, args) => Box::pin(async move {
                let Value::Engine(player) = self.eval(&args[0], env).await? else {
                    unreachable!()
                };
                let value = self.eval(&args[1], env).await?;
                let data = self
                    .encode_remote(&name.text, &value)
                    .map_err(|why| error("R0025", e.span, why))?;
                self.remote_targets
                    .borrow_mut()
                    .push((name.text.clone(), player, data));
                Ok(Value::Unit)
            }),
            ExprKind::RemoteEvent(name, _, _, args) => Box::pin(async move {
                let key = Name {
                    text: format!("$remote.{}", name.text),
                    span: name.span,
                };
                self.signal(&key, SignalOp::Connect, args, env).await
            }),
            ExprKind::RemoteSend(name, _, payload) => Box::pin(async move {
                let value = self.eval(payload, env).await?;
                let data = self
                    .encode_remote(&name.text, &value)
                    .map_err(|why| error("R0025", e.span, why))?;
                self.remote_outbox
                    .borrow_mut()
                    .push((name.text.clone(), data));
                Ok(Value::Unit)
            }),
            ExprKind::ProfileScope(label, body) => Box::pin(async move {
                let Value::String(label) = self.eval(label, env).await? else {
                    unreachable!()
                };
                self.profile_events
                    .borrow_mut()
                    .push(("begin".into(), label.clone()));
                let result = self.eval(body, env).await;
                self.profile_events.borrow_mut().push(("end".into(), label));
                result
            }),
            ExprKind::Sleep(seconds) => Box::pin(async move {
                let duration = match self.eval(seconds, env).await? {
                    Int(n) => n as f64,
                    Value::Number(n) => n,
                    _ => unreachable!(),
                };
                if duration < 0.0 {
                    return Err(error("R0002", e.span, "negative sleep").into());
                }
                env.task.sleep(duration, e.span).await?;
                if self.features.has_spatial || self.test_features.has_spatial {
                    self.model_frame_event(env).await?;
                }
                Ok(Value::Unit)
            }),
            ExprKind::LoopExit(stop) => Box::pin(async move { Err(Exit::Loop(*stop)) }),
            ExprKind::Return(arg) => Box::pin(async move {
                let val = match arg {
                    Some(a) => self.eval(a, env).await?,
                    None => Value::Unit,
                };
                Err(Exit::Return(val))
            }),
            ExprKind::UiBuilder => Box::pin(async move {
                Err(error("E0301", e.span, "UI requires the Luau client runtime").into())
            }),
            ExprKind::Unit => Box::pin(async move { Ok(Value::Unit) }),
            ExprKind::FunctionValue(n) => Box::pin(async move {
                Ok(Value::Callable(Arc::new(FunctionValue {
                    module: self.identity.clone(),
                    symbol: n.text.clone(),
                    ty: e.ty.unwrap(),
                })))
            }),
            ExprKind::Rebind(base) => Box::pin(async move {
                Ok(match self.eval(base, env).await? {
                    Value::Callable(mut target) => {
                        Arc::make_mut(&mut target).ty = e.ty.unwrap();
                        Value::Callable(target)
                    }
                    Value::Closure(mut target) => {
                        Rc::make_mut(&mut target).ty = e.ty.unwrap();
                        Value::Closure(target)
                    }
                    _ => unreachable!(),
                })
            }),
            ExprKind::InoutTransform(_) => unreachable!(),
            ExprKind::Atom(_, value) => {
                Box::pin(async move { Ok(self.atom(e.ty.unwrap(), self.eval(value, env).await?)) })
            }
            ExprKind::EmptySet => Box::pin(async move { Ok(self.empty_set(e.ty.unwrap())) }),
            ExprKind::Transform(..) => unreachable!(),
            ExprKind::Method(base, op, args)
                if matches!(
                    Applied::of(base.ty.unwrap(), &self.applied),
                    Some(Applied::Atom(_) | Applied::Set(_))
                ) =>
            {
                Box::pin(self.shared_method(base, op, args, env))
            }
            ExprKind::Method(base, op, args)
                if matches!(
                    Applied::of(base.ty.unwrap(), &self.applied),
                    Some(Applied::Array(_))
                ) =>
            {
                Box::pin(async move {
                    let Value::Array(items) = self.eval(base, env).await? else {
                        unreachable!()
                    };
                    let values = self.eval_args(args, env).await?;
                    Ok(match (op.text.as_str(), values.as_slice()) {
                        ("len", []) => Value::Int(items.len() as i64),
                        ("get", [Value::Int(i)]) => {
                            let found = usize::try_from(*i)
                                .ok()
                                .and_then(|idx| items.get(idx).cloned());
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
                            let out = if lo < hi {
                                items[lo..hi].to_vec()
                            } else {
                                Vec::new()
                            };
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
                            sorted
                                .sort_by(|a, b| a.cmp_scalar(b).expect("checked sortable scalar"));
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
                    })
                })
            }
            ExprKind::Method(base, op, _)
                if op.text == "len"
                    && matches!(
                        Applied::of(base.ty.unwrap(), &self.applied),
                        Some(Applied::Map(..))
                    ) =>
            {
                Box::pin(async move {
                    let Value::Map(m) = self.eval(base, env).await? else {
                        unreachable!()
                    };
                    Ok(Value::Int(m.entries.len() as i64))
                })
            }
            ExprKind::Invoke(base, args) | ExprKind::Method(base, _, args) => {
                Box::pin(async move {
                    let target = self.eval(base, env).await?;
                    let values = self.eval_args(args, env).await?;
                    self.call_value(target, &values, env).await
                })
            }
            ExprKind::Signal(name, op, _, args) => Box::pin(self.signal(name, *op, args, env)),
            ExprKind::ExtractOption(base) => Box::pin(async move {
                let Value::Aggregate(v) = self.eval(base, env).await? else {
                    unreachable!()
                };
                v.fields
                    .first()
                    .map(|(_, x)| x.clone())
                    .ok_or_else(|| Exit::Failure(error(failure::FAILED, e.span, "absent option")))
            }),
            ExprKind::EmptyMap => Box::pin(async move {
                Ok(Value::Map(Rc::new(maps::MapValue {
                    ty: e.ty.unwrap(),
                    module: self.identity.clone(),
                    entries: Default::default(),
                })))
            }),
            ExprKind::MapGet(base, key, paths) => Box::pin(async move {
                let Value::Map(m) = self.eval(base, env).await? else {
                    unreachable!()
                };
                let k = self.map_key(key, paths, env).await?;
                m.entries
                    .get(&k)
                    .cloned()
                    .ok_or_else(|| Exit::Failure(error(failure::FAILED, e.span, "missing map key")))
            }),
            ExprKind::MapOptionGet(base, key, paths) => Box::pin(async move {
                let Value::Map(m) = self.eval(base, env).await? else {
                    unreachable!()
                };
                let k = self.map_key(key, paths, env).await?;
                Ok(self.option_value(e.ty.unwrap(), m.entries.get(&k).cloned()))
            }),
            ExprKind::MapContains(base, key, paths) => Box::pin(async move {
                let Value::Map(m) = self.eval(base, env).await? else {
                    unreachable!()
                };
                let k = self.map_key(key, paths, env).await?;
                Ok(Value::Bool(m.entries.contains_key(&k)))
            }),
            ExprKind::ArrayGet(base, index) => Box::pin(async move {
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
                    })
            }),
            ExprKind::Tuple(items) => Box::pin(async move {
                Ok(self.tuple_value(e.ty.unwrap(), self.eval_args(items, env).await?))
            }),
            ExprKind::Variant(n, args) => Box::pin(async move {
                let payload = match args.first() {
                    Some(arg) => Some(self.eval(arg, env).await?),
                    None => None,
                };
                Ok(if matches!(n.text.as_str(), "None" | "Some") {
                    self.option_value(e.ty.unwrap(), payload)
                } else {
                    self.variant_value(e.ty.unwrap(), &n.text, payload)
                })
            }),
            ExprKind::Try(arg) => Box::pin(async move {
                let Value::Aggregate(v) = self.eval(arg, env).await? else {
                    unreachable!()
                };
                let payload = v.fields[0].1.clone();
                if v.tag.as_deref() == Some("Err") {
                    return Err(Exit::Propagate(payload));
                }
                Ok(payload)
            }),
            ExprKind::Int(n) => Box::pin(async move {
                Ok(match e.ty.unwrap() {
                    Type::Int => Int(*n),
                    Type::Number | Type::Refined(_) => Value::Number(*n as f64),
                    Type::U32 => Value::U32(*n as u32),
                    Type::I32 => Value::I32(*n as i32),
                    Type::Spatial(_)
                    | Type::Ui(_)
                    | Type::Realm(_)
                    | Type::Owner(_)
                    | Type::Engine(_)
                    | Type::Roblox(_)
                    | Type::Unit
                    | Type::String
                    | Type::Bytes
                    | Type::Asset(_)
                    | Type::Param(_)
                    | Type::Bool
                    | Type::Nominal(_)
                    | Type::Applied(_) => {
                        unreachable!()
                    }
                })
            }),
            ExprKind::ConstructionBound(bounds, field, arg) => Box::pin(async move {
                let v = self.eval(arg, env).await?.into_number();
                if !bounds.contains(v) {
                    return Err(error(
                        "R0002",
                        e.span,
                        format!("constructor field {field} outside refinement interval"),
                    )
                    .into());
                }
                Ok(Value::Number(v))
            }),
            ExprKind::Construct(t, v, args, base) => Box::pin(async move {
                let Type::Nominal(id) = *t else {
                    unreachable!()
                };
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
                Ok(self.model_nominal(
                    &self.declarations[id],
                    v.as_ref().map(|n| n.text.clone()),
                    fields,
                ))
            }),
            ExprKind::Field(base, n) => Box::pin(async move {
                let Value::Aggregate(v) = self.eval(base, env).await? else {
                    unreachable!()
                };
                Ok(v.fields.iter().find(|f| f.0 == n.text).unwrap().1.clone())
            }),
            ExprKind::RobloxPropertyRead(base, class, prop) => Box::pin(async move {
                let receiver = self.eval(base, env).await?;
                self.model_property_read(*class, *prop, &receiver, e.span)
                    .map_err(Exit::Diagnostic)
            }),
            ExprKind::RobloxPropertyWrite(base, class, prop, value) => Box::pin(async move {
                let receiver = self.eval(base, env).await?;
                let val = self.eval(value, env).await?;
                self.model_property_write(*class, *prop, &receiver, &val, e.span)
                    .map_err(Exit::Diagnostic)
            }),
            ExprKind::Match(value, arms) => Box::pin(async move {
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
                let clone_owner =
                    if matches!(value.kind, ExprKind::Engine(engine::Operation::Clone, _))
                        && arm.variant.text == "Some"
                    {
                        v.fields.first().map(|(_, val)| val.clone())
                    } else {
                        None
                    };
                Ok(match self.eval_block(&arm.body, scope).await {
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
                })
            }),
            ExprKind::JsonEncode(arg) => Box::pin(async move {
                let val = self.eval(arg, env).await?;
                let text = json_codec::encode_value(self, arg.ty.unwrap(), &val)
                    .map_err(|why| error("R0001", e.span, why))?;
                Ok(Value::String(text))
            }),
            ExprKind::JsonDecode(target_ty, _, arg, strict) => Box::pin(async move {
                let Value::String(src) = self.eval(arg, env).await? else {
                    unreachable!()
                };
                Ok(
                    match json_codec::decode_value(self, *target_ty, &src, *strict) {
                        Ok(val) => self.variant_value(e.ty.unwrap(), "Ok", Some(val)),
                        Err(msg) => {
                            self.variant_value(e.ty.unwrap(), "Err", Some(Value::String(msg)))
                        }
                    },
                )
            }),
            ExprKind::StringOp(op, args) => Box::pin(async move {
                let values = self.eval_args(args, env).await?;
                self.check_model_string(*op, &values, e.span)?;
                Ok(op.apply(&values))
            }),
            ExprKind::NumericUnary(op, x) => Box::pin(async move {
                Ok(match (op, self.eval(x, env).await?) {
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
                })
            }),
            ExprKind::MathOp(op, args) => Box::pin(async move {
                let values = self.eval_args(args, env).await?;
                Ok(match (op, values.as_slice()) {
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
                    (numeric::MathOp::Min, [Value::Int(a), Value::Int(b)]) => {
                        Value::Int((*a).min(*b))
                    }
                    (numeric::MathOp::Min, [Value::Number(a), Value::Number(b)]) => {
                        Value::Number(a.min(*b))
                    }
                    (numeric::MathOp::Max, [Value::Int(a), Value::Int(b)]) => {
                        Value::Int((*a).max(*b))
                    }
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
                })
            }),
            ExprKind::Number(n) => Box::pin(async move { Ok(Value::Number(*n)) }),
            ExprKind::Instantiate(..) => unreachable!(),
            ExprKind::Array(items) => {
                Box::pin(async move { Ok(Value::Array(self.eval_args(items, env).await?)) })
            }
            ExprKind::ArrayRepeat(val, count) => Box::pin(async move {
                let v = self.eval(val, env).await?;
                let Value::Int(n) = self.eval(count, env).await? else {
                    unreachable!()
                };
                self.check_model_repeat(&v, n.max(0) as usize, e.span)?;
                if n > 16_777_216 {
                    return Err(error("R0002", e.span, "array size exceeds runtime limit").into());
                }
                Ok(Value::Array(vec![v; n.max(0) as usize]))
            }),
            ExprKind::Parallel(op, args) => Box::pin(async move {
                let first = self.eval(&args[0], env).await?;
                let shared = if op.has_shared() {
                    Some(self.eval(&args[1], env).await?)
                } else {
                    None
                };
                let worker = self.eval(&args[args.len() - 1], env).await?;
                let (items, count) = if op.is_map() {
                    let Value::Array(items) = first else {
                        unreachable!()
                    };
                    let n = items.len();
                    (items, n)
                } else {
                    let Value::Int(count) = first else {
                        unreachable!()
                    };
                    (Vec::new(), count.max(0) as usize)
                };
                let mut out = Vec::with_capacity(count.min(4096));
                let mut iter = items.into_iter();
                for i in 0..count {
                    let item = match iter.next() {
                        Some(v) => v,
                        None => {
                            if i >= 16_777_216 {
                                return Err(error(
                                    "R0002",
                                    e.span,
                                    "array size exceeds runtime limit",
                                )
                                .into());
                            }
                            Value::Int(i as i64)
                        }
                    };
                    let call_args: &[Value] = match &shared {
                        Some(s) => &[item, s.clone()],
                        None => &[item],
                    };
                    out.push(self.call_value(worker.clone(), call_args, env).await?);
                }
                Ok(Value::Array(out))
            }),
            ExprKind::Scene(scene) => Box::pin(async move {
                Ok(self.option_value(
                    scene.result,
                    self.model_scene
                        .borrow()
                        .as_ref()
                        .and_then(|root| root.lookup_scene(scene))
                        .map(Value::Engine),
                ))
            }),
            ExprKind::RobloxEnum(kind, code) => {
                Box::pin(
                    async move { Ok(Value::Spatial(spatial::SpatialValue::Enum(*kind, *code))) },
                )
            }
            ExprKind::Asset(_, _, uri) => Box::pin(async move { Ok(Value::String(uri.clone())) }),
            ExprKind::String(s) => Box::pin(async move { Ok(Value::String(s.clone())) }),
            ExprKind::Bool(b) => Box::pin(async move { Ok(Bool(*b)) }),
            ExprKind::Name(n) => Box::pin(async move { Ok(env.slots[&n.text].read()) }),
            ExprKind::Inout(_) => unreachable!("checked only as call arguments"),
            ExprKind::Block(b) => {
                Box::pin(async move { Ok(self.eval_block(b, env.clone()).await?.unwrap()) })
            }
            ExprKind::OptionBlock(body) => Box::pin(async move {
                Ok(self.option_value(e.ty.unwrap(), self.attempt(body, env).await?))
            }),
            ExprKind::Default(a, b) => Box::pin(async move {
                Ok(match self.attempt(a, env).await? {
                    Some(v) => v,
                    None => self.eval(b, env).await?,
                })
            }),
            ExprKind::If(c, a, b) | ExprKind::IfLet(_, c, a, b) => Box::pin(async move {
                let binding = match &e.kind {
                    ExprKind::IfLet(n, ..) => Some(n),
                    _ => None,
                };
                let (yes, scope) = self.select(binding, c, env).await?;
                Ok(self
                    .eval_block(if yes { a } else { b }, scope)
                    .await?
                    .unwrap())
            }),
            ExprKind::Realm(RealmExpr::Spawner(n)) => Box::pin(async move {
                let Some(Type::Realm(RealmType::Spawner(mask))) = e.ty else {
                    unreachable!()
                };
                Ok(env.scopes[&n.text].spawner(self, mask))
            }),
            ExprKind::Realm(RealmExpr::Submit(owner, body, _, moved))
                if matches!(owner.ty, Some(Type::Realm(RealmType::Spawner(_)))) =>
            {
                Box::pin(async move {
                    let Value::SourceTask(handle) = self.eval(owner, env).await? else {
                        unreachable!()
                    };
                    Ok(handle.submit(self, e.ty.unwrap(), body, env, moved))
                })
            }
            ExprKind::Realm(RealmExpr::Submit(owner, body, _, moved))
                if matches!(owner.ty, Some(Type::Owner(_))) =>
            {
                Box::pin(async move {
                    let ExprKind::Name(n) = &owner.kind else {
                        unreachable!()
                    };
                    env.scopes[&n.text].spawn_completion(self, e.ty.unwrap(), body, env, moved)
                })
            }
            ExprKind::Realm(RealmExpr::Dispose(work)) => Box::pin(async move {
                let Value::SourceTask(work) = self.eval(work, env).await? else {
                    unreachable!()
                };
                work.dispose(self, &env.task).await
            }),
            ExprKind::Realm(RealmExpr::Await(completion)) => Box::pin(async move {
                let Value::SourceTask(completion) = self.eval(completion, env).await? else {
                    unreachable!()
                };
                Ok(completion.observe(self, e.ty.unwrap(), &env.task).await)
            }),
            ExprKind::Realm(_) => Box::pin(async move {
                Err(error("E0301", e.span, "realm operations require a linked place").into())
            }),
            ExprKind::EventHandler(..) => unreachable!("checked only as a Player event handler"),
            ExprKind::Closure(params, body) => Box::pin(async move {
                let captured = env
                    .slots
                    .iter()
                    .map(|(k, slot)| (k.clone(), slot.read()))
                    .collect();
                Ok(Value::Closure(Rc::new(ClosureValue {
                    id: NEXT_CLOSURE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                    module: self.identity.clone(),
                    params: params.clone(),
                    body: body.clone(),
                    captured,
                    channels: env.channels.clone(),
                    ty: e.ty.unwrap(),
                })))
            }),
            ExprKind::Engine(
                op @ (engine::Operation::Lifetime
                | engine::Operation::Alive
                | engine::Operation::EndLifetime),
                args,
            ) => Box::pin(async move {
                let scope = self.scope_view(&args[0], env).await?;
                Ok(match *op {
                    engine::Operation::Lifetime => {
                        scheduler::SourceTaskValue::lifetime(self, scope, e.span)?
                    }
                    engine::Operation::Alive => Value::Bool(scope.is_some()),
                    _ => {
                        if let Some(scope) = scope {
                            Box::pin(scope.drain(self, &env.task, true)).await?;
                        }
                        Value::Unit
                    }
                })
            }),
            ExprKind::Engine(engine::Operation::Native(_), _) => Box::pin(async move {
                Err(error(
                    "E0301",
                    e.span,
                    "native Roblox operations require a Luau host with Roblox instances",
                )
                .into())
            }),
            ExprKind::Engine(engine::Operation::Provider(op), args) => Box::pin(async move {
                let args = self.eval_args(args, env).await?;
                self.provider_op(*op, &args, env, e.span).await
            }),
            ExprKind::Engine(op, args) if op.is_subscription() => Box::pin(async move {
                if op.is_action() {
                    return self.register_input(*op, args, env, e.ty.unwrap()).await;
                }
                if op.is_client() {
                    return Err(error(
                        "E0301",
                        e.span,
                        format!("Engine.{} requires the Luau client runtime", op.name()),
                    )
                    .into());
                }
                Ok(match op {
                    engine::Operation::OnTouched | engine::Operation::OnPromptTriggered => {
                        Value::Unit
                    }
                    engine::Operation::BindReceiptHandler | engine::Operation::ProcessReceipt => {
                        if self.receipt_handler().is_some() {
                            self.service_error(e.ty.unwrap(), "receipt handler already installed")
                        } else {
                            match self.register_player_handler(*op, args, env, e.span).await? {
                                Value::Bool(false) => self
                                    .service_error(e.ty.unwrap(), "receipt owner already closed"),
                                _ => self.variant_value(e.ty.unwrap(), "Ok", Some(Value::Unit)),
                            }
                        }
                    }
                    engine::Operation::MessagingSubscribe => {
                        self.variant_value(e.ty.unwrap(), "Ok", Some(Value::Unit))
                    }
                    _ => self.register_player_handler(*op, args, env, e.span).await?,
                })
            }),
            ExprKind::Engine(
                engine::Operation::DatastoreUpdate | engine::Operation::DatastoreUpdateUser,
                args,
            ) => Box::pin(async move { self.update_data_store(args, env, e.ty.unwrap()).await }),
            ExprKind::Engine(op, args) => Box::pin(async move {
                let args = self.eval_args(args, env).await?;
                if matches!(
                    op,
                    engine::Operation::AddTag
                        | engine::Operation::RemoveTag
                        | engine::Operation::ParentTo
                        | engine::Operation::Destroy
                ) {
                    return self.world_edit(*op, &args, env, e.span).await;
                }
                if *op == engine::Operation::GetPlayers {
                    self.model_snapshot_events(env).await?;
                }
                Ok(if *op == engine::Operation::WaitForChild {
                    env.task.engine_return(self, async {
                        let result = self.model_operation(*op, &args, e.ty.unwrap(), e.span)?;
                        if matches!(&result, Value::Aggregate(a) if a.tag.as_deref() == Some("None")) {
                            env.task.engine_timeout().await;
                        }
                        Ok(result)
                    }).await?
                } else {
                    self.model_operation(*op, &args, e.ty.unwrap(), e.span)?
                })
            }),
            ExprKind::Primitive(op, args) => Box::pin(async move {
                let args = self.eval_args(args, env).await?;
                op.apply(&args).ok_or_else(|| {
                    Exit::Failure(error(failure::FAILED, e.span, "operation failed"))
                })
            }),
            ExprKind::Call(n, args) | ExprKind::Bracket(n, args) => Box::pin(async move {
                let f = self
                    .functions
                    .iter()
                    .find(|f| f.name.text == n.text)
                    .unwrap();
                let mut frame = env.callee();
                for ((param, _), arg) in f.params.iter().zip(args) {
                    if let ExprKind::ChannelArg(n) = &arg.kind {
                        frame.channels.insert(param.text.clone(), env.endpoint(n));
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
                    if env.replay == Replay::Off || !env.checked_caller || !f.checked_return {
                        return exit;
                    }
                    // This proof uses only the callee's normal, release-checked return.
                    // A fault while evaluating the arguments above still belongs to the caller.
                    let cause = exit.diagnostic();
                    let origin = cause.source.as_ref().map(|s| s.path.display().to_string());
                    let message = format!(
                        "dependency returned no checked result ({} at {} bytes {}..{}): {}",
                        cause.code,
                        origin.as_deref().unwrap_or(&n.text),
                        cause.span.start,
                        cause.span.end,
                        cause.message
                    );
                    Exit::Diagnostic(error("V0002", e.span, message).at(&env.source))
                })
            }),
            ExprKind::Neg(a) => Box::pin(async move {
                Ok(match self.eval(a, env).await? {
                    Int(n) => Int(-n),
                    Value::Number(n) => Value::Number(-n),
                    Value::U32(n) => Value::U32(numeric::u32_sub(0, n)),
                    Value::I32(n) => Value::I32(numeric::i32_sub(0, n)),
                    Value::SourceTask(_)
                    | Value::Callable(_)
                    | Value::Closure(_)
                    | Value::String(_)
                    | Value::Bytes(_)
                    | Value::Atom(_)
                    | Value::Set(_)
                    | Value::Map(_)
                    | Value::Array(_)
                    | Bool(_)
                    | Value::Sender(_)
                    | Value::ChannelToken(_)
                    | Value::Spatial(_)
                    | Value::Engine(_)
                    | Value::Unit
                    | Value::Aggregate(_) => unreachable!(),
                })
            }),
            ExprKind::BitNot(a) => Box::pin(async move {
                Ok(match self.eval(a, env).await? {
                    Value::I32(x) => Value::I32(!x),
                    Value::U32(x) => Value::U32(!x),
                    _ => unreachable!(),
                })
            }),
            ExprKind::Not(a) => {
                Box::pin(async move { Ok(Bool(self.eval(a, env).await? == Bool(false))) })
            }
            ExprKind::Bin(op, a, b) => Box::pin(async move {
                let x = self.eval(a, env).await?;
                if matches!(op, Op::And) && x == Bool(false)
                    || matches!(op, Op::Or) && x == Bool(true)
                {
                    return Ok(x);
                }
                let y = self.eval(b, env).await?;
                Ok(match op {
                    Op::Word(op) => x.word(*op, y),
                    Op::And | Op::Or => y,
                    Op::Eq => Bool(x == y),
                    Op::Ne => Bool(x != y),
                    Op::Lt | Op::Le | Op::Gt | Op::Ge => Bool(match (x, y) {
                        (Value::Bytes(a), Value::Bytes(b)) => compare(*op, a, b),
                        (a, b) => compare(*op, a.into_number(), b.into_number()),
                    }),
                    Op::Add | Op::Sub | Op::Mul | Op::Div => x.arithmetic(*op, y, e.span)?,
                })
            }),
        }
    }
}
