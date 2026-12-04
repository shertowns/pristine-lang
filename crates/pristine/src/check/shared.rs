use super::*;

impl Checker {
    fn check_atom_item(&self, item: Type, span: Span) -> Result<()> {
        fn safe(c: &Checker, t: Type, seen: &mut Vec<Type>) -> bool {
            if seen.contains(&t) {
                return true;
            }
            seen.push(t);
            match t {
                Type::Realm(_)
                | Type::Param
                | Type::Owner(_)
                | Type::Engine(HandleClass::OwnedInstance) => false,
                Type::Nominal(id) if c.declarations[&id].resource => false,
                Type::Nominal(id) => match &c.declarations[&id].shape {
                    Shape::Record(fields) => fields.iter().all(|(_, t)| safe(c, *t, seen)),
                    Shape::Enum(variants) => variants
                        .iter()
                        .flat_map(|(_, fields)| fields)
                        .all(|(_, t)| safe(c, *t, seen)),
                },
                Type::Applied(id) => match &c.applied[id] {
                    Applied::Atom(t) | Applied::Set(t) | Applied::Array(t) | Applied::Option(t) => {
                        safe(c, *t, seen)
                    }
                    Applied::Tuple(ts) => ts.iter().all(|t| safe(c, *t, seen)),
                    Applied::Map(k, v) | Applied::Result(k, v) => {
                        safe(c, *k, seen) && safe(c, *v, seen)
                    }
                    Applied::Completion(_) | Applied::Admission(_) | Applied::Outcome(_) | Applied::Endpoint(..) | Applied::Callable(_) => false,
                },
                _ => true,
            }
        }
        if safe(self, item, &mut Vec::new()) {
            Ok(())
        } else {
            Err(error(
                "E0232",
                span,
                "atom requires a concrete, copyable data payload",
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
                Applied::Completion(t) => self.copyable_task_result(*t, span)?,
                Applied::Atom(t) => self.check_atom_item(*t, span)?,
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
                context: Context::NoYield,
                invocation: effects.clone(),
                authority: effects,
            },
            locals,
            span,
        )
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
        self.check_atom_item(item, value.span)?;
        self.state_effect(Effect::Writes, locals, value.span)?;
        Ok(Applied::intern(&mut self.applied, Applied::Atom(item)))
    }

    pub(super) fn shared_method(
        &mut self,
        ty: Type,
        op: &Name,
        args: &mut [Expr],
        locals: &Locals,
    ) -> Result<Option<Type>> {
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
                let mut scope = self.callback_capture(locals);
                bind(&mut scope, param, item)?;
                let saved = self.context.clone();
                let outer_acquires = std::mem::take(&mut self.acquires);
                let outer_result = self.enclosing_result.take();
                let outer_authority = std::mem::take(&mut self.authority);
                self.context = EffectContract {
                    context: Context::NoYield.max(saved.context),
                    ..Default::default()
                };
                if !atom {
                    self.context.invocation = saved
                        .invocation
                        .intersection(&Effects::from([Effect::Reads]))
                        .copied()
                        .collect();
                    self.context.authority = self.context.invocation.clone();
                }
                let actual = self.expr(body, &scope, Some(expected))?;
                if self.acquires {
                    return Err(error(
                        "E0222",
                        body.span,
                        "transformation may acquire a resource or register a callback",
                    ));
                }
                self.acquires = outer_acquires;
                if !self.authority.is_subset(&self.context.authority) {
                    return Err(error(
                        "E0222",
                        body.span,
                        "transformation exceeds its permitted effects",
                    ));
                }
                self.authority.extend(outer_authority);
                self.context = saved;
                self.enclosing_result = outer_result;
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
