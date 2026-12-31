use super::*;

impl Checker {
    pub(super) fn branch_endpoints(locals: &Locals, owners: &[Name]) -> Vec<Name> {
        owners
            .iter()
            .filter(|n| {
                if locals.shadows_capture(n) {
                    return false;
                }
                let ep = locals.endpoints[&n.text];
                !ep.consumed
                    && !ep.copyable()
                    && matches!(ep.kind, channels::Kind::Sender | channels::Kind::Payload)
            })
            .cloned()
            .collect()
    }
    pub(super) fn block(
        &mut self,
        b: &mut Block,
        locals: Locals,
        hint: Option<Type>,
    ) -> Result<Option<Type>> {
        self.block_moves(b, locals, hint, &[], &mut HashSet::new())
    }

    pub(super) fn finite_loop(
        &mut self,
        n: &Name,
        item: Type,
        body: &mut Block,
        locals: &Locals,
    ) -> Result<()> {
        let mut inner = locals.clone();
        inner.reserve_slots(4, n.span)?;
        inner
            .nonzero
            .retain(|name| !inner.places.contains_key(name));
        inner.receiver_outer = Some(
            locals
                .endpoints
                .keys()
                .chain(locals.scopes.keys())
                .cloned()
                .collect(),
        );
        bind(&mut inner, n, item)?;
        if let Some(ty) = self.block(body, inner, Some(Type::Unit))? {
            matches_type(ty, Type::Unit, body.span)?;
        }
        if let Some(tail) = body.value.take() {
            body.statements.push(Statement::Discard(*tail));
        }
        Ok(())
    }

    pub(super) fn block_moves(
        &mut self,
        b: &mut Block,
        locals: Locals,
        hint: Option<Type>,
        inherited: &[Name],
        moved: &mut HashSet<String>,
    ) -> Result<Option<Type>> {
        with_stack(|| self.block_inner(b, locals, hint, inherited, moved))
    }

    fn block_inner(
        &mut self,
        b: &mut Block,
        mut locals: Locals,
        hint: Option<Type>,
        inherited: &[Name],
        moved: &mut HashSet<String>,
    ) -> Result<Option<Type>> {
        let connection_result = std::mem::take(&mut locals.connection_result);
        let can_defer = std::mem::take(&mut locals.task_defer);
        let arm_result = std::mem::take(&mut locals.arm_result);
        let mut owned = std::mem::take(&mut locals.incoming);
        for n in &owned {
            if locals.arm_owners.contains_key(&n.text) {
                continue;
            }
            self.charge(&locals.owner_types[&n.text].contract(), &locals, n.span)?;
        }
        let mut channel_owners = std::mem::take(&mut locals.incoming_endpoints);
        channel_owners.extend_from_slice(inherited);
        for n in &channel_owners {
            let ep = locals.endpoints[&n.text];
            if !locals.capture_uses.contains_key(&n.text)
                && ep.kind == channels::Kind::Payload
                && self.owned_record(ep.item)
            {
                self.record_effects(ep.item, &locals, n.span)?;
            }
        }
        for s in &mut b.statements {
            let mutable_record = match s {
                Statement::Var(n, _, _) => Some(n.clone()),
                _ => None,
            };
            if self.record_statement(s, &mut locals, &mut owned, &mut channel_owners)? {
                if let Some(n) = mutable_record {
                    locals.places.insert(n.text, locals.failure_depth);
                }
                continue;
            }
            if matches!(s, Statement::Channel(..)) {
                self.acquires = true;
            }
            if self.channel_statement(s, &mut locals, &mut channel_owners, &owned)? {
                continue;
            }
            if let Statement::IndexSet(place, key, value) = s {
                let place = place.clone();
                let ty = self.writable_place(&place, &locals)?;
                match Applied::of(ty, &self.applied) {
                    Some(Applied::Map(k, v)) => {
                        let paths = self.key_paths(k, key.span)?;
                        matches_type(self.expr(key, &locals, Some(k))?, k, key.span)?;
                        matches_type(self.expr(value, &locals, Some(v))?, v, value.span)?;
                        let (key, value) = (take_expr(key), take_expr(value));
                        *s = Statement::MapSet(place, key, value, paths);
                    }
                    Some(Applied::Array(item)) => {
                        matches_type(
                            self.expr(key, &locals, Some(Type::Int))?,
                            Type::Int,
                            key.span,
                        )?;
                        matches_type(self.expr(value, &locals, Some(item))?, item, value.span)?;
                        let (key, value) = (take_expr(key), take_expr(value));
                        *s = Statement::ArraySet(place, key, value);
                    }
                    _ => {
                        return Err(error(
                            "E0201",
                            place.root.span,
                            "index assignment requires a Map or Array",
                        ));
                    }
                }
                continue;
            }
            if let Statement::Discard(e) = s {
                if let Some(write) = self.map_write(e, &locals)? {
                    *s = write;
                    continue;
                }
            }
            if let Statement::ForArray(..) = s {
                let Statement::ForArray(n, mut source, mut body) = std::mem::replace(
                    s,
                    Statement::Assert(Expr {
                        kind: ExprKind::Unit,
                        span: Span { start: 0, end: 0 },
                        ty: None,
                    }),
                ) else {
                    unreachable!()
                };
                let ty = self.expr(&mut source, &locals, None)?;
                match Applied::of(ty, &self.applied) {
                    Some(Applied::Array(item)) => {
                        self.finite_loop(&n, item, &mut body, &locals)?;
                        *s = Statement::ForArray(n, source, body);
                    }
                    Some(Applied::Set(item)) => {
                        let paths = if matches!(item, Type::Nominal(_) | Type::Applied(_)) {
                            Some(self.key_paths(item, source.span)?)
                        } else {
                            None
                        };
                        self.finite_loop(&n, item, &mut body, &locals)?;
                        *s = Statement::ForSet(n, source, body, paths);
                    }
                    _ => {
                        return Err(error(
                            "E0201",
                            source.span,
                            "expected an array or set to iterate",
                        ));
                    }
                }
                continue;
            }
            let mutable = matches!(s, Statement::Var(..));
            match s {
                Statement::ForArray(..)
                | Statement::ForSet(..)
                | Statement::ForReceiver(..)
                | Statement::ForOwnerMap(..)
                | Statement::UnpackRecord(..)
                | Statement::DrainOwnerMap(..)
                | Statement::MoveEndpoint(..)
                | Statement::PayloadLet(..)
                | Statement::Channel(..)
                | Statement::SenderCopy(..)
                | Statement::FinishQueue(..)
                | Statement::ForDrained(..) => unreachable!(),
                Statement::ForMap(key, item, source, body) => {
                    let ty = self.expr(source, &locals, None)?;
                    let Some(Applied::Map(key_ty, value_ty)) = Applied::of(ty, &self.applied)
                    else {
                        return Err(error("E0201", source.span, "pair iteration requires a map"));
                    };
                    let flat_key = matches!(
                        key_ty,
                        Type::String
                            | Type::Bytes
                            | Type::Int
                            | Type::I32
                            | Type::U32
                            | Type::Bool
                            | Type::Engine(
                                engine::HandleClass::Player | engine::HandleClass::Instance
                            )
                    ) || matches!(key_ty, Type::Nominal(id) if self.declarations.get(&id).is_some_and(|d| !d.resource && matches!(&d.shape, Shape::Enum(vs) if vs.iter().all(|v| v.1.is_empty()))));
                    if !flat_key {
                        return Err(error(
                            "E0201",
                            source.span,
                            "pair iteration requires a scalar, Player, Instance, or payload-free enum key",
                        ));
                    }
                    let mut inner = locals.clone();
                    bind(&mut inner, key, key_ty)?;
                    self.finite_loop(item, value_ty, body, &inner)?;
                }
                Statement::ForRange(n, first, end, body) => {
                    for bound in [first, end] {
                        matches_type(
                            self.expr(bound, &locals, Some(Type::Int))?,
                            Type::Int,
                            bound.span,
                        )?;
                    }
                    self.finite_loop(n, Type::Int, body, &locals)?;
                }
                Statement::WhileBounded(cond, bound, body) => {
                    matches_type(
                        self.expr(bound, &locals, Some(Type::Int))?,
                        Type::Int,
                        bound.span,
                    )?;
                    let mut cond_locals = locals.clone();
                    cond_locals
                        .nonzero
                        .retain(|name| !cond_locals.places.contains_key(name));
                    matches_type(
                        self.expr(cond, &cond_locals, Some(Type::Bool))?,
                        Type::Bool,
                        cond.span,
                    )?;
                    let mut inner = cond_locals.guarded(cond, true);
                    inner.reserve_slots(2, cond.span)?;
                    inner.receiver_outer = Some(
                        locals
                            .endpoints
                            .keys()
                            .chain(locals.scopes.keys())
                            .cloned()
                            .collect(),
                    );
                    if let Some(ty) = self.block(body, inner, Some(Type::Unit))? {
                        matches_type(ty, Type::Unit, body.span)?;
                    }
                    if let Some(tail) = body.value.take() {
                        body.statements.push(Statement::Discard(*tail));
                    }
                }
                Statement::OpenScope(n, kind, cleanup) => {
                    self.acquire_owner(n, *kind, cleanup.as_mut(), &mut locals, &mut owned)?;
                    if matches!(kind, OwnerKind::Task(_)) {
                        locals.scope_origins.insert(n.text.clone(), n.span.start);
                    }
                }
                Statement::MoveOwner(new, old) => {
                    consume_owner(old, &owned, &mut locals)?;
                    if let Some(origin) = locals.scope_origins.get(&old.text).copied() {
                        locals.scope_origins.insert(new.text.clone(), origin);
                    }
                    locals.introduce_owner(new, locals.owner_types[&old.text], &mut owned)?;
                }
                Statement::Own(parent, child)
                    if matches!(
                        locals.types.get(&parent.text),
                        Some(Type::Realm(RealmType::AppScope | RealmType::Lifetime))
                    ) =>
                {
                    self.app_own(parent, child, &mut locals, &owned)?;
                }
                Statement::Own(parent, child) => {
                    self.scope_own(parent, child, &mut locals, &owned)?
                }
                Statement::PassOwner(op, n) => self.pass_owner(op, n, &mut locals, &owned)?,
                Statement::Branch(n, body, moved) => {
                    self.charge(&tasks::scope_contract(), &locals, n.span)?;
                    locals.require_open(n)?;
                    let ty = self.arm(
                        body,
                        &mut locals,
                        moved,
                        None,
                        task_scope::ArmCheck {
                            span: n.span,
                            owners: &channel_owners,
                            scopes: &owned,
                            hint: Some(Type::Unit),
                            structured: true,
                        },
                    )?;
                    matches_type(ty, Type::Unit, body.span)?;
                }
                Statement::Group {
                    race,
                    arms,
                    bindings,
                    hint: annotation,
                    types,
                } => {
                    let span = arms[0].0.span;
                    self.charge(&tasks::scope_contract(), &locals, span)?;
                    self.acquires = true;
                    let tail_hint = bindings
                        .first()
                        .filter(|n| n.text.starts_with("0group_"))
                        .and(hint);
                    let tuple_hints = match tail_hint.and_then(|t| Applied::of(t, &self.applied)) {
                        Some(Applied::Tuple(items)) => items,
                        _ => vec![],
                    };
                    let mut accesses = HashMap::new();
                    for (index, (body, moved)) in arms.iter_mut().enumerate() {
                        let expected = if *race {
                            annotation.or(tail_hint).or_else(|| types.first().copied())
                        } else {
                            tuple_hints.get(index).copied()
                        };
                        let ty = self.arm(
                            body,
                            &mut locals,
                            moved,
                            Some(&mut accesses),
                            task_scope::ArmCheck {
                                span: body.span,
                                owners: &channel_owners,
                                scopes: &owned,
                                hint: expected,
                                structured: true,
                            },
                        )?;
                        if let Some(t) = expected {
                            matches_type(ty, t, body.span)?;
                        }
                        if bindings.is_empty() {
                            matches_type(ty, Type::Unit, body.span)?;
                        }
                        if resource::is_affine(ty, &self.applied, &self.declarations)
                            && !matches!(ty, Type::Owner(_))
                            && !self.owned_record(ty)
                            && self.token_kind(ty).is_none()
                        {
                            return Err(error(
                                "E0232",
                                body.span,
                                "unsupported structured result ownership",
                            ));
                        }
                        types.push(ty);
                    }
                    if !*race
                        && tail_hint == Some(Type::Unit)
                        && types.iter().all(|t| *t == Type::Unit)
                    {
                        if let Some(value) = &mut b.value {
                            value.kind = ExprKind::Unit;
                        }
                    }
                    for (name, ty) in bindings.iter().zip(types) {
                        if let Type::Owner(kind) = *ty {
                            self.charge(&kind.contract(), &locals, name.span)?;
                            locals.introduce_owner(name, kind, &mut owned)?;
                        } else if self.owned_record(*ty) || self.token_kind(*ty).is_some() {
                            if let Some(kind) = self.token_kind(*ty) {
                                self.charge(&kind.contract(), &locals, name.span)?;
                            } else {
                                self.record_effects(*ty, &locals, name.span)?;
                            }
                            channel::introduce(
                                &mut locals,
                                &mut channel_owners,
                                name,
                                channels::Endpoint {
                                    kind: channels::Kind::Payload,
                                    item: *ty,
                                    one: false,
                                    consumed: false,
                                    consumed_at: None,
                                },
                            )?;
                        } else {
                            bind(&mut locals, name, *ty)?;
                        }
                    }
                }
                Statement::Spawn(n, body, moved) => {
                    if !matches!(locals.owner_types.get(&n.text), Some(OwnerKind::Task(_))) {
                        return Err(error("E0232", n.span, "spawn requires a task scope"));
                    }
                    self.spawn(n, body, &mut locals, &channel_owners, moved, None)?;
                }
                Statement::Defer(span, body, task_scoped) => {
                    *task_scoped = can_defer;
                    if can_defer {
                        self.cleanup_body(body, locals.clone())?;
                    } else {
                        self.lexical_deinit(*span, body, &locals)?;
                    }
                }
                Statement::Drain(n, cancel) => {
                    if let Some(kind) = locals.owner_types.get(&n.text) {
                        if !kind.close_only() || (!*cancel && !matches!(kind, OwnerKind::Task(_))) {
                            return Err(error(
                                "E0232",
                                n.span,
                                "invalid cleanup operation for this owner",
                            ));
                        }
                    }
                    locals.require_open(n)?;
                    if !owned.iter().any(|o| o.text == n.text) {
                        return Err(error(
                            "E0230",
                            n.span,
                            "drain TaskScope in its declaring block",
                        ));
                    }
                    locals
                        .scopes
                        .insert(n.text.clone(), tasks::ScopeState::Closed(n.span));
                }
                Statement::Let(name, annot, e) | Statement::Var(name, annot, e) => {
                    let ty = if let ExprKind::Realm(RealmExpr::Submit(owner, body, _, moved)) =
                        &mut e.kind
                    {
                        let ExprKind::Name(n) = &owner.kind else {
                            return Err(error("E0232", owner.span, "expected task scope"));
                        };
                        let Some(kind @ OwnerKind::Task(_)) =
                            locals.owner_types.get(&n.text).copied()
                        else {
                            return Err(error(
                                "E0232",
                                owner.span,
                                "immediately match submission and dispose rejected work",
                            ));
                        };
                        owner.ty = Some(Type::Owner(kind));
                        let hint = annot.and_then(|t| match Applied::of(t, &self.applied) {
                            Some(Applied::Completion(item)) => Some(item),
                            _ => None,
                        });
                        let ty = self.spawn(n, body, &mut locals, &channel_owners, moved, hint)?;
                        e.ty = Some(ty);
                        ty
                    } else {
                        if !mutable {
                            self.connection_capture(e, &mut locals, &owned)?;
                        }
                        self.expr_result(e, &locals, *annot, !mutable)?
                    };
                    if let Some(expected) = annot {
                        matches_type(ty, *expected, e.span)?;
                    }
                    if ty == Type::Owner(OwnerKind::Connection) {
                        self.acquire_owner(
                            name,
                            OwnerKind::Connection,
                            None,
                            &mut locals,
                            &mut owned,
                        )?;
                        continue;
                    }
                    bind(&mut locals, name, ty)?;
                    if !mutable && !self.may_acquire(e, &locals) {
                        locals.nonacquiring_bindings.insert(name.text.clone());
                    }
                    if !mutable && (ty == Type::Int || ty.is_number()) {
                        if let Some(value) = arithmetic::constant_number(e, &locals) {
                            locals.constant_numbers.insert(name.text.clone(), value);
                        } else if locals.nonzero_by_bounds(e) {
                            locals.nonzero.insert(name.text.clone());
                        }
                    }
                    if !mutable && matches!(ty, Type::Realm(RealmType::Spawner(_))) {
                        if let Some(origin) = locals.spawner_origin(e) {
                            locals.scope_origins.insert(name.text.clone(), origin);
                        }
                    }
                    if mutable {
                        locals
                            .places
                            .insert(name.text.clone(), locals.failure_depth);
                    }
                }
                Statement::LetTuple(names, e) => {
                    let ty = self.expr(e, &locals, None)?;
                    let Some(Applied::Tuple(items)) = Applied::of(ty, &self.applied) else {
                        return Err(error(
                            "E0201",
                            e.span,
                            "expected a tuple value to destructure",
                        ));
                    };
                    if items.len() != names.len() {
                        return Err(error(
                            "E0201",
                            e.span,
                            format!(
                                "tuple has {} element(s), but pattern binds {}",
                                items.len(),
                                names.len()
                            ),
                        ));
                    }
                    let mut seen = HashSet::new();
                    for (name, item_ty) in names.iter().zip(items) {
                        if name.text == "_" {
                            continue;
                        }
                        if !seen.insert(&name.text) {
                            return Err(error(
                                "E0202",
                                name.span,
                                "duplicate binding in tuple pattern",
                            ));
                        }
                        bind(&mut locals, name, item_ty)?;
                    }
                }
                Statement::MapSet(..)
                | Statement::MapRemove(..)
                | Statement::IndexSet(..)
                | Statement::ArraySet(..) => {
                    unreachable!("index writes are lowered during checking")
                }
                Statement::If(binding, c, a, b) => {
                    let (yes, no) = self.branch_scopes(binding.as_ref(), c, &locals)?;
                    let available = Self::branch_endpoints(&locals, &channel_owners);
                    let mut left = HashSet::new();
                    let mut right = HashSet::new();
                    self.block_moves(a, yes, None, &available, &mut left)?;
                    self.block_moves(b, no, None, &available, &mut right)?;
                    let a_exits = block_always_returns(a)
                        || (locals.receiver_outer.is_some() && exits_iteration(a));
                    let b_exits = block_always_returns(b)
                        || (locals.receiver_outer.is_some() && exits_iteration(b));
                    let fallthrough = if a_exits {
                        right
                    } else if left == right || b_exits {
                        left
                    } else {
                        return Err(error(
                            "E0230",
                            c.span,
                            "both branches must consume the same endpoints",
                        ));
                    };
                    for name in fallthrough {
                        locals.endpoints.get_mut(&name).unwrap().consumed = true;
                    }
                    if binding.is_none() {
                        if a_exits && b.statements.is_empty() && b.value.is_none() {
                            locals.record_guard(c, false);
                        } else if b_exits && a.statements.is_empty() && a.value.is_none() {
                            locals.record_guard(c, true);
                        }
                    }
                }
                Statement::Assign(name, e) => {
                    let ty = self.writable_place(name, &locals)?;
                    matches_type(self.expr(e, &locals, Some(ty))?, ty, e.span)?;
                }
                Statement::Discard(e) => {
                    self.expr(e, &locals, None)?;
                }
                Statement::Assert(e) => {
                    matches_type(self.expr(e, &locals, None)?, Type::Bool, e.span)?;
                }
            }
        }
        let hint = hint.or_else(|| {
            if !arm_result {
                return None;
            }
            let e = b.value.as_ref()?;
            let ty = match &e.kind {
                ExprKind::Name(n) => locals.endpoints.get(&n.text)?.item,
                ExprKind::Construct(ty, ..) => *ty,
                _ => self.anchor(e, &locals)?,
            };
            self.owned_record(ty).then_some(ty)
        });
        if let Some(e) = b.value.as_mut() {
            if arm_result {
                self.arm_tail(e, hint, &mut locals, &owned)?;
            }
            if !self.record_tail(e, hint, &mut locals, &owned, &channel_owners)? {
                self.channel_consume(e, &mut locals, &channel_owners, &owned)?;
            }
        }
        let value = b
            .value
            .as_mut()
            .map(|e| {
                if connection_result {
                    self.connection_capture(e, &mut locals, &owned)?;
                    if let ExprKind::Name(n) = &e.kind {
                        if locals.owner_types.get(&n.text) == Some(&OwnerKind::Connection) {
                            consume_owner(n, &owned, &mut locals)?;
                            e.kind = ExprKind::MoveField(n.clone());
                            e.ty = Some(Type::Owner(OwnerKind::Connection));
                        }
                    }
                }
                self.expr_result(e, &locals, hint, connection_result)
            })
            .transpose()?;
        for owner in &channel_owners {
            if locals.shadows_capture(owner) {
                continue;
            }
            if inherited
                .iter()
                .any(|n| n.text == owner.text && n.span == owner.span)
            {
                if locals.endpoints[&owner.text].consumed {
                    moved.insert(owner.text.clone());
                }
                continue;
            }
            let ep = locals.endpoints[&owner.text];
            if let Some(candidate) = locals
                .capture_uses
                .get(&owner.text)
                .filter(|c| c.declaration == owner.span.start)
            {
                if ep.consumed {
                    candidate.used.set(Some(
                        ep.consumed_at
                            .or(candidate.used.get())
                            .unwrap_or(owner.span),
                    ));
                }
                if candidate.used.get().is_none() {
                    continue;
                }
                if ep.kind == channels::Kind::Payload && self.owned_record(ep.item) {
                    self.record_effects(ep.item, &locals, owner.span)?;
                }
                if ep.kind == channels::Kind::Receiver {
                    if let Some(kind) = self.token_kind(ep.item) {
                        self.charge(&kind.contract(), &locals, owner.span)?;
                    }
                }
            }
            if ep.obligation()
                || ep.kind == channels::Kind::Drained
                    && !ep.consumed
                    && resource::is_affine(ep.item, &self.applied, &self.declarations)
            {
                let message = match ep.kind {
                    channels::Kind::Payload => "channel payload must be moved or released",
                    channels::Kind::Drained => "iterate the Drained to handle its owned payloads",
                    _ => "channel endpoint must be consumed",
                };
                return Err(error("E0230", owner.span, message).owner(owner, "unconsumed", None));
            }
        }
        for n in owned {
            if let Some(used) = locals.arm_owners.get(&n.text) {
                if locals.scopes[&n.text] == tasks::ScopeState::Open && used.get() {
                    return Err(error(
                        "E0230",
                        n.span,
                        "captured owner must be consumed by its arm",
                    ));
                }
                if matches!(locals.scopes[&n.text], tasks::ScopeState::Closed(_)) {
                    used.set(true);
                    self.charge(&locals.owner_types[&n.text].contract(), &locals, n.span)?;
                }
                continue;
            }
            if n.text.starts_with("0branches_") {
                continue;
            }
            if locals.scopes[&n.text] == tasks::ScopeState::Open {
                return Err(
                    if matches!(locals.owner_types[&n.text], OwnerKind::Task(_)) {
                        error("E0230", n.span, "TaskScope must be closed or joined")
                    } else {
                        error("E0232", n.span, "resource must be consumed")
                    }
                    .owner(&n, "unconsumed", None),
                );
            }
        }
        Ok(value)
    }
    pub(super) fn branch_scopes(
        &mut self,
        binding: Option<&Name>,
        cond: &mut Expr,
        locals: &Locals,
    ) -> Result<(Locals, Locals)> {
        if let Some(name) = binding {
            let ty = self.expr(cond, &locals.speculative(), None)?;
            let mut no = locals.clone();
            no.reserve_slots(2, name.span)?;
            let mut yes = no.clone();
            bind(&mut yes, name, ty)?;
            Ok((yes, no))
        } else {
            matches_type(self.expr(cond, locals, None)?, Type::Bool, cond.span)?;
            Ok((locals.guarded(cond, true), locals.guarded(cond, false)))
        }
    }

    pub(super) fn value_block(
        &mut self,
        b: &mut Block,
        locals: Locals,
        hint: Option<Type>,
    ) -> Result<Type> {
        let always_ret = block_always_returns(b);
        match self.block(b, locals, hint)? {
            Some(ty) => Ok(ty),
            None if always_ret => Ok(hint.unwrap_or(Type::Unit)),
            None => Err(error("E0203", b.span, "expected a block result")),
        }
    }
    // A literal-only arithmetic tree takes its type from a concrete operand
    // or an annotation. Already-typed bindings and calls keep their own type.
}
