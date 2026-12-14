use super::*;

impl Locals {
    pub(super) fn spawner_origin(&self, expr: &Expr) -> Option<usize> {
        match &expr.kind {
            ExprKind::Realm(RealmExpr::Spawner(n)) | ExprKind::Name(n) => {
                self.scope_origins.get(&n.text).copied()
            }
            _ => None,
        }
    }
}

impl Checker {
    fn may_contain_spawner(&self, ty: Type, mask: u16, seen: &mut HashSet<usize>) -> bool {
        let mut contains = |t| self.may_contain_spawner(t, mask, seen);
        match ty {
            Type::Realm(RealmType::Spawner(m)) => m == mask,
            Type::Param(i) => self
                .bounds
                .get(i as usize)
                .copied()
                .flatten()
                .is_none_or(&mut contains),
            Type::Applied(id) => match &self.applied[id] {
                Applied::Endpoint(channels::Kind::Receiver | channels::Kind::Drained, t, _)
                | Applied::Completion(t)
                | Applied::Outcome(t)
                | Applied::Array(t)
                | Applied::Option(t)
                | Applied::Set(t)
                | Applied::Atom(t) => contains(*t),
                Applied::Result(a, b) | Applied::Map(a, b) => contains(*a) || contains(*b),
                Applied::Tuple(ts) => ts.iter().any(|t| contains(*t)),
                _ => false,
            },
            Type::Nominal(id) if seen.insert(id) => {
                let mut field = |(_, t): &(Name, Type)| self.may_contain_spawner(*t, mask, seen);
                match &self.declarations[&id].shape {
                    Shape::Record(fields) => fields.iter().any(field),
                    Shape::Enum(variants) => variants
                        .iter()
                        .any(|(_, fields)| fields.iter().any(&mut field)),
                }
            }
            _ => false,
        }
    }

    pub(super) fn check_moved_spawners(
        &self,
        moved: &[Name],
        locals: &Locals,
        mask: u16,
    ) -> Result<()> {
        for n in moved {
            if let Some(ep) = locals.endpoints.get(&n.text) {
                if ep.kind != channels::Kind::Sender
                    && self.may_contain_spawner(ep.item, mask, &mut HashSet::new())
                {
                    return Err(error(
                        "E0230",
                        n.span,
                        "task cannot capture its own spawner",
                    ));
                }
            }
        }
        Ok(())
    }

    pub(super) fn self_spawners(
        &self,
        locals: &Locals,
        origin: Option<usize>,
        mask: u16,
    ) -> HashSet<String> {
        let mut forbidden = locals.forbidden_spawners.clone();
        for (name, ty) in &locals.types {
            if self.may_contain_spawner(*ty, mask, &mut HashSet::new())
                && origin
                    .zip(locals.scope_origins.get(name))
                    .is_none_or(|(a, b)| a == *b)
            {
                forbidden.insert(name.clone());
            }
        }
        forbidden
    }
}
