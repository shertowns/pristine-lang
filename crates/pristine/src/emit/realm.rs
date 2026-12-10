use super::*;

impl Emitter<'_> {
    pub(super) fn realm_expr(&mut self, op: &RealmExpr, ty: Type) -> String {
        match op {
            RealmExpr::Spawner(n) => format!("v_{}.spawner()", n.text),
            RealmExpr::Submit(owner, body, detach, moved) => {
                let method = match owner.ty {
                    Some(Type::Realm(RealmType::Spawner(_))) => "submit",
                    Some(Type::Owner(_)) => "spawn",
                    _ if *detach => "detach",
                    _ => "spawn",
                };
                let call = format!(
                    "({}).{method}({})",
                    self.expr(owner),
                    self.work(body, moved, "")
                );
                let Type::Applied(id) = ty else {
                    unreachable!()
                };
                match self.applied[id] {
                    Applied::Admission(Type::Applied(c)) => format!("(function(): G_{id} local a = {call}; if a.tag == 'Ok' then nominal_types[a.completion] = -{} end; return a end)()", c + 1),
                    Applied::Completion(_) => format!("(function(): G_{id} local c = {call}; nominal_types[c] = -{}; return c end)()", id + 1),
                    _ => unreachable!(),
                }
            }
            RealmExpr::Register(body) => {
                self.need_realm_host = true;
                let body = self.with_vec3_boundary(|this| this.block(body, "    "));
                let Type::Applied(id) = ty else {
                    unreachable!()
                };
                let tag_id = -(id as isize + 1);
                format!(
                    "(function(): G_{id}
    local admission = realm_host.bindToClose(function()
{body}    end)
    if admission.tag == 'Ok' then
        return seal({tag_id}, {{tag = 'Ok', p_0 = true}} :: G_{id})
    end
    return seal({tag_id}, {{tag = 'Err', p_0 = true}} :: G_{id})
end)()"
                )
            }
            RealmExpr::Dispose(work) => format!(
                "(function(): true ({}).drop(); return true end)()",
                self.expr(work)
            ),
            RealmExpr::Await(c) => format!("({}).await()", self.expr(c)),
        }
    }
}
