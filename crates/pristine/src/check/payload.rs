use super::channel::{endpoint_call, introduce};
use super::*;
use channels::{Endpoint, Kind, Op};

impl Checker {
    // Leaf tokens and one optional layer have a concrete cleanup strategy.
    // Other affine shapes require a general move representation.
    pub(super) fn token_kind(&self, ty: Type) -> Option<OwnerKind> {
        let leaf = match Applied::of(ty, &self.applied) {
            Some(Applied::Option(t)) => t,
            _ => ty,
        };
        if let Type::Owner(kind @ OwnerKind::Token { .. }) = leaf {
            Some(kind)
        } else {
            None
        }
    }

    pub(super) fn bind_payload(&self, locals: &mut Locals, n: &Name, ty: Type) -> Result<()> {
        if resource::is_affine(ty, &self.applied, &self.declarations) {
            let ep = Endpoint {
                kind: Kind::Payload,
                item: ty,
                one: false,
                consumed: false,
            };
            let mut incoming = std::mem::take(&mut locals.incoming_endpoints);
            introduce(locals, &mut incoming, n, ep)?;
            locals.incoming_endpoints = incoming;
        } else {
            bind(locals, n, ty)?;
        }
        Ok(())
    }

    pub(super) fn bind_channel_result(
        &mut self,
        n: &Name,
        e: &mut Expr,
        locals: &mut Locals,
        owners: &mut Vec<Name>,
        scopes: &[Name],
    ) -> Result<bool> {
        let Some((tx, op)) = endpoint_call(e) else {
            return Ok(false);
        };
        let Some(ep) = self.endpoint_shape(locals, tx)? else {
            return Ok(false);
        };
        let Some(cleanup) = self.token_kind(ep.item) else {
            return Ok(false);
        };
        if op == Op::Dispose || op == Op::Finish && !ep.one {
            return Ok(false);
        }
        locals.record_endpoint_use(tx);
        let tx = tx.clone();
        if ep.consumed || locals.failure_depth != 0 {
            return Err(error(
                "E0230",
                tx.span,
                "expected an available channel endpoint",
            ));
        }
        let ExprKind::Method(_, _, args) = &mut e.kind else {
            return Ok(false);
        };
        let result = match (op, ep.kind, args.len()) {
            (Op::Send, Kind::Sender, 1) => {
                let arg = &mut args[0];
                if let Some(Applied::Option(leaf)) = Applied::of(ep.item, &self.applied) {
                    let ExprKind::Variant(v, values) = &mut arg.kind else {
                        return Err(error("E0230", arg.span, "send None or Some(token)"));
                    };
                    match (v.text.as_str(), values.as_mut_slice()) {
                        ("None", []) => {}
                        ("Some", [inner]) => {
                            Self::move_token(inner, &tx, leaf, locals, scopes, owners)?
                        }
                        _ => return Err(error("E0230", arg.span, "expected None or Some(token)")),
                    }
                    arg.ty = Some(ep.item);
                } else {
                    Self::move_token(arg, &tx, ep.item, locals, scopes, owners)?;
                }
                Applied::intern(&mut self.applied, Applied::Result(Type::Unit, ep.item))
            }
            (Op::Receive, Kind::Receiver, 0) | (Op::Finish, Kind::Receiver, 0) => {
                if op == Op::Receive {
                    self.charge(&tasks::scope_contract(), locals, tx.span)?;
                }
                Applied::intern(&mut self.applied, Applied::Option(ep.item))
            }
            _ => return Err(error("E0230", tx.span, "invalid token channel operation")),
        };
        self.charge(&channels::mutation_contract(), locals, tx.span)?;
        self.charge(&cleanup.contract(), locals, tx.span)?;
        if ep.one && matches!(op, Op::Send | Op::Finish) {
            if !owners.iter().any(|o| o.text == tx.text) {
                return Err(error(
                    "E0230",
                    tx.span,
                    "consume endpoint in its declaring block",
                ));
            }
            locals.endpoints.get_mut(&tx.text).unwrap().consumed = true;
        }
        e.kind = ExprKind::ChannelOp(tx, op, std::mem::take(args));
        e.ty = Some(result);
        introduce(
            locals,
            owners,
            n,
            Endpoint {
                kind: Kind::Payload,
                item: result,
                one: false,
                consumed: false,
            },
        )?;
        Ok(true)
    }

    pub(super) fn channel_match(
        &mut self,
        e: &mut Expr,
        locals: &mut Locals,
        owners: &[Name],
        scopes: &[Name],
    ) -> Result<bool> {
        let ExprKind::Match(subject, _) = &mut e.kind else {
            return Ok(false);
        };
        let mut symbol = format!("__channel_result_{}", subject.span.start);
        while locals.types.contains_key(&symbol)
            || locals.endpoints.contains_key(&symbol)
            || locals.scopes.contains_key(&symbol)
        {
            symbol.push('_');
        }
        let temp = Name {
            text: symbol,
            span: subject.span,
        };
        let mut current = owners.to_vec();
        if !self.bind_channel_result(&temp, subject, locals, &mut current, scopes)? {
            return Ok(false);
        }
        let original = std::mem::replace(
            &mut **subject,
            Expr {
                kind: ExprKind::Name(temp.clone()),
                span: temp.span,
                ty: None,
            },
        );
        self.consume_payload(e, locals, &current)?;
        let result_ty = e.ty.unwrap_or(Type::Unit);
        let checked_match = e.clone();
        let body = Block {
            statements: vec![Statement::PayloadLet(temp.clone(), original)],
            value: Some(Box::new(checked_match)),
            span: e.span,
        };
        e.kind = ExprKind::CheckedPayload(Box::new(Expr {
            kind: ExprKind::Block(body),
            span: e.span,
            ty: Some(result_ty),
        }));
        e.ty = Some(result_ty);
        locals.endpoints.remove(&temp.text);
        Ok(true)
    }

    fn move_token(
        e: &mut Expr,
        tx: &Name,
        ty: Type,
        locals: &mut Locals,
        owned: &[Name],
        payloads: &[Name],
    ) -> Result<()> {
        let ExprKind::Name(n) = &e.kind else {
            return Err(error("E0230", e.span, "expected a local token owner"));
        };
        if let Some(ep) = locals
            .endpoints
            .get_mut(&n.text)
            .filter(|ep| ep.kind == Kind::Payload)
        {
            matches_type(ep.item, ty, n.span)?;
            if ep.consumed || !payloads.iter().any(|o| o.text == n.text) {
                return Err(error("E0230", n.span, "expected a locally owned token"));
            }
            ep.consumed = true;
        } else {
            let Some(kind) = locals.owner_types.get(&n.text) else {
                return Err(error("E0230", n.span, "expected a token owner"));
            };
            matches_type(Type::Owner(*kind), ty, n.span)?;
            consume_owner(n, owned, locals)?;
        }
        e.kind = ExprKind::TransferredToken(tx.clone(), n.clone());
        e.ty = Some(ty);
        Ok(())
    }

    pub(super) fn consume_payload(
        &mut self,
        e: &mut Expr,
        locals: &mut Locals,
        owners: &[Name],
    ) -> Result<bool> {
        let (subject, closing) = match &e.kind {
            ExprKind::Match(base, _) => (&**base, None),
            ExprKind::Call(op, args)
                if matches!(op.text.as_str(), "close" | "dispose") && args.len() == 1 =>
            {
                (&args[0], Some(op.text == "close"))
            }
            _ => return Ok(false),
        };
        let ExprKind::Name(n) = &subject.kind else {
            return Ok(false);
        };
        let Some(ep) = locals
            .endpoints
            .get(&n.text)
            .copied()
            .filter(|ep| ep.kind == Kind::Payload)
        else {
            return Ok(false);
        };
        if ep.consumed || !owners.iter().any(|o| o.text == n.text) || locals.failure_depth != 0 {
            return Err(error(
                "E0230",
                n.span,
                "payload already consumed or outside its owning block",
            ));
        }
        locals.endpoints.get_mut(&n.text).unwrap().consumed = true;
        if let Some(close) = closing {
            let Type::Owner(kind) = ep.item else {
                return Err(error(
                    "E0230",
                    n.span,
                    "match the payload before releasing its token",
                ));
            };
            if close != kind.close_only() {
                return Err(error("E0230", n.span, "incorrect token cleanup operation"));
            }
            self.charge(&kind.contract(), locals, n.span)?;
            e.kind = ExprKind::ClosePayload(n.clone());
            e.ty = Some(Type::Unit);
        } else {
            let ExprKind::Match(base, arms) = &mut e.kind else {
                unreachable!()
            };
            base.ty = Some(ep.item);
            let mut remaining = self
                .variants(ep.item, e.span)
                .ok_or_else(|| error("E0230", e.span, "expected Option or Result"))?;
            let available = Self::branch_endpoints(locals, owners);
            let mut arm_moves = None;
            let mut result_ty: Option<Type> = None;
            for arm in arms {
                let pos = remaining
                    .iter()
                    .position(|(tag, _)| tag.text == arm.variant.text && arm.owner.is_none())
                    .ok_or_else(|| {
                        error(
                            "E0204",
                            arm.variant.span,
                            "invalid or duplicate payload arm",
                        )
                    })?;
                let (_, fields) = remaining.remove(pos);
                if fields.len() != arm.bindings.len() {
                    return Err(error(
                        "E0205",
                        arm.variant.span,
                        "wrong payload pattern arity",
                    ));
                }
                let mut inner = locals.clone();
                for (binding, (_, ty)) in arm.bindings.iter().zip(fields) {
                    self.bind_payload(&mut inner, binding, ty)?;
                }
                let mut moved = HashSet::new();
                let ty = self.block_moves(&mut arm.body, inner, result_ty, &available, &mut moved)?;
                if arm_moves.as_ref().is_some_and(|prior| prior != &moved) {return Err(error("E0230",arm.body.span,"all arms must consume the same endpoints"));}
                arm_moves = Some(moved);
                let arm_ty = match ty {
                    Some(ty) => ty,
                    None => {
                        arm.body.value = Some(Box::new(Expr {
                            kind: ExprKind::Unit,
                            span: arm.body.span,
                            ty: Some(Type::Unit),
                        }));
                        Type::Unit
                    }
                };
                if resource::is_affine(arm_ty, &self.applied, &self.declarations) {
                    return Err(error(
                        "E0230",
                        arm.body.span,
                        "payload match arm cannot return an owned resource",
                    ));
                }
                if let Some(prev) = result_ty {
                    matches_type(arm_ty, prev, arm.body.span)?;
                } else {
                    result_ty = Some(arm_ty);
                }
            }
            for name in arm_moves.into_iter().flatten() {locals.endpoints.get_mut(&name).unwrap().consumed = true;}
            if !remaining.is_empty() {
                return Err(error("E0208", e.span, "missing payload match arm"));
            }
            let final_ty = result_ty.unwrap_or(Type::Unit);
            e.ty = Some(final_ty);
            e.kind = ExprKind::CheckedPayload(Box::new(e.clone()));
            e.ty = Some(final_ty);
        }
        Ok(true)
    }
}
