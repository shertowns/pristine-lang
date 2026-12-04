use super::*;

impl Emitter<'_> {
    pub(super) fn realm_expr(&mut self, op: &RealmExpr, ty: Type) -> String {
        match op {
            RealmExpr::Submit(owner, body, detach, moved) => {
                let owner = self.expr(owner);
                let mut emitted = self.scoped_block(body, "    ", true);
                if body.value.is_none() {
                    emitted.push_str("    return true\n");
                }
                let submit = if *detach { "detach" } else { "spawn" };
                if !moved.is_empty() {
                    let names: Vec<_> = moved.iter().map(|n| format!("v_{}", n.text)).collect();
                    let mut bindings = String::new();
                    for (i, name) in names.iter().enumerate() {
                        writeln!(bindings, "    local {name}: any = moved[{}]", i + 1).unwrap();
                    }
                    return format!("({owner}).{submit}(task_state.captureWork({{{}}}, function(task_ctx: any, moved: {{any}})\n{bindings}{emitted}end))", names.join(", "));
                }
                format!(
                    "({owner}).{submit}({{run = function(task_ctx: any)
{emitted}end, drop = function() end}})"
                )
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
