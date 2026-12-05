use super::*;
impl Parser<'_> {
    pub(super) fn list<T>(
        &mut self,
        end: &str,
        mut item: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut items = Vec::new();
        while self.peek().s != end {
            items.push(item(self)?);
            if !self.take(",") {
                break;
            }
        }
        self.expect(end)?;
        Ok(items)
    }
    pub(super) fn fields(&mut self, end: &str) -> Result<Fields> {
        self.list(end, |p| {
            let n = p.name()?;
            p.expect(":")?;
            let ty = p.ty()?;
            p.declaration_types.push((ty, n.span));
            Ok((n, p.inline_refinement(ty)?))
        })
    }
    pub(super) fn declaration(&mut self) -> Result<Declaration> {
        let rec = self.take("record");
        if !rec {
            self.expect("enum")?;
        }
        let name = self.name()?;
        let id = self.types[&name.text];
        self.expect("{")?;
        let shape = if rec {
            Shape::Record(self.fields("}")?)
        } else {
            Shape::Enum(self.list("}", |p| {
                let n = p.name()?;
                let fields = if p.take("(") { p.fields(")")? } else { vec![] };
                Ok((n, fields))
            })?)
        };
        Ok(Declaration { id, name, shape, resource: false, opaque: false, wire_fields: false, client_class: None })
    }
    pub(super) fn construct(&mut self, ty: Type) -> Result<ExprKind> {
        if self.take("{") {
            let mut fields = Vec::new();
            let mut base = None;
            while self.peek().s != "}" {
                if self.take("..") {
                    if base.is_some() {
                        return Err(error("E0002", self.peek().span, "duplicate record spread"));
                    }
                    base = Some(Box::new(self.expr(0)?));
                    if !self.take(",") {
                        break;
                    }
                    continue;
                }
                let n = self.name()?;
                let value = if self.take(":") { self.expr(0)? } else { Expr {kind:ExprKind::Name(n.clone()),span:n.span,ty:None} };
                fields.push((Some(n), value));
                if !self.take(",") {
                    break;
                }
            }
            self.expect("}")?;
            Ok(ExprKind::Construct(ty, None, fields, base))
        } else {
            self.expect(".")?;
            let v = self.name()?;
            let args = if self.take("(") {
                self.list(")", |p| Ok((None, p.expr(0)?)))?
            } else {
                vec![]
            };
            Ok(ExprKind::Construct(ty, Some(v), args, None))
        }
    }
    pub(super) fn match_expr(&mut self) -> Result<ExprKind> {
        let value = self.expr(0)?;
        self.expect("{")?;
        let arms = self.list("}", |p| {
            let first = p.name()?;
            let (owner, variant) = if p.take(".") {
                (
                    Some(
                        *p.types
                            .get(&first.text)
                            .ok_or_else(|| error("E0204", first.span, "unknown pattern type"))?,
                    ),
                    p.name()?,
                )
            } else {
                (None, first)
            };
            let bindings = if p.take("(") {
                p.list(")", |p| p.name())?
            } else {
                vec![]
            };
            p.expect("=>")?;
            let body = if p.task_operation() && matches!(p.peek().s, "spawn" | "detach") && p.scope_names.iter().any(|n| n == p.tokens[p.at+2].s) {
                let span=p.peek().span;
                Block { statements: vec![p.task_submission_or_drain()?], value: Some(Box::new(Expr{kind:ExprKind::Unit,span,ty:None})), span }
            } else if p.peek().s == "{" {
                p.block()?
            } else {
                let e = p.expr(0)?;
                Block {
                    span: e.span,
                    statements: vec![],
                    value: Some(Box::new(e)),
                }
            };
            Ok(Arm {
                owner,
                variant,
                bindings,
                body,
            })
        })?;
        Ok(ExprKind::Match(Box::new(value), arms))
    }
}
