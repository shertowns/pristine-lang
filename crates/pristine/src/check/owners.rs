use super::*;

impl Locals {
    pub(super) fn introduce_owner(
        &mut self,
        n: &Name,
        kind: OwnerKind,
        owned: &mut Vec<Name>,
    ) -> Result<()> {
        self.shadow_unused_capture(n);
        if self.types.contains_key(&n.text)
            || self.scopes.contains_key(&n.text)
            || self.endpoints.contains_key(&n.text)
        {
            return Err(error("E0202", n.span, "duplicate owner binding"));
        }
        self.owner_types.insert(n.text.clone(), kind);
        self.scopes.insert(n.text.clone(), tasks::ScopeState::Open);
        self.reserve_slots(0, n.span)?;
        owned.push(n.clone());
        Ok(())
    }
}

impl Checker {
    pub(super) fn acquire_owner(
        &mut self,
        n: &Name,
        kind: OwnerKind,
        cleanup: Option<&mut (Name, Vec<Expr>)>,
        locals: &mut Locals,
        owned: &mut Vec<Name>,
    ) -> Result<()> {
        self.acquires = true;
        if let Some((cleanup, args)) = cleanup {
            let sig = self.ready_signature(cleanup)?;
            debug_assert_eq!(kind.contract().authority, sig.effects.authority);
            self.arguments(args, &sig.params, locals, n.span)?;
            cleanup.text = sig.symbol;
        }
        // Unwinding may invoke the finalizer before the explicit consume.
        self.charge(&kind.contract(), locals, n.span)?;
        locals.introduce_owner(n, kind, owned)
    }

    pub(super) fn scope_own(
        &self,
        parent: &Name,
        child: &Name,
        locals: &mut Locals,
        owned: &[Name],
    ) -> Result<()> {
        locals.require_open(parent)?;
        locals.require_open(child)?;
        let scope = locals.owner_types[&parent.text];
        let resource = locals.owner_types[&child.text];
        if parent.text == child.text
            || matches!(scope, OwnerKind::Token { .. } | OwnerKind::Connection)
        {
            return Err(error(
                "E0232",
                parent.span,
                "expected a distinct owning scope",
            ));
        }
        if resource.close_only() && !scope.close_only()
            || resource.contract().fits(&scope.contract()).is_err()
        {
            return Err(
                error("E0232", child.span, "owner's cleanup exceeds scope bound").owner(
                    child,
                    "cleanup_bound",
                    None,
                ),
            );
        }
        consume_owner(child, owned, locals)
    }

    pub(super) fn pass_owner(
        &mut self,
        op: &mut Name,
        n: &Name,
        locals: &mut Locals,
        owned: &[Name],
    ) -> Result<()> {
        consume_owner(n, owned, locals)?;
        let kind = locals.owner_types[&n.text];
        if op.text == "dispose" {
            if kind.close_only() {
                return Err(error("E0232", n.span, "resource requires close"));
            }
            return Ok(());
        }
        let sig = self.ready_signature(op)?;
        if sig.params != [Type::Owner(kind)]
            || sig.result != Type::Unit
            || sig.effects.invocation.contains(&Effect::Fails)
        {
            return Err(error(
                "E0232",
                op.span,
                "expected a consuming helper with matching owner type",
            )
            .owner(n, "mismatched_consumer", None));
        }
        self.acquires |= sig.acquires;
        self.charge(&sig.effects, locals, op.span)?;
        op.text = sig.symbol;
        Ok(())
    }
}

impl Expr {
    pub(super) fn checked_statement(&mut self, stmt: Statement) {
        let unit = Expr {
            kind: ExprKind::Unit,
            ty: Some(Type::Unit),
            span: self.span,
        };
        let block = Block {
            statements: vec![stmt],
            value: Some(Box::new(unit)),
            span: self.span,
        };
        self.kind = ExprKind::CheckedPayload(Box::new(Expr {
            kind: ExprKind::Block(block),
            ty: Some(Type::Unit),
            span: self.span,
        }));
        self.ty = Some(Type::Unit);
    }
}
