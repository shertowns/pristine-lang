use super::*;

impl Checker {
    pub(super) fn app_own(
        &mut self,
        parent: &Name,
        child: &Name,
        locals: &mut Locals,
        owners: &[Name],
    ) -> Result<()> {
        if locals.captured_places.contains(&parent.text) {
            return Err(
                error("E0230", parent.span, "task cannot capture a mutable place")
                    .owner(parent, "capture", None),
            );
        }
        self.realm_write(parent.span, locals)?;
        consume_owner(child, owners, locals)?;
        if locals.types.get(&parent.text) == Some(&Type::Realm(RealmType::Lifetime))
            && !matches!(
                locals.owner_types[&child.text],
                OwnerKind::Connection | OwnerKind::Scope
            )
        {
            return Err(error(
                "E0232",
                child.span,
                "a Lifetime owns synchronous scopes and connections",
            ));
        }
        let cleanup = locals.owner_types[&child.text].contract();
        if cleanup.authority.contains(&Effect::Awaits) {
            return Err(error("E0232", child.span, "root cleanup cannot await"));
        }
        self.authority.extend(cleanup.authority);
        Ok(())
    }

    pub(super) fn realm_write(&mut self, span: Span, locals: &Locals) -> Result<()> {
        self.acquires = true;
        self.charge(
            &EffectContract {
                invocation: [Effect::Writes].into(),
                authority: [Effect::Writes].into(),
                context: Context::NoYield,
            },
            locals,
            span,
        )
    }

    pub(super) fn copyable_task_result(&self, ty: Type, span: Span) -> Result<()> {
        if resource::is_affine(ty, &self.applied, &self.declarations) {
            return Err(
                error("E0230", span, "completion requires a copyable result")
                    .ownership("noncopyable_result"),
            );
        }
        Ok(())
    }

    pub(super) fn completion_type(&mut self, item: Type, span: Span) -> Result<Type> {
        self.copyable_task_result(item, span)?;
        if generic::open(item, &self.applied) {
            return Err(error(
                "E0201",
                span,
                "completion requires a concrete result type",
            ));
        }
        Ok(Applied::intern(
            &mut self.applied,
            Applied::Completion(item),
        ))
    }

    pub(super) fn submission(
        &mut self,
        owner: &mut Expr,
        body: &mut Block,
        arms: &mut [Arm],
        locals: &Locals,
        owners: &[Name],
        moved: &mut Vec<Name>,
    ) -> Result<Type> {
        let ty = self.expr(owner, locals, None)?;
        let bound = match ty {
            Type::Realm(RealmType::Spawner(mask)) => Some(mask),
            Type::Realm(RealmType::AppScope) => None,
            _ => {
                return Err(error(
                    "E0232",
                    owner.span,
                    "submission requires an AppScope or Spawner",
                ))
            }
        };
        self.realm_write(owner.span, locals)?;
        let mut capture = self.callback_capture(locals);
        if let Some(mask) = bound {
            capture.forbidden_spawners =
                self.self_spawners(locals, locals.spawner_origin(owner), mask);
        }
        capture.register_capture_candidates(locals, owners, |ep| {
            !ep.copyable() && matches!(ep.kind, channels::Kind::Receiver | channels::Kind::Sender)
        });
        let uses = capture.capture_uses.clone();
        let saved_ctx = self.context.clone();
        self.context.context = Context::Serial;
        self.context.invocation.insert(Effect::Yields);
        let task_ty = self.check_task_body(body.span, body, capture, None);
        self.context = saved_ctx;
        let task_ty = task_ty?;
        let item = task_ty.unwrap_or(Type::Unit);
        let completion = self.completion_type(item, body.span)?;
        for name in owners {
            if !uses
                .get(&name.text)
                .is_some_and(|c| c.declaration == name.span.start && c.used.get().is_some())
            {
                continue;
            }
            let ep = locals.endpoints[&name.text];
            // Only a receiver owns queued payloads. An unsent oneshot sender
            // merely wakes the receiver when work abandons it.
            if let Some(cleanup) = self
                .token_kind(ep.item)
                .filter(|_| ep.kind == channels::Kind::Receiver)
            {
                if cleanup.close_only() {
                    return Err(error(
                        "E0230",
                        name.span,
                        if bound.is_some() {
                            "spawner work cannot capture a close-only endpoint"
                        } else {
                            "app work cannot capture a close-only endpoint"
                        },
                    )
                    .owner(name, "close_only_capture", None));
                }
                self.charge(&cleanup.contract(), locals, name.span)?;
            }
            moved.push(Name {
                text: name.text.clone(),
                span: uses[&name.text].used.get().unwrap_or(name.span),
            });
        }
        if let Some(mask) = bound {
            self.check_moved_spawners(moved, locals, mask)?;
        }
        for arm in arms
            .iter_mut()
            .filter(|a| a.variant.text == "Ok" && a.body.value.is_none())
        {
            arm.body.value = Some(Box::new(Expr {
                kind: ExprKind::Unit,
                ty: None,
                span: arm.body.span,
            }));
        }
        for arm in arms.iter_mut().filter(|a| a.variant.text == "Err") {
            let Some(expr) = arm.body.value.as_deref_mut() else {
                return Err(error(
                    "E0232",
                    arm.body.span,
                    "rejected work requires immediate dispose(work)",
                )
                .ownership("unconsumed_work"));
            };
            let ExprKind::Call(dispose, args) = &mut expr.kind else {
                return Err(error(
                    "E0232",
                    expr.span,
                    "rejected work requires immediate dispose(work)",
                )
                .ownership("unconsumed_work"));
            };
            if !arm.body.statements.is_empty()
                || dispose.text != "dispose"
                || !matches!((arm.bindings.as_slice(),args.as_slice()),([binding],[Expr {kind: ExprKind::Name(n), ..}]) if binding.text == n.text)
            {
                return Err(error(
                    "E0232",
                    expr.span,
                    "rejected work requires immediate dispose(work)",
                )
                .ownership("unconsumed_work"));
            }
            expr.kind = ExprKind::Realm(RealmExpr::Dispose(Box::new(args.pop().unwrap())));
        }
        Ok(Applied::intern(
            &mut self.applied,
            Applied::Admission(completion),
        ))
    }

    pub(super) fn realm_operation(
        &mut self,
        op: &mut RealmExpr,
        locals: &Locals,
        span: Span,
    ) -> Result<Type> {
        match op {
            RealmExpr::Spawner(n) => {
                let Some(OwnerKind::Task(mask)) = locals.owner_types.get(&n.text) else {
                    return Err(error("E0232", n.span, "spawner requires a TaskScope"));
                };
                locals.require_open(n)?;
                Ok(Type::Realm(RealmType::Spawner(*mask)))
            }
            RealmExpr::Submit(..) => Err(error(
                "E0232",
                span,
                "immediately match submission and dispose rejected work",
            )),
            RealmExpr::Dispose(work) => {
                matches_type(
                    self.expr(work, locals, None)?,
                    Type::Realm(RealmType::Work),
                    span,
                )?;
                Ok(Type::Unit)
            }
            RealmExpr::Await(c) => {
                let ty = self.expr(c, locals, None)?;
                let Some(Applied::Completion(item)) = Applied::of(ty, &self.applied) else {
                    return Err(error("E0201", span, "expected completion"));
                };
                self.charge(
                    &EffectContract {
                        invocation: [Effect::Awaits].into(),
                        authority: [Effect::Awaits].into(),
                        context: Context::Serial,
                    },
                    locals,
                    span,
                )?;
                Ok(Applied::intern(&mut self.applied, Applied::Outcome(item)))
            }
            RealmExpr::Register(body) => {
                if self.realm != packages::Realm::Server {
                    return Err(error(
                        "E0232",
                        span,
                        "bind_to_close requires a server crate",
                    ));
                }
                self.realm_write(span, locals)?;
                let saved = self.context.clone();
                self.context.invocation = Effect::ALL
                    .into_iter()
                    .filter(|e| *e != Effect::Fails)
                    .collect();
                self.context.context = Context::Serial;
                let captures = self.callback_capture(locals);
                let result = self.enclosing_result.take();
                let ty = self.block(body, captures, Some(Type::Unit))?;
                self.enclosing_result = result;
                self.context = saved;
                matches_type(ty.unwrap_or(Type::Unit), Type::Unit, body.span)?;
                Ok(Applied::intern(
                    &mut self.applied,
                    Applied::Result(Type::Unit, Type::Unit),
                ))
            }
        }
    }
}

pub(super) fn check_init(f: &Function) -> Result<()> {
    if f.name.text == "init"
        && (f.type_params > 0
            || !matches!(f.params.as_slice(), [(_, Type::Realm(RealmType::AppScope))])
            || f.inout.contains(&true)
            || f.result != Type::Unit
            || [Effect::Fails, Effect::Awaits]
                .iter()
                .any(|e| f.effects.invocation.contains(e)))
    {
        return Err(error(
            "E0232",
            f.name.span,
            "init requires one by-value AppScope, returns unit and cannot fail or await",
        ));
    }
    Ok(())
}
