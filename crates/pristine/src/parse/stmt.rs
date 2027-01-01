use super::*;

impl<'a> Parser<'a> {
    pub(super) fn is_statement_branch(block: &Block) -> bool {
        let may_be_write = |e: &Expr| {
            matches!(e.kind, ExprKind::LoopExit(_) | ExprKind::Return(_))
                || matches!(&e.kind, ExprKind::Method(_, n, _) if matches!(n.text.as_str(), "set" | "remove"))
        };
        if let Some(e) = &block.value {
            if block.statements.is_empty() {
                if let ExprKind::If(_, a, b) | ExprKind::IfLet(_, _, a, b) = &e.kind {
                    return Self::is_statement_branch(a) && Self::is_statement_branch(b);
                }
            }
            may_be_write(e)
        } else {
            true
        }
    }
    pub(super) fn has_empty_branch(block: &Block) -> bool {
        if let Some(e) = &block.value {
            if block.statements.is_empty() {
                if let ExprKind::If(_, a, b) | ExprKind::IfLet(_, _, a, b) = &e.kind {
                    return Self::has_empty_branch(a) || Self::has_empty_branch(b);
                }
            }
            false
        } else {
            true
        }
    }
    pub(super) fn statement_branches(a: &Block, b: &Block, followed: bool) -> bool {
        Self::is_statement_branch(a)
            && Self::is_statement_branch(b)
            && (followed || Self::has_empty_branch(a) || Self::has_empty_branch(b))
    }
    pub(super) fn discard_tail(block: &mut Block) {
        if let Some(value) = block.value.take() {
            block.statements.push(Statement::Discard(*value));
        }
    }
    pub(super) fn parse_if(&mut self, allow_omitted_else: bool) -> Result<(Expr, bool)> {
        self.nested(|p| p.if_inner(allow_omitted_else))
    }

    fn if_inner(&mut self, allow_omitted_else: bool) -> Result<(Expr, bool)> {
        let start = self.peek().span.start;
        self.expect("if")?;
        let binding = if self.take("let") {
            let n = self.name()?;
            self.expect("=")?;
            Some(n)
        } else {
            None
        };
        let cond = self.expr(0)?;
        let yes = self.block()?;
        let (no, has_else) = if self.take("else") {
            if self.peek().s == "if" {
                let (nested, nested_has_else) = self.parse_if(allow_omitted_else)?;
                let span = nested.span;
                (
                    Block {
                        statements: vec![],
                        value: Some(Box::new(nested)),
                        span,
                    },
                    nested_has_else,
                )
            } else {
                (self.block()?, true)
            }
        } else if allow_omitted_else
            || yes
                .value
                .as_ref()
                .is_some_and(|e| matches!(e.kind, ExprKind::LoopExit(_) | ExprKind::Return(_)))
        {
            (
                Block {
                    statements: vec![],
                    value: None,
                    span: yes.span,
                },
                false,
            )
        } else {
            return Err(self.expected("else"));
        };
        let end = no.span.end;
        let kind = if let Some(n) = binding {
            ExprKind::IfLet(n, Box::new(cond), yes, no)
        } else {
            ExprKind::If(Box::new(cond), yes, no)
        };
        Ok((
            Expr {
                kind,
                span: Span { start, end },
                ty: None,
            },
            has_else,
        ))
    }
    pub(super) fn into_statement_if(expr: Expr) -> Statement {
        let (binding, cond, mut yes, mut no) = match expr.kind {
            ExprKind::If(c, a, b) => (None, *c, a, b),
            ExprKind::IfLet(n, c, a, b) => (Some(n), *c, a, b),
            _ => unreachable!(),
        };
        Self::discard_tail(&mut yes);
        if no.statements.is_empty()
            && no
                .value
                .as_ref()
                .is_some_and(|e| matches!(e.kind, ExprKind::If(..) | ExprKind::IfLet(..)))
        {
            let nested = *no.value.take().unwrap();
            no.statements.push(Self::into_statement_if(nested));
        } else {
            Self::discard_tail(&mut no);
        }
        Statement::If(binding, cond, yes, no)
    }

    // Only a subtraction on the initializer's outer infix chain could start
    // a separate expression. A parenthesized expression starts before its left operand.
    fn note_leading_minus(&mut self, binding: &Name, mut expr: &Expr) {
        while let ExprKind::Bin(op, left, right) = &expr.kind {
            if left.span.start != expr.span.start {
                break;
            }
            expr = left;
            if !matches!(op, Op::Sub) {
                continue;
            }
            let i = self.tokens.partition_point(|t| t.span.end <= left.span.end);
            let Some(minus) = self.tokens.get(i) else {
                break;
            };
            if minus.s == "-" && minus.newline_before {
                right.walk(|node| {
                    if let AstNode::Expr(Expr {
                        kind: ExprKind::Name(n),
                        ..
                    }) = node
                    {
                        if n.text == binding.text {
                            self.leading_minus_refs.insert(n.span.start);
                        }
                    }
                });
            }
        }
    }

    pub(super) fn block(&mut self) -> Result<Block> {
        self.nested(Self::block_inner)
    }

    fn block_inner(&mut self) -> Result<Block> {
        let start = self.peek().span.start;
        self.expect("{")?;
        let inherited_scopes = self.scope_names.len();
        let mut statements = Vec::new();
        let mut value = None;
        let mut tallest = 0;
        while self.peek().s != "}" {
            tallest = tallest.max(std::mem::take(&mut self.height));
            if matches!(self.peek().s, "let" | "var") {
                let mutable = self.peek().s == "var";
                self.at += 1;
                if self.tokens.get(self.at + 1).is_some_and(|t| t.s == "{") {
                    let record = self.name()?;
                    let ty = *self
                        .types
                        .get(&record.text)
                        .ok_or_else(|| error("E0204", record.span, "unknown record pattern"))?;
                    self.expect("{")?;
                    let fields = self.list("}", |p| {
                        let field = p.name()?;
                        let binding = if p.take(":") {
                            p.name()?
                        } else {
                            field.clone()
                        };
                        Ok((field, binding))
                    })?;
                    self.expect("=")?;
                    let owner = self.name()?;
                    statements.push(Statement::UnpackRecord(ty, fields, owner));
                    self.take(";");
                    continue;
                }
                if self.take("(") {
                    let first = self.name()?;
                    self.expect(",")?;
                    let second = self.name()?;
                    let mut names = vec![first.clone(), second.clone()];
                    while self.take(",") {
                        if self.peek().s == ")" {
                            break;
                        }
                        names.push(self.name()?);
                    }
                    self.expect(")")?;
                    self.expect("=")?;
                    if self.peek().s == "sync" && !mutable {
                        statements.push(self.group(names, None)?);
                        self.take(";");
                        continue;
                    }
                    if names.len() == 2
                        && matches!(self.peek().s, "channel" | "oneshot")
                        && self.tokens.get(self.at + 1).is_some_and(|t| t.s == "<")
                    {
                        if mutable {
                            return Err(error("E0101", first.span, "use let for channel bindings"));
                        }
                        let one = self.take("oneshot");
                        if !one {
                            self.expect("channel")?;
                        }
                        self.expect("<")?;
                        let item = self.ty()?;
                        self.close_angle()?;
                        self.expect("(")?;
                        self.expect(")")?;
                        self.features.has_scopes = true;
                        self.features.has_scheduler = true;
                        statements.push(Statement::Channel(first, second, item, one));
                        self.take(";");
                        continue;
                    }
                    if mutable {
                        return Err(error(
                            "E0101",
                            first.span,
                            "use let for tuple destructuring",
                        ));
                    }
                    let e = self.expr(0)?;
                    statements.push(Statement::LetTuple(names, e));
                    self.take(";");
                    continue;
                }
                if !mutable
                    && self.peek().s == "_"
                    && self.tokens.get(self.at + 1).is_some_and(|t| t.s == "=")
                {
                    self.at += 2;
                    let e = self.expr(0)?;
                    statements.push(Statement::Discard(e));
                    self.take(";");
                    continue;
                }
                let name = self.name()?;
                let ty = if self.take(":") {
                    Some(self.ty()?)
                } else {
                    None
                };
                self.expect("=")?;
                if self.peek().s == "race" && !mutable {
                    let span = self.peek().span;
                    let mut group = self.group(vec![], None)?;
                    if self.expression_continues() {
                        let e = Self::group_expression(group, span);
                        statements.push(Statement::Let(name, ty, self.expr_postfix(e, 0)?));
                    } else {
                        let Statement::Group { bindings, hint, .. } = &mut group else {
                            unreachable!()
                        };
                        bindings.push(name);
                        *hint = ty;
                        statements.push(group);
                    }
                    self.take(";");
                    continue;
                }
                if self.take("move") {
                    if ty.is_some() {
                        return Err(self.expected("inferred owner move"));
                    }
                    let old = self.name()?;
                    if self.scope_names.contains(&old.text) {
                        self.scope_names.push(name.text.clone());
                    }
                    statements.push(Statement::MoveOwner(name, old));
                    self.take(";");
                    continue;
                }
                if let Some((mut kind, cleanup)) = self.owner_constructor()? {
                    if let (OwnerKind::Task(0), Some(Type::Owner(wanted @ OwnerKind::Task(_)))) =
                        (kind, ty)
                    {
                        kind = wanted;
                    }
                    if ty.is_some_and(|ty| ty != Type::Owner(kind)) {
                        return Err(self.expected("inferred TaskScope binding"));
                    }
                    self.features.has_scopes = true;
                    self.features.has_scheduler = true;
                    self.scope_names.push(name.text.clone());
                    statements.push(Statement::OpenScope(name, kind, cleanup));
                    self.take(";");
                    continue;
                }
                let e = self.expr(0)?;
                self.note_leading_minus(&name, &e);
                statements.push(if mutable {
                    Statement::Var(name, ty, e)
                } else {
                    Statement::Let(name, ty, e)
                });
            } else if self.peek().s == "branch" {
                let span = self.peek().span;
                self.at += 1;
                self.branches = true;
                self.features.has_scopes = true;
                self.features.has_scheduler = true;
                statements.push(Statement::Branch(
                    Name {
                        text: format!("0branches_{}", self.activation),
                        span,
                    },
                    self.activation_block()?,
                    vec![],
                ));
            } else if matches!(self.peek().s, "race" | "sync") {
                let span = self.peek().span;
                let mut stmt = self.group(vec![], None)?;
                if self.expression_continues() {
                    let expr = Self::group_expression(stmt, span);
                    value = Some(Box::new(self.expr_postfix(expr, 0)?));
                    break;
                }
                if self.peek().s == "}" {
                    value = Some(Box::new(Self::group_value(&mut stmt, span)));
                }
                statements.push(stmt);
            } else if let Some(stmt) = self.owner_operation()? {
                statements.push(stmt);
            } else if self.take("while") {
                let cond = self.expr(0)?;
                self.expect("max")?;
                self.expect("(")?;
                let bound = self.expr(0)?;
                self.expect(")")?;
                let body = self.block()?;
                statements.push(Statement::WhileBounded(cond, bound, body));
            } else if self.take("for") {
                let (key, item) = if self.take("(") {
                    let key = self.name()?;
                    self.expect(",")?;
                    let item = self.name()?;
                    self.expect(")")?;
                    (Some(key), item)
                } else {
                    (None, self.name()?)
                };
                self.expect("in")?;
                let next = self.tokens.get(self.at + 1).map(|t| t.s);
                if key.is_none() && self.peek().s == "range" && next == Some("(") {
                    self.at += 2;
                    let first = self.expr(0)?;
                    self.expect(",")?;
                    let end = self.expr(0)?;
                    self.expect(")")?;
                    statements.push(Statement::ForRange(item, first, end, self.block()?));
                } else if next == Some(".")
                    && self.tokens.get(self.at + 2).is_some_and(|t| t.s == "drain")
                {
                    let map = self.name()?;
                    self.expect(".")?;
                    self.expect("drain")?;
                    self.expect("(")?;
                    self.expect(")")?;
                    statements.push(Statement::ForOwnerMap(key, item, map, self.block()?));
                } else if let Some(key) = key {
                    let source = self.expr(0)?;
                    statements.push(Statement::ForMap(key, item, source, self.block()?));
                } else {
                    let source = self.expr(0)?;
                    let body = self.block()?;
                    statements.push(match source.kind {
                        ExprKind::Name(n) => Statement::ForDrained(item, n, body),
                        _ => Statement::ForArray(item, source, body),
                    });
                }
            } else if self.task_operation() {
                statements.push(self.task_submission_or_drain()?);
            } else if self.peek().s == "defer"
                && self.tokens.get(self.at + 1).is_some_and(|t| t.s == "{")
            {
                let span = self.peek().span;
                self.at += 1;
                self.features.has_scopes = true;
                self.features.has_scheduler = true;
                statements.push(Statement::Defer(span, self.block()?, false));
            } else if self.take("assert") {
                statements.push(Statement::Assert(self.expr(0)?));
            } else if self.peek().s == "if" {
                let (e, has_else) = self.parse_if(true)?;
                if has_else && self.expression_continues() {
                    let e = self.expr_postfix(e, 0)?;
                    value = Some(Box::new(e));
                    break;
                }
                let followed = self.peek().s != "}"
                    && !(self.peek().s == ";"
                        && self.tokens.get(self.at + 1).is_some_and(|t| t.s == "}"));
                let statement_if = !has_else
                    || match &e.kind {
                        ExprKind::If(_, a, b) | ExprKind::IfLet(_, _, a, b) => {
                            Self::statement_branches(a, b, self.peek().s != "}")
                                || (followed && self.peek().s != "=")
                        }
                        _ => false,
                    };
                if statement_if {
                    statements.push(Self::into_statement_if(e));
                } else {
                    value = Some(Box::new(e));
                    break;
                }
            } else {
                let e = self.expr(0)?;
                if self.take("=") {
                    let rhs = self.expr(0)?;
                    if let ExprKind::MapGet(base, key, _) = e.kind {
                        let place = Place::from_expr(&base).ok_or_else(|| {
                            error("E0211", base.span, "assignment requires a place")
                        })?;
                        statements.push(Statement::IndexSet(place, *key, rhs));
                    } else if let ExprKind::Bracket(name, mut args) = e.kind {
                        if args.len() != 1 {
                            return Err(error("E0211", e.span, "assignment requires a place"));
                        }
                        let place = Place {
                            root: name,
                            fields: Vec::new(),
                        };
                        statements.push(Statement::IndexSet(place, args.pop().unwrap(), rhs));
                    } else {
                        let place = Place::from_expr(&e)
                            .ok_or_else(|| error("E0211", e.span, "assignment requires a place"))?;
                        statements.push(Statement::Assign(place, rhs));
                    }
                } else if matches!(
                    e.kind,
                    ExprKind::Match(..)
                        | ExprKind::Return(..)
                        | ExprKind::LoopExit(..)
                        | ExprKind::Realm(RealmExpr::Register(_))
                        | ExprKind::Engine(..)
                        | ExprKind::Call(..)
                        | ExprKind::ProfileScope(..)
                        | ExprKind::Sleep(..)
                        | ExprKind::RemoteSend(..)
                        | ExprKind::RemoteEvent(..)
                        | ExprKind::Signal(..)
                        | ExprKind::Invoke(..)
                        | ExprKind::Method(..)
                        | ExprKind::Instantiate(..)
                        | ExprKind::Primitive(..)
                        | ExprKind::Bracket(..)
                ) && self.peek().s != "}"
                {
                    statements.push(Statement::Discard(e));
                } else {
                    let statement_position = self.peek().s != "}";
                    match &e.kind {
                        ExprKind::If(_, a, b) | ExprKind::IfLet(_, _, a, b)
                            if Self::statement_branches(a, b, statement_position) =>
                        {
                            statements.push(Self::into_statement_if(e));
                        }
                        _ => {
                            value = Some(Box::new(e));
                            break;
                        }
                    }
                }
            }
            self.take(";");
        }
        let end = self.peek().span.end;
        self.expect("}")?;
        self.height = tallest.max(self.height);
        self.scope_names.truncate(inherited_scopes);
        Ok(Block {
            statements,
            value,
            span: Span { start, end },
        })
    }
}
