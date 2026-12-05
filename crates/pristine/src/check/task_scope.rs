use super::*;

pub(super) struct ArmCheck<'a> {
    pub(super) span: Span,
    pub(super) owners: &'a [Name],
    pub(super) scopes: &'a [Name],
    pub(super) hint: Option<Type>,
    pub(super) structured: bool,
}

impl Checker {
    pub(super) fn callback_capture(&self, locals: &Locals) -> Locals {
        let mut capture = locals.clone();
        capture.instance_facts.forget_guards();
        for state in capture.scopes.values_mut() {
            *state = tasks::ScopeState::Captured;
        }
        capture
            .captured_places
            .extend(capture.places.keys().cloned());
        capture.places.clear();
        capture.endpoints.retain(|_, ep| ep.copyable());
        capture.arm_owners.clear();
        capture.arm_places.clear();
        capture.arm_result = false;
        capture.capture_uses.clear();
        capture.task_defer = false;
        capture.receiver_outer = None;
        capture.incoming.clear();
        capture.incoming_endpoints.clear();
        capture
    }

    pub(super) fn spawn(
        &mut self,
        n: &Name,
        body: &mut Block,
        locals: &mut Locals,
        owners: &[Name],
        moved: &mut Vec<Name>,
        hint: Option<Type>,
    ) -> Result<Type> {
        locals.require_open(n)?;
        let OwnerKind::Task(mask) = locals.owner_types[&n.text] else { unreachable!() };
        let origin = locals.scope_origins.get(&n.text).copied();
        let forbidden = self.self_spawners(locals, origin, mask);
        let outer = std::mem::replace(&mut locals.forbidden_spawners, forbidden);
        let result = self.arm(
            body,
            locals,
            moved,
            None,
            ArmCheck {
                span: n.span,
                owners,
                scopes: &[],
                hint,
                structured: false,
            },
        );
        locals.forbidden_spawners = outer;
        let item = result?;
        let completion = self.completion_type(item, body.span)?;
        self.check_moved_spawners(moved, locals, mask)?;
        Ok(completion)
    }

    pub(super) fn arm(
        &mut self,
        body: &mut Block,
        locals: &mut Locals,
        moved: &mut Vec<Name>,
        accesses: Option<&mut HashMap<String, Access>>,
        cfg: ArmCheck<'_>,
    ) -> Result<Type> {
        let ArmCheck { span, owners, scopes, hint, structured } = cfg;
        let mut capture = self.callback_capture(locals);
        capture.arm_result = structured;
        if accesses.is_some() {
            for (name, depth) in &locals.places {
                if matches!(
                    locals.types.get(name),
                    Some(
                        Type::Int
                            | Type::I32
                            | Type::U32
                            | Type::Number
                            | Type::Bool
                            | Type::String
                    )
                ) {
                    capture.captured_places.remove(name);
                    capture.places.insert(name.clone(), *depth);
                    capture.arm_places.insert(name.clone(), Default::default());
                }
            }
        }
        let places = capture.arm_places.clone();
        for n in scopes {
            if n.text.starts_with("0branches_") || locals.scopes[&n.text] != tasks::ScopeState::Open
            {
                continue;
            }
            capture
                .scopes
                .insert(n.text.clone(), tasks::ScopeState::Open);
            capture.incoming.push(n.clone());
            capture
                .arm_owners
                .insert(n.text.clone(), Default::default());
        }
        let scope_uses = capture.arm_owners.clone();
        for name in owners {
            if locals.shadows_capture(name) {
                continue;
            }
            let ep = locals.endpoints[&name.text];
            if !(structured && ep.kind == channels::Kind::Receiver
                || ep.kind == channels::Kind::Sender && ep.one
                || ep.kind == channels::Kind::Payload && self.owned_record(ep.item))
            {
                continue;
            }
            capture.endpoints.insert(name.text.clone(), ep);
            if !ep.consumed {
                capture.incoming_endpoints.push(name.clone());
            }
            capture.capture_uses.insert(
                name.text.clone(),
                CaptureCandidate {
                    declaration: name.span.start,
                    consumed_at_entry: ep.consumed,
                    used: Default::default(),
                    shadowed: false,
                },
            );
        }
        let uses = capture.capture_uses.clone();
        let ty = self
            .check_task_body(span, body, capture, hint)?
            .unwrap_or(Type::Unit);
        if let Some(accesses) = accesses {
            for (name, flag) in places {
                let Some(mode) = flag.get() else {
                    continue;
                };
                if accesses
                    .get(&name)
                    .is_some_and(|prior| *prior == Access::Write || mode == Access::Write)
                {
                    return Err(error(
                        "E0230",
                        body.span,
                        format!("conflicting arm access to mutable place '{name}'"),
                    ));
                }
                accesses.insert(name.clone(), mode);
                if let Some(outer) = locals.arm_places.get(&name) {
                    outer.set(outer.get().max(Some(mode)));
                }
            }
        }
        for n in scopes {
            if scope_uses.get(&n.text).is_some_and(|used| used.get()) {
                consume_owner(n, scopes, locals)?;
                moved.push(n.clone());
            }
        }
        for name in owners {
            if uses
                .get(&name.text)
                .is_some_and(|c| c.declaration == name.span.start && c.used.get())
            {
                if locals.places.contains_key(&name.text)
                    || locals.captured_places.contains(&name.text)
                {
                    return Err(error(
                        "E0230",
                        name.span,
                        "task cannot capture a mutable place",
                    ));
                }
                locals.endpoints.get_mut(&name.text).unwrap().consumed = true;
                moved.push(name.clone());
            }
        }
        Ok(ty)
    }

    pub(super) fn arm_tail(
        &mut self,
        e: &mut Expr,
        hint: Option<Type>,
        locals: &mut Locals,
        owned: &[Name],
    ) -> Result<()> {
        let owner = match &mut e.kind {
            ExprKind::Variant(n, args) if n.text == "Some" => args.first_mut(),
            _ => Some(&mut *e),
        };
        if let Some(owner) = owner {
            if let ExprKind::Name(n) = &owner.kind {
                if let Some(kind) = locals.owner_types.get(&n.text).copied() {
                    consume_owner(n, owned, locals)?;
                    owner.ty = Some(Type::Owner(kind));
                    owner.kind = ExprKind::MoveField(n.clone());
                }
            }
        }
        if let ExprKind::Variant(n, args) = &e.kind {
            let token = match (n.text.as_str(), args.as_slice()) {
                ("Some", [arg]) if matches!(arg.kind, ExprKind::MoveField(_)) => arg.ty,
                ("None", []) => hint.and_then(|t| match Applied::of(t, &self.applied) {
                    Some(Applied::Option(inner)) => Some(inner),
                    _ => None,
                }),
                _ => None,
            };
            if let Some(inner @ Type::Owner(OwnerKind::Token { .. })) = token {
                let ty = Applied::intern(&mut self.applied, Applied::Option(inner));
                if let Some(wanted) = hint {
                    matches_type(ty, wanted, e.span)?;
                }
                e.ty = Some(ty);
                e.kind = ExprKind::CheckedPayload(Box::new(e.clone()));
            }
        }
        Ok(())
    }

    pub(super) fn task_body(
        &mut self,
        span: Span,
        body: &mut Block,
        capture: Locals,
    ) -> Result<Option<Type>> {
        self.check_task_body(span, body, capture, None)
    }

    fn check_task_body(
        &mut self,
        span: Span,
        body: &mut Block,
        mut capture: Locals,
        hint: Option<Type>,
    ) -> Result<Option<Type>> {
        if capture.failure_depth != 0 {
            return Err(error(
                "E0222",
                span,
                "spawn is forbidden in a failure context",
            ));
        }
        capture.task_defer = true;
        let result = self.enclosing_result.take();
        let awaits = self.context.invocation.remove(&Effect::Awaits);
        let ty = self.block(body, capture, hint)?;
        if awaits {
            self.context.invocation.insert(Effect::Awaits);
        }
        self.enclosing_result = result;
        Ok(ty)
    }

    pub(super) fn lexical_deinit(
        &mut self,
        span: Span,
        body: &mut Block,
        locals: &Locals,
    ) -> Result<()> {
        let outer = std::mem::take(&mut self.authority);
        let result = self.enclosing_result.take();
        self.acquires = false;
        let mut captures = locals.clone();
        captures.nonzero.clear();
        let context = self.context.context;
        self.context.context = context.max(Context::NoYield);
        self.cleanup_body(body, captures)?;
        self.enclosing_result = result;
        self.context.context = context;
        check_deinit_effects(&self.authority, self.acquires, span)?;
        self.authority.extend(outer);
        self.acquires = true;
        Ok(())
    }

    pub(super) fn defer(
        &mut self,
        span: Span,
        body: &mut Block,
        locals: &Locals,
        can_defer: bool,
    ) -> Result<()> {
        if !can_defer {
            return Err(error(
                "E0230",
                span,
                "defer requires the immediate body of a spawned task",
            ));
        }
        self.cleanup_body(body, locals.clone())
    }

    fn cleanup_body(&mut self, body: &mut Block, mut captures: Locals) -> Result<()> {
        captures.instance_facts.forget_guards();
        captures.receiver_outer = None;
        captures.capture_uses.clear();
        captures.endpoints.retain(|_, ep| ep.copyable());
        for state in captures.scopes.values_mut() {
            *state = tasks::ScopeState::Captured;
        }
        if self
            .block(body, captures, Some(Type::Unit))?
            .is_some_and(|t| t != Type::Unit)
        {
            return Err(error("E0201", body.span, "cleanup requires a unit body"));
        }
        Ok(())
    }
}
