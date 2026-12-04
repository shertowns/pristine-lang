use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Payload {
    Atom,
    Transaction,
    Deque,
}

impl Checker {
    pub(super) fn check_data(&self, item: Type, span: Span, transaction: bool) -> Result<()> {
        self.check_payload(
            item,
            span,
            if transaction {
                Payload::Transaction
            } else {
                Payload::Atom
            },
        )
    }

    fn check_payload(&self, item: Type, span: Span, kind: Payload) -> Result<()> {
        fn safe(c: &Checker, t: Type, seen: &mut Vec<Type>, kind: Payload) -> bool {
            if seen.contains(&t) {
                return true;
            }
            seen.push(t);
            match t {
                Type::Engine(class)
                    if kind == Payload::Transaction
                        || (kind == Payload::Deque && class != HandleClass::Player) =>
                {
                    false
                }
                Type::Ui(_)
                | Type::Realm(_)
                | Type::Param
                | Type::Owner(_)
                | Type::Engine(HandleClass::OwnedInstance) => false,
                Type::Nominal(id)
                    if c.declarations[&id].resource
                        || ((kind != Payload::Atom) && c.declarations[&id].opaque) =>
                {
                    false
                }
                Type::Nominal(id) => match &c.declarations[&id].shape {
                    Shape::Record(fields) => fields.iter().all(|(_, t)| safe(c, *t, seen, kind)),
                    Shape::Enum(variants) => variants
                        .iter()
                        .flat_map(|(_, fields)| fields)
                        .all(|(_, t)| safe(c, *t, seen, kind)),
                },
                Type::Applied(id) => match &c.applied[id] {
                    Applied::Deque(_) => false,
                    Applied::Atom(_) if kind != Payload::Atom => false,
                    Applied::Atom(t) | Applied::Set(t) | Applied::Array(t) | Applied::Option(t) => {
                        safe(c, *t, seen, kind)
                    }
                    Applied::Tuple(ts) => ts.iter().all(|t| safe(c, *t, seen, kind)),
                    Applied::Map(k, v) | Applied::Result(k, v) => {
                        safe(c, *k, seen, kind) && safe(c, *v, seen, kind)
                    }
                    Applied::Completion(_)
                    | Applied::Admission(_)
                    | Applied::Outcome(_)
                    | Applied::Endpoint(..)
                    | Applied::Callable(_) => false,
                },
                _ => true,
            }
        }
        if safe(self, item, &mut Vec::new(), kind) {
            Ok(())
        } else {
            Err(error(
                "E0232",
                span,
                match kind {
                    Payload::Deque => {
                        "Deque requires concrete copyable value data or borrowed Player handles"
                    }
                    Payload::Transaction => "transaction requires immutable data",
                    Payload::Atom => "atom requires a concrete, copyable data payload",
                },
            ))
        }
    }

    pub(super) fn validate_shared_types(&self, declarations: &[(Type, Span)]) -> Result<()> {
        for &(ty, span) in declarations {
            let Type::Applied(id) = ty else {
                unreachable!()
            };
            let shape = &self.applied[id];
            match shape {
                Applied::Deque(t) => self.check_payload(*t, span, Payload::Deque)?,
                Applied::Completion(t) => self.copyable_task_result(*t, span)?,
                Applied::Atom(t) => self.check_data(*t, span, false)?,
                Applied::Set(t) if matches!(t, Type::Nominal(_) | Type::Applied(_)) => {
                    self.key_paths(*t, span)?;
                }
                Applied::Set(t)
                    if !matches!(
                        t,
                        Type::Int
                            | Type::U32
                            | Type::I32
                            | Type::String
                            | Type::Bool
                            | Type::Engine(
                                HandleClass::Instance
                                    | HandleClass::Model
                                    | HandleClass::Player
                                    | HandleClass::Folder
                                    | HandleClass::AudioPlayer
                            )
                    ) =>
                {
                    return Err(error("E0220", span, "Set requires scalar or instance keys"))
                }
                _ => (),
            }
        }
        Ok(())
    }

    fn state_effect(&mut self, effect: Effect, locals: &Locals, span: Span) -> Result<()> {
        let effects = Effects::from([effect]);
        self.charge(
            &EffectContract {
                // Reading an atom returns the immutable snapshot already published by its writer.
                context: if effect == Effect::Reads { Context::Frame } else { Context::NoYield },
                invocation: effects.clone(),
                authority: effects,
            },
            locals,
            span,
        )
    }

    pub(super) fn new_deque(
        &mut self,
        hint: Option<Type>,
        locals: &Locals,
        span: Span,
    ) -> Result<Type> {
        let Some(ty @ Type::Applied(id)) = hint else {
            return Err(error(
                "E0201",
                span,
                "Deque.new() needs an expected Deque type",
            ));
        };
        let Applied::Deque(item) = self.applied[id] else {
            return Err(error(
                "E0201",
                span,
                "Deque.new() needs an expected Deque type",
            ));
        };
        self.check_payload(item, span, Payload::Deque)?;
        self.state_effect(Effect::Writes, locals, span)?;
        Ok(ty)
    }

    pub(super) fn new_atom(
        &mut self,
        explicit: Option<Type>,
        value: &mut Expr,
        locals: &Locals,
        hint: Option<Type>,
    ) -> Result<Type> {
        let expected = explicit.or_else(|| {
            hint.and_then(|t| match Applied::of(t, &self.applied) {
                Some(Applied::Atom(item)) => Some(item),
                _ => None,
            })
        });
        let item = self.expr(value, locals, expected)?;
        if let Some(t) = expected {
            matches_type(item, t, value.span)?;
        }
        self.check_data(item, value.span, false)?;
        self.state_effect(Effect::Writes, locals, value.span)?;
        Ok(Applied::intern(&mut self.applied, Applied::Atom(item)))
    }

    pub(super) fn transform_body(
        &mut self, param: &Name, body: &mut Expr, item: Type, expected: Option<Type>,
        locals: &Locals, contract: EffectContract,
    ) -> Result<Type> {
        let mut scope = self.callback_capture(locals);
        bind(&mut scope, param, item)?;
        let saved = std::mem::replace(&mut self.context, contract);
        let outer_acquires = std::mem::take(&mut self.acquires);
        let outer_result = self.enclosing_result.take();
        let outer_authority = std::mem::take(&mut self.authority);
        let result = self.expr(body, &scope, expected);
        let acquired = std::mem::replace(&mut self.acquires, outer_acquires);
        let authorized = self.authority.is_subset(&self.context.authority);
        self.authority.extend(outer_authority);
        self.context = saved;
        self.enclosing_result = outer_result;
        let actual = result?;
        if acquired {
            return Err(error("E0222", body.span, "transformation may acquire a resource or register a callback"));
        }
        if !authorized {
            return Err(error("E0222", body.span, "transformation exceeds its permitted effects"));
        }
        Ok(actual)
    }

    pub(super) fn shared_method(
        &mut self,
        ty: Type,
        op: &Name,
        args: &mut [Expr],
        locals: &Locals,
    ) -> Result<Option<Type>> {
        if let Some(Applied::Deque(item)) = Applied::of(ty, &self.applied) {
            let (params, result, effect) = match op.text.as_str() {
                "len" => (vec![], Type::Int, Effect::Reads),
                "toArray" => {
                    generic::element(item, &self.applied, op.span)?;
                    (vec![], Applied::intern(&mut self.applied, Applied::Array(item)), Effect::Reads)
                }
                "append" => (vec![item], Type::Unit, Effect::Writes),
                "replace" => (vec![Type::Int, item], Type::Bool, Effect::Writes),
                "get" => (
                    vec![Type::Int],
                    Applied::intern(&mut self.applied, Applied::Option(item)),
                    Effect::Reads,
                ),
                "popFront" => (
                    vec![],
                    Applied::intern(&mut self.applied, Applied::Option(item)),
                    Effect::Writes,
                ),
                _ => return Err(error("E0205", op.span, "unknown Deque method")),
            };
            self.arguments(args, &params, locals, op.span)?;
            self.state_effect(effect, locals, op.span)?;
            return Ok(Some(result));
        }
        let (atom, item) = match Applied::of(ty, &self.applied) {
            Some(Applied::Atom(t)) => (true, t),
            Some(Applied::Set(t)) => (false, t),
            _ => return Ok(None),
        };
        let result = match (atom, op.text.as_str()) {
            (true, "get") => {
                self.arguments(args, &[], locals, op.span)?;
                self.state_effect(Effect::Reads, locals, op.span)?;
                item
            }
            (true, "set") => {
                self.arguments(args, &[item], locals, op.span)?;
                self.state_effect(Effect::Writes, locals, op.span)?;
                Type::Unit
            }
            (true, "transact") => {
                let Some((callback, request)) = args.split_first_mut() else {
                    return Err(error(
                        "E0205",
                        op.span,
                        "transact requires a named transition",
                    ));
                };
                let ExprKind::Name(name) = &callback.kind else {
                    return Err(error(
                        "E0224",
                        callback.span,
                        "transact requires a named transition",
                    ));
                };
                if locals.types.contains_key(&name.text) {
                    return Err(error("E0224", name.span, "expected a named transition"));
                }
                let sig = self.ready_signature(name)?;
                sig.effects
                    .fits(&EffectContract {
                        context: Context::NoYield,
                        ..Default::default()
                    })
                    .map_err(|why| error("E0222", name.span, why))?;
                if sig.generic
                    || sig.native
                    || sig.acquires
                    || sig.params.first() != Some(&item)
                    || !matches!(sig.inout.as_slice(), [true] | [true, false])
                    || !matches!(
                        Applied::of(sig.result, &self.applied),
                        Some(Applied::Result(..))
                    )
                {
                    return Err(error(
                        "E0224",
                        name.span,
                        "transact requires a pure concrete fn(inout T [, Request]) -> Result<R, E>",
                    ));
                }
                self.check_data(item, op.span, true)?;
                if let Some(ty) = sig.params.get(1) {
                    self.check_data(*ty, name.span, true)?;
                }
                self.arguments(request, &sig.params[1..], locals, op.span)?;
                callback.kind = ExprKind::InoutTransform(Name {
                    text: sig.symbol,
                    span: name.span,
                });
                self.state_effect(Effect::Writes, locals, op.span)?;
                sig.result
            }
            (true, "update")
                if matches!(
                    args,
                    [Expr {
                        kind: ExprKind::Name(_),
                        ..
                    }]
                ) =>
            {
                let ExprKind::Name(name) = &args[0].kind else {
                    unreachable!()
                };
                if locals.types.contains_key(&name.text) {
                    return Err(error("E0224", name.span, "expected a named inout function"));
                }
                let sig = self.ready_signature(name)?;
                let bound = EffectContract {
                    context: Context::NoYield,
                    ..Default::default()
                };
                sig.effects
                    .fits(&bound)
                    .map_err(|why| error("E0222", name.span, why))?;
                if sig.generic
                    || sig.params != [item]
                    || sig.inout != [true]
                    || sig.result != Type::Unit
                    || sig.acquires
                {
                    return Err(error(
                        "E0224",
                        name.span,
                        "update requires a pure concrete fn(inout T)",
                    ));
                }
                args[0].kind = ExprKind::InoutTransform(Name {
                    text: sig.symbol,
                    span: name.span,
                });
                self.state_effect(Effect::Writes, locals, op.span)?;
                Type::Unit
            }
            (true, "update") | (false, "filter") => {
                let [Expr {
                    kind: ExprKind::Transform(param, body),
                    ..
                }] = args
                else {
                    return Err(error(
                        "E0205",
                        op.span,
                        "expected a transformation |item| expression",
                    ));
                };
                let expected = if atom { item } else { Type::Bool };
                let effects = if atom { Effects::new() } else {
                    self.context.invocation.intersection(&Effects::from([Effect::Reads])).copied().collect()
                };
                let actual = self.transform_body(param, body, item, Some(expected), locals, EffectContract {
                    context: Context::NoYield.max(self.context.context),
                    authority: effects.clone(), invocation: effects,
                })?;
                matches_type(actual, expected, body.span)?;
                if atom {
                    self.state_effect(Effect::Writes, locals, op.span)?;
                    Type::Unit
                } else {
                    ty
                }
            }
            (false, "contains" | "insert" | "remove") => {
                self.arguments(args, &[item], locals, op.span)?;
                if op.text == "contains" {
                    Type::Bool
                } else {
                    ty
                }
            }
            (false, "remove_all") => {
                self.arguments(args, &[ty], locals, op.span)?;
                ty
            }
            _ => return Err(error("E0205", op.span, "unknown atom or Set method")),
        };
        Ok(Some(result))
    }
}
