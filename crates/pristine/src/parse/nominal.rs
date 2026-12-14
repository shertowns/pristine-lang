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
        Ok(Declaration {
            id,
            name,
            shape,
            resource: false,
            wire_fields: false,
        })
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
                let value = if self.take(":") {
                    self.expr(0)?
                } else {
                    Expr {
                        kind: ExprKind::Name(n.clone()),
                        span: n.span,
                        ty: None,
                    }
                };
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
        let mut arms = Vec::new();
        while self.peek().s != "}" {
            let first = self.name()?;
            let (owner, variant) = if self.take(".") {
                (
                    Some(
                        *self
                            .types
                            .get(&first.text)
                            .ok_or_else(|| error("E0204", first.span, "unknown pattern type"))?,
                    ),
                    self.name()?,
                )
            } else {
                (None, first)
            };
            let bindings = if self.take("(") {
                self.list(")", |p| p.name())?
            } else {
                vec![]
            };
            if owner.is_none() && variant.text == "_" && !bindings.is_empty() {
                return Err(error(
                    "E0101",
                    variant.span,
                    "wildcard match arm cannot bind fields",
                ));
            }
            self.expect("=>")?;
            let mut is_block = false;
            let body = if self.task_operation()
                && matches!(self.peek().s, "spawn" | "detach")
                && self
                    .scope_names
                    .iter()
                    .any(|n| n == self.tokens[self.at + 2].s)
            {
                let span = self.peek().span;
                Block {
                    statements: vec![self.task_submission_or_drain()?],
                    value: Some(Box::new(Expr {
                        kind: ExprKind::Unit,
                        span,
                        ty: None,
                    })),
                    span,
                }
            } else if self.peek().s == "{" {
                is_block = true;
                self.block()?
            } else {
                let e = self.expr(0)?;
                Block {
                    span: e.span,
                    statements: vec![],
                    value: Some(Box::new(e)),
                }
            };
            arms.push(Arm {
                owner,
                variant,
                bindings,
                body,
            });
            if !self.take(",") && !is_block {
                break;
            }
        }
        self.expect("}")?;
        Ok(ExprKind::Match(Box::new(value), arms))
    }
}
