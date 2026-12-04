use super::*;
use channels::{Endpoint, Kind};

impl Checker {
    pub(super) fn owned_record(&self, ty: Type) -> bool {
        matches!(ty,Type::Nominal(id) if matches!(self.declarations.get(&id).map(|d| &d.shape),Some(Shape::Record(_))))
            && resource::is_affine(ty, &self.applied, &self.declarations)
    }

    fn fields(&self, ty: Type, span: Span) -> Result<Fields> {
        let Type::Nominal(id) = ty else {
            return Err(error("E0232", span, "expected an owned record"));
        };
        let Shape::Record(fields) = &self.declarations[&id].shape else {
            return Err(error("E0232", span, "expected a record"));
        };
        Ok(fields.clone())
    }

    pub(super) fn record_effects(&mut self, ty: Type, locals: &Locals, span: Span) -> Result<()> {
        for (_, t) in self.fields(ty, span)? {
            if let Type::Owner(kind) = t {
                self.charge(&kind.contract(), locals, span)?;
            } else if let Some(Applied::Endpoint(_, item, _)) = Applied::of(t, &self.applied) {
                self.check_channel_payload(item, span)?;
                self.charge(&channels::mutation_contract(), locals, span)?;
                if let Some(kind) = self.token_kind(item) {
                    self.charge(&kind.contract(), locals, span)?;
                }
            } else if resource::is_affine(t, &self.applied, &self.declarations) {
                return Err(error("E0232", span, "unsupported owned record field"));
            }
        }
        Ok(())
    }

    fn payload_local(
        locals: &mut Locals,
        owners: &mut Vec<Name>,
        n: &Name,
        ty: Type,
    ) -> Result<()> {
        channel::introduce(
            locals,
            owners,
            n,
            Endpoint {
                kind: Kind::Payload,
                item: ty,
                one: false,
                consumed: false,
            },
        )
    }

    fn consume_record_local(
        &self,
        n: &Name,
        ty: Type,
        locals: &mut Locals,
        owners: &[Name],
    ) -> Result<()> {
        locals.record_endpoint_use(n);
        let ep = locals
            .endpoints
            .get_mut(&n.text)
            .filter(|e| e.kind == Kind::Payload && e.item == ty && !e.consumed);
        if locals.failure_depth != 0 || !owners.iter().any(|o| o.text == n.text) || ep.is_none() {
            return Err(error("E0232", n.span, "expected an available local owner"));
        }
        ep.unwrap().consumed = true;
        Ok(())
    }

    fn record_call(
        &mut self,
        e: &mut Expr,
        locals: &mut Locals,
        owners: &[Name],
    ) -> Result<Option<Type>> {
        let ExprKind::Call(op, args) = &mut e.kind else {
            return Ok(None);
        };
        if locals.types.contains_key(&op.text) {
            return Ok(None);
        }
        let Some(sig) = self.functions.get(&op.text) else {
            return Ok(None);
        };
        let returns = self.owned_record(sig.result);
        if !returns && !sig.params.iter().any(|t| self.owned_record(*t)) {
            return Ok(None);
        }
        let sig = self.ready_signature(op)?;
        if sig.params.len() != args.len()
            || sig.inout.contains(&true)
            || sig.effects.invocation.contains(&Effect::Fails)
            || sig.generic
            || locals.failure_depth != 0
        {
            return Err(error(
                "E0232",
                op.span,
                "expected an unconditional concrete record transfer",
            ));
        }
        for (arg, t) in args.iter_mut().zip(sig.params) {
            if self.owned_record(t) {
                let ExprKind::Name(n) = &arg.kind else {
                    return Err(error("E0232", arg.span, "pass a local owned record"));
                };
                self.consume_record_local(n, t, locals, owners)?;
                arg.kind = ExprKind::MoveRecord(n.clone());
                arg.ty = Some(t);
            } else {
                matches_type(self.expr(arg, locals, Some(t))?, t, arg.span)?;
            }
        }
        self.charge(&sig.effects, locals, op.span)?;
        self.acquires |= sig.acquires;
        op.text = sig.symbol;
        e.ty = Some(sig.result);
        e.kind = ExprKind::CheckedPayload(Box::new(e.clone()));
        Ok(Some(sig.result))
    }

    fn pack(
        &mut self,
        e: &mut Expr,
        locals: &mut Locals,
        scopes: &[Name],
        owners: &[Name],
    ) -> Result<Option<Type>> {
        let ExprKind::Construct(ty, None, args, base) = &mut e.kind else {
            return Ok(None);
        };
        let ty = *ty;
        if !self.owned_record(ty) {
            return Ok(None);
        }
        self.record_effects(ty, locals, e.span)?;
        if base.is_some() || locals.failure_depth != 0 {
            return Err(error(
                "E0232",
                e.span,
                "construct every owned record field directly",
            ));
        }
        let mut fields = self.fields(ty, e.span)?;
        let mut packed = Vec::new();
        for (name, arg) in args {
            let field = name.as_ref().unwrap();
            let index = fields
                .iter()
                .position(|(n, _)| n.text == field.text)
                .ok_or_else(|| error("E0204", field.span, "unknown or repeated record field"))?;
            let (_, t) = fields.remove(index);
            if resource::is_affine(t, &self.applied, &self.declarations) {
                let ExprKind::Name(n) = &arg.kind else {
                    return Err(error(
                        "E0232",
                        arg.span,
                        "record field requires a local owner",
                    ));
                };
                if let Type::Owner(kind) = t {
                    if locals.owner_types.get(&n.text) != Some(&kind) {
                        return Err(error("E0232", n.span, "owner field type mismatch"));
                    }
                    consume_owner(n, scopes, locals)?;
                } else if let Some(Applied::Endpoint(kind, item, one)) =
                    Applied::of(t, &self.applied)
                {
                    locals.record_endpoint_use(n);
                    let ep = locals.endpoints.get_mut(&n.text).filter(|ep| {
                        (ep.kind, ep.item, ep.one) == (kind, item, one) && !ep.consumed
                    });
                    if ep.is_none() || !owners.iter().any(|o| o.text == n.text) {
                        return Err(error(
                            "E0232",
                            n.span,
                            "expected an available endpoint field",
                        ));
                    }
                    ep.unwrap().consumed = true;
                }
                arg.kind = ExprKind::MoveField(n.clone());
                arg.ty = Some(t);
            } else {
                matches_type(self.expr(arg, locals, Some(t))?, t, arg.span)?;
            }
            packed.push((field.clone(), arg.clone()));
        }
        if !fields.is_empty() {
            return Err(error("E0205", e.span, "missing record field"));
        }
        e.kind = ExprKind::PackRecord(ty, packed);
        e.ty = Some(ty);
        Ok(Some(ty))
    }

    pub(super) fn record_tail(
        &mut self,
        e: &mut Expr,
        hint: Option<Type>,
        locals: &mut Locals,
        scopes: &[Name],
        owners: &[Name],
    ) -> Result<bool> {
        if let ExprKind::Match(subject, _) = &mut e.kind {
            if map_method(subject, locals, &self.applied)
                .is_some_and(|(_, op, _)| matches!(op.as_str(), "insert" | "take" | "try_insert"))
            {
                let mut name = Name {
                    text: format!("__map_result_{}", subject.span.start),
                    span: subject.span,
                };
                while locals.types.contains_key(&name.text)
                    || locals.scopes.contains_key(&name.text)
                    || locals.endpoints.contains_key(&name.text)
                {
                    name.text.push('_');
                }
                let mut stmt = Statement::Let(name.clone(), None, (**subject).clone());
                let mut current = owners.to_vec();
                self.record_statement(&mut stmt, locals, &mut scopes.to_vec(), &mut current)?;
                subject.kind = ExprKind::Name(name.clone());
                self.consume_payload(e, locals, &current)?;
                locals.endpoints.remove(&name.text);
                let block = Block {
                    statements: vec![stmt],
                    value: Some(Box::new(e.clone())),
                    span: e.span,
                };
                e.kind = ExprKind::CheckedPayload(Box::new(Expr {
                    kind: ExprKind::Block(block),
                    ty: Some(Type::Unit),
                    span: e.span,
                }));
                return Ok(true);
            }
        }
        if let Some(t) = self.record_call(e, locals, owners)? {
            if self.owned_record(t) && hint != Some(t) {
                return Err(error("E0232", e.span, "returned record must be handled"));
            }
            return Ok(true);
        }
        if let Some(t) = hint.filter(|t| self.owned_record(*t)) {
            if let ExprKind::Name(n) = &e.kind {
                self.consume_record_local(n, t, locals, owners)?;
                e.kind = ExprKind::MoveRecord(n.clone());
                e.ty = Some(t);
                return Ok(true);
            }
            if self.pack(e, locals, scopes, owners)?.is_some() {
                return Ok(true);
            }
        }
        if let ExprKind::Call(op, args) = &e.kind {
            if matches!(op.text.as_str(), "close" | "join" | "dispose") {
                if let [Expr {
                    kind: ExprKind::Name(n),
                    ..
                }] = args.as_slice()
                {
                    if let Some(t) = locals
                        .endpoints
                        .get(&n.text)
                        .filter(|e| e.kind == Kind::Payload && self.owned_record(e.item))
                        .map(|e| e.item)
                    {
                        let close=self.fields(t,n.span)?.iter().any(|(_,field)| match field {
                            Type::Owner(k)=>k.close_only(),
                            _=>matches!(Applied::of(*field,&self.applied),Some(Applied::Endpoint(Kind::Receiver,item,_)) if self.token_kind(item).is_some_and(|k|k.close_only())),
                        });
                        if op.text != if close { "close" } else { "dispose" } {
                            return Err(error(
                                "E0232",
                                n.span,
                                "incorrect record cleanup operation",
                            ));
                        }
                        self.consume_record_local(n, t, locals, owners)?;
                        self.record_effects(t, locals, n.span)?;
                        e.kind = ExprKind::ReleaseRecord(n.clone());
                        e.ty = Some(Type::Unit);
                        return Ok(true);
                    }
                    if let Some(kind) = locals.owner_types.get(&n.text).copied() {
                        if (op.text == "dispose") == kind.close_only()
                            || op.text == "join" && !matches!(kind, OwnerKind::Task(_))
                        {
                            return Err(error(
                                "E0232",
                                n.span,
                                "incorrect owner cleanup operation",
                            ));
                        }
                        consume_owner(n, scopes, locals)?;
                        locals.instance_facts.after_call(&kind.contract().invocation);
                        let stmt = if op.text == "dispose" {
                            Statement::PassOwner(op.clone(), n.clone())
                        } else {
                            Statement::Drain(n.clone(), op.text == "close")
                        };
                        e.kind = ExprKind::CheckedPayload(Box::new(Expr {
                            kind: ExprKind::Block(Block {
                                statements: vec![stmt],
                                value: Some(Box::new(Expr {
                                    kind: ExprKind::Unit,
                                    span: e.span,
                                    ty: Some(Type::Unit),
                                })),
                                span: e.span,
                            }),
                            span: e.span,
                            ty: Some(Type::Unit),
                        }));
                        e.ty = Some(Type::Unit);
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    pub(super) fn owner_map_contains(&mut self, e: &mut Expr, locals: &Locals) -> Result<bool> {
        let Some((map, method, args)) = map_method(e, locals, &self.applied) else {
            return Ok(false);
        };
        if method != "contains" {
            return Ok(false);
        }
        let ep = locals.endpoints[&map.text];
        if ep.consumed || args.len() != 1 {
            return Err(error(
                "E0232",
                map.span,
                "contains requires a live map and one key",
            ));
        }
        let Some(Applied::Map(k, _)) = Applied::of(ep.item, &self.applied) else {
            unreachable!()
        };
        let mut key = args.into_iter().next().unwrap();
        matches_type(self.expr(&mut key, locals, Some(k))?, k, key.span)?;
        e.kind = ExprKind::OwnerMapContains(map, Box::new(key), self.key_paths(k, e.span)?);
        e.ty = Some(Type::Bool);
        Ok(true)
    }

    pub(super) fn record_statement(
        &mut self,
        s: &mut Statement,
        locals: &mut Locals,
        scopes: &mut Vec<Name>,
        owners: &mut Vec<Name>,
    ) -> Result<bool> {
        match s {
            Statement::ForOwnerMap(key, item, map, body) => {
                let Some(ep) = locals.endpoints.get(&map.text).copied() else {
                    return Err(error("E0232", map.span, "expected a local owning map"));
                };
                let Some(Applied::Map(k, v)) = Applied::of(ep.item, &self.applied) else {
                    return Err(error("E0232", map.span, "expected an owning map"));
                };
                self.consume_record_local(map, ep.item, locals, owners)?;
                let mut inner = locals.clone();
                inner.instance_facts.enter_loop(&inner.places);
                inner.receiver_outer = None;
                if let Some(key) = key {
                    bind(&mut inner, key, k)?;
                }
                self.bind_payload(&mut inner, item, v)?;
                if let Some(t) = self.block(body, inner, Some(Type::Unit))? {
                    matches_type(t, Type::Unit, body.span)?;
                }
            }
            Statement::UnpackRecord(t, pattern, n) => {
                self.consume_record_local(n, *t, locals, owners)?;
                let mut fields = self.fields(*t, n.span)?;
                for (field, binding) in pattern {
                    let index = fields
                        .iter()
                        .position(|(f, _)| f.text == field.text)
                        .ok_or_else(|| {
                            error("E0204", field.span, "unknown or repeated record field")
                        })?;
                    let (_, ty) = fields.remove(index);
                    if let Type::Owner(kind) = ty {
                        locals.introduce_owner(binding, kind, scopes)?;
                    } else if let Some(Applied::Endpoint(kind, item, one)) =
                        Applied::of(ty, &self.applied)
                    {
                        channel::introduce(
                            locals,
                            owners,
                            binding,
                            Endpoint {
                                kind,
                                item,
                                one,
                                consumed: false,
                            },
                        )?;
                    } else {
                        bind(locals, binding, ty)?;
                    }
                }
                if !fields.is_empty() {
                    return Err(error("E0232", n.span, "destructure every record field"));
                }
            }
            Statement::MoveOwner(new, old)
                if locals
                    .endpoints
                    .get(&old.text)
                    .is_some_and(|e| e.kind == Kind::Payload && self.owned_record(e.item)) =>
            {
                let ty = locals.endpoints[&old.text].item;
                self.consume_record_local(old, ty, locals, owners)?;
                Self::payload_local(locals, owners, new, ty)?;
                *s = Statement::PayloadLet(
                    new.clone(),
                    Expr {
                        kind: ExprKind::MoveRecord(old.clone()),
                        span: old.span,
                        ty: Some(ty),
                    },
                );
            }
            Statement::Let(n, annot, e) | Statement::Var(n, annot, e) => {
                if let Some((map, op, args)) = map_method(e, locals, &self.applied) {
                    let ep = locals.endpoints[&map.text];
                    let Some(Applied::Map(k, v)) = Applied::of(ep.item, &self.applied) else {
                        unreachable!()
                    };
                    if ep.consumed || locals.failure_depth != 0 {
                        return Err(error("E0232", map.span, "map is unavailable"));
                    }
                    if op == "contains" {
                        return Ok(false);
                    }
                    if op == "drain" && args.is_empty() {
                        if annot.is_some() {
                            return Err(error(
                                "E0232",
                                n.span,
                                "infer the consuming drain binding",
                            ));
                        }
                        self.consume_record_local(&map, ep.item, locals, owners)?;
                        channel::introduce(
                            locals,
                            owners,
                            n,
                            Endpoint {
                                kind: Kind::Drained,
                                item: v,
                                one: false,
                                consumed: false,
                            },
                        )?;
                        *s = Statement::DrainOwnerMap(n.clone(), map);
                        return Ok(true);
                    }
                    let op=match (op.as_str(),args.len()) {
                        ("insert",2)=>maps::OwnerOp::Insert, ("take",1)=>maps::OwnerOp::Take,
                        ("try_insert",3)=>maps::OwnerOp::TryInsert,
                        _=>return Err(error("E0232",map.span,"expected insert(key, owner), take(key), try_insert(key, owner, limit), or drain()"))
                    };
                    let mut key = args[0].clone();
                    matches_type(self.expr(&mut key, locals, Some(k))?, k, key.span)?;
                    let value = if op != maps::OwnerOp::Take {
                        let mut input = args[1].clone();
                        if let ExprKind::Name(val) = &input.kind {
                            self.consume_record_local(val, v, locals, owners)?;
                            input.kind = ExprKind::MoveRecord(val.clone());
                            input.ty = Some(v);
                        } else {
                            let ty =
                                if let Some(ty) = self.pack(&mut input, locals, scopes, owners)? {
                                    Some(ty)
                                } else {
                                    self.record_call(&mut input, locals, owners)?
                                };
                            matches_type(
                                ty.ok_or_else(|| {
                                    error("E0232", input.span, "insert requires an owned record")
                                })?,
                                v,
                                input.span,
                            )?;
                        }
                        Some(Box::new(input))
                    } else {
                        None
                    };
                    let limit = if op == maps::OwnerOp::TryInsert {
                        let mut limit = args[2].clone();
                        matches_type(
                            self.expr(&mut limit, locals, Some(Type::Int))?,
                            Type::Int,
                            limit.span,
                        )?;
                        Some(Box::new(limit))
                    } else {
                        None
                    };
                    let result = Applied::intern(
                        &mut self.applied,
                        if op == maps::OwnerOp::TryInsert {
                            Applied::Result(Type::Unit, v)
                        } else {
                            Applied::Option(v)
                        },
                    );
                    if let Some(t) = annot {
                        matches_type(result, *t, e.span)?;
                    }
                    e.kind = ExprKind::OwnerMapOp(
                        map,
                        op,
                        Box::new(key),
                        self.key_paths(k, e.span)?,
                        value,
                        limit,
                    );
                    e.ty = Some(result);
                    Self::payload_local(locals, owners, n, result)?;
                    *s = Statement::PayloadLet(n.clone(), e.clone());
                    return Ok(true);
                }
                let owning_map = annot.is_some_and(|t| match Applied::of(t, &self.applied) {
                    Some(Applied::Map(_, value)) => self.owned_record(value),
                    _ => false,
                });
                let ty = if owning_map && matches!(e.kind, ExprKind::EmptyMap) {
                    e.kind = ExprKind::OwnerMapNew;
                    e.ty = *annot;
                    *annot
                } else if let Some(record) = self.pack(e, locals, scopes, owners)? {
                    Some(record)
                } else {
                    self.record_call(e, locals, owners)?
                        .filter(|t| self.owned_record(*t))
                };
                let Some(t) = ty else { return Ok(false) };
                if let Some(a) = annot {
                    matches_type(t, *a, e.span)?;
                }
                Self::payload_local(locals, owners, n, t)?;
                *s = Statement::PayloadLet(n.clone(), e.clone());
            }
            Statement::Discard(e) => return self.record_tail(e, None, locals, scopes, owners),
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn map_method(e: &Expr, locals: &Locals, applied: &[Applied]) -> Option<(Name, String, Vec<Expr>)> {
    let ExprKind::Method(base, method, args) = &e.kind else {
        return None;
    };
    let ExprKind::Name(map) = &base.kind else {
        return None;
    };
    let ep = locals.endpoints.get(&map.text)?;
    (ep.kind == Kind::Payload && matches!(Applied::of(ep.item, applied), Some(Applied::Map(..))))
        .then(|| (map.clone(), method.text.clone(), args.clone()))
}
