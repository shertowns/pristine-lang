use super::*;

impl Emitter<'_> {
    pub(super) fn realm_expr(&mut self, op: &RealmExpr, ty: Type) -> String {
        match op {
            RealmExpr::Spawner(n) => format!("v_{}.spawner()", n.text),
            RealmExpr::Submit(owner, body, detach, moved) => {
                let method = match owner.ty {
                    Some(Type::Realm(RealmType::Spawner(_))) => "submit",
                    _ if *detach => "detach",
                    _ => "spawn",
                };
                format!("({}).{method}({})", self.expr(owner), self.work(body, moved, ""))
            }
            RealmExpr::Register(body) => {
                let body = self.block(body, "    ");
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
