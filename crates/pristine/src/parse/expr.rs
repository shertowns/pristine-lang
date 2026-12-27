use super::*;

impl<'a> Parser<'a> {
    pub(super) fn expr(&mut self, min: u8) -> Result<Expr> {
        self.nested(|p| p.expr_inner(min))
    }

    fn expr_inner(&mut self, min: u8) -> Result<Expr> {
        let t = self.peek();
        let kind = if matches!(t.s, "sync" | "race") {
            let group = self.group(vec![], None)?;
            Self::group_expression(group, t.span).kind
        } else if matches!(t.s, "break" | "continue") {
            self.at += 1;
            ExprKind::LoopExit(t.s == "break")
        } else if self.take("return") {
            let value =
                if self.peek().newline_before || matches!(self.peek().s, "}" | ";" | "," | ")") {
                    None
                } else {
                    Some(Box::new(self.expr(0)?))
                };
            ExprKind::Return(value)
        } else if matches!(t.s, "|" | "||") {
            self.inline_closure()?
        } else if self.take("[") {
            ExprKind::Array(self.list("]", |p| p.expr(0))?)
        } else if self.take("inout") {
            let root = self.name()?;
            let mut fields = Vec::new();
            while self.take(".") {
                fields.push(self.name()?);
            }
            ExprKind::Inout(Place { root, fields })
        } else if self.take("try") {
            ExprKind::Try(Box::new(self.expr(PREFIX_PRECEDENCE)?))
        } else if matches!(t.s, "Some" | "None" | "Ok" | "Err") {
            self.at += 1;
            let name = Name {
                text: t.s.into(),
                span: t.span,
            };
            let args = if t.s == "None" {
                vec![]
            } else {
                self.expect("(")?;
                self.list(")", |p| p.expr(0))?
            };
            ExprKind::Variant(name, args)
        } else if self.take("match") {
            self.match_expr()?
        } else if self.peek().s == "if" {
            self.parse_if(false)?.0.kind
        } else if self.take("option") {
            let b = self.block()?;
            ExprKind::OptionBlock(Box::new(Expr {
                span: b.span,
                ty: None,
                kind: ExprKind::Block(b),
            }))
        } else if self.peek().s == "{" {
            ExprKind::Block(self.block()?)
        } else if self.take("~") {
            ExprKind::BitNot(Box::new(self.expr(PREFIX_PRECEDENCE)?))
        } else if self.take("!") {
            ExprKind::Not(Box::new(self.expr(PREFIX_PRECEDENCE)?))
        } else if self.take("-") {
            ExprKind::Neg(Box::new(self.expr(PREFIX_PRECEDENCE)?))
        } else if self.peek().s == "(" && self.tokens.get(self.at + 1).is_some_and(|t| t.s == ")") {
            self.at += 2;
            ExprKind::Unit
        } else if self.take("(") {
            let e = self.expr(0)?;
            if self.take(",") {
                let mut fields = vec![e];
                fields.extend(self.list(")", |p| p.expr(0))?);
                if fields.len() < 2 {
                    return Err(self.expected("at least two tuple components"));
                }
                ExprKind::Tuple(fields)
            } else {
                self.expect(")")?;
                e.kind
            }
        } else if t.s.starts_with('"') {
            self.at += 1;
            ExprKind::String(strings::literal(t.s, 0)?.0)
        } else if self.take("true") {
            ExprKind::Bool(true)
        } else if self.take("false") {
            ExprKind::Bool(false)
        } else if t.s.starts_with(|c: char| c.is_ascii_digit()) {
            self.at += 1;
            if !t.s.starts_with("0x") && t.s.contains(['.', 'e', 'E']) {
                let value =
                    t.s.parse::<f64>()
                        .map_err(|_| error("E0002", t.span, "invalid number literal"))?;
                ExprKind::Number(
                    numeric::finite(value)
                        .ok_or_else(|| error("E0101", t.span, "number literal is not finite"))?,
                )
            } else {
                let n = if let Some(hex) = t.s.strip_prefix("0x") {
                    if hex.is_empty() {
                        return Err(error("E0002", t.span, "expected hexadecimal digits"));
                    }
                    i64::from_str_radix(hex, 16)
                } else {
                    t.s.parse()
                };
                ExprKind::Int(n.ok().filter(|n| *n <= MAX_INT).ok_or_else(|| {
                    error(
                        "E0101",
                        t.span,
                        "integer literal exceeds the exact int range",
                    )
                })?)
            }
        } else {
            let name = self.qualified_name()?;
            if self.peek().s == "."
                && self.tokens.get(self.at + 1).is_some_and(|t| t.s == "send")
                && self.types.contains_key(&format!("{}.Request", name.text))
            {
                let request = self.types[&format!("{}.Request", name.text)];
                self.at += 2;
                self.expect("(")?;
                let payload = self.expr(0)?;
                self.expect(")")?;
                ExprKind::RemoteSend(name, request, Box::new(payload))
            } else if self.peek().s == "."
                && self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|t| matches!(t.s, "sendTo" | "onClient" | "onServer"))
                && self.types.contains_key(&format!("{}.Request", name.text))
            {
                let request = self.types[&format!("{}.Request", name.text)];
                self.at += 1;
                let op = match self.name()?.text.as_str() {
                    "sendTo" => remote::Op::SendTo,
                    "onServer" => remote::Op::OnServer,
                    _ => remote::Op::OnClient,
                };
                self.features.has_engine |= op != remote::Op::OnClient;
                self.features.has_scopes |= op != remote::Op::SendTo;
                self.expect("(")?;
                let args = self.list(")", |p| {
                    if matches!(op, remote::Op::OnClient | remote::Op::OnServer)
                        && (p.peek().s == "|" || p.peek().s == "||")
                    {
                        p.event_handler()
                    } else {
                        p.expr(0)
                    }
                })?;
                ExprKind::RemoteEvent(name, request, op, args)
            } else if self.derived && name.text == "__read" {
                self.expect("(")?;
                let target = self.ty()?;
                self.expect(",")?;
                let value = self.expr(0)?;
                self.expect(")")?;
                ExprKind::JsonDecode(target, name.span, Box::new(value), true)
            } else if self.derived && name.text == "__save" {
                self.expect("(")?;
                let value = self.expr(0)?;
                self.expect(")")?;
                ExprKind::JsonEncode(Box::new(value))
            } else if name.text == "UiCore" {
                self.features.has_ui = true;
                self.features.has_scopes = true;
                self.features.has_scheduler = true;
                ExprKind::UiBuilder
            } else if let Some(realm) = self.realm_expression(&name)? {
                ExprKind::Realm(realm)
            } else if name.text == "parent_to" && self.take("(") {
                self.features.has_engine = true;
                ExprKind::Engine(engine::Operation::ParentTo, self.list(")", |p| p.expr(0))?)
            } else if name.text == "Engine" && self.take(".") {
                let member = self.name()?;
                let op = engine::Operation::named(&member)?;
                self.features.record(op);
                self.features.has_spatial |= matches!(
                    op,
                    engine::Operation::Spatial(_)
                        | engine::Operation::MoveTo
                        | engine::Operation::ApplyImpulse
                );
                self.features.has_analytics |= op == engine::Operation::LogCustomEvent;
                self.features.has_client_engine |= op.is_client()
                    || matches!(op, engine::Operation::Narrow(c) if c.is_client_only());
                self.features.has_scopes |=
                    op.is_subscription() || op == engine::Operation::FollowCameraSubject;
                self.features.has_engine = true;
                self.expect("(")?;
                ExprKind::Engine(
                    op,
                    self.list(")", |p| {
                        if op.is_subscription() && (p.peek().s == "|" || p.peek().s == "||") {
                            p.event_handler()
                        } else if matches!(
                            op,
                            engine::Operation::DatastoreUpdate
                                | engine::Operation::DatastoreUpdateUser
                        ) && p.peek().s == "|"
                        {
                            p.transform_argument()
                        } else {
                            p.expr(0)
                        }
                    })?,
                )
            } else if name.text == "profile"
                && self.peek().s == "."
                && self.tokens.get(self.at + 1).is_some_and(|t| t.s == "scope")
            {
                self.at += 2;
                self.expect("(")?;
                let label = self.expr(0)?;
                self.expect(",")?;
                self.expect("||")?;
                let mut body = self.expr(0)?;
                if let ExprKind::Block(block) = &mut body.kind {
                    block.value.get_or_insert_with(|| {
                        Box::new(Expr {
                            kind: ExprKind::Unit,
                            span: block.span,
                            ty: None,
                        })
                    });
                }
                self.expect(")")?;
                ExprKind::ProfileScope(Box::new(label), Box::new(body))
            } else if name.text == "sleep" && self.take("(") {
                self.features.has_scopes = true;
                self.features.has_scheduler = true;
                let seconds = self.expr(0)?;
                self.expect(")")?;
                ExprKind::Sleep(Box::new(seconds))
            } else if name.text == "atom" && matches!(self.peek().s, "(" | "<") {
                let item = if self.take("<") {
                    let ty = self.ty()?;
                    self.close_angle()?;
                    Some(ty)
                } else {
                    None
                };
                self.expect("(")?;
                let value = self.expr(0)?;
                self.expect(")")?;
                ExprKind::Atom(item, Box::new(value))
            } else if name.text == "Array" && self.take(".") {
                self.expect("repeat")?;
                self.expect("(")?;
                let value = self.expr(0)?;
                self.expect(",")?;
                let count = self.expr(0)?;
                self.expect(")")?;
                ExprKind::ArrayRepeat(Box::new(value), Box::new(count))
            } else if name.text == "Parallel" && self.take(".") {
                let member = self.name()?;
                let op = parallel::Op::named(&member)?;
                self.expect("(")?;
                ExprKind::Parallel(op, self.list(")", |p| p.expr(0))?)
            } else if name.text == "Set" && self.take(".") {
                self.expect("new")?;
                self.expect("(")?;
                self.expect(")")?;
                ExprKind::EmptySet
            } else if name.text == "Map" && self.take(".") {
                self.expect("new")?;
                self.expect("(")?;
                self.expect(")")?;
                ExprKind::EmptyMap
            } else if let Some(&ty @ Type::Nominal(_)) = self.types.get(&name.text) {
                self.construct(ty)?
            } else if self.explicit_call() {
                let (type_args, span) = self.type_args()?;
                self.expect("(")?;
                ExprKind::Instantiate(name, type_args, span, self.list(")", |p| p.expr(0))?)
            } else if !self.peek().newline_before && self.take("(") {
                ExprKind::Call(name, self.list(")", |p| p.expr(0))?)
            } else if !self.peek().newline_before && self.take("[") {
                let args = self.list("]", |p| p.expr(0))?;
                match self.aliases.get(&name.text) {
                    Some(generic::Alias {
                        params: 0,
                        body: Type::Refined(bounds),
                        ..
                    }) => ExprKind::Primitive(failure::Primitive::Refine(*bounds), args),
                    _ => ExprKind::Bracket(name, args),
                }
            } else {
                ExprKind::Name(name)
            }
        };
        let left = Expr {
            kind,
            span: Span {
                start: t.span.start,
                end: self.tokens[self.at - 1].span.end,
            },
            ty: None,
        };
        self.expr_postfix(left, min)
    }

    pub(super) fn expression_continues(&self) -> bool {
        match self.peek().s {
            "." | "&" | "|" | "^" | "<<" | "??" | "||" | "&&" | "==" | "!=" | "<" | "<=" | ">"
            | ">=" | "+" | "-" | "*" | "/" => true,
            "[" | "(" => !self.peek().newline_before,
            _ => false,
        }
    }

    pub(super) fn transform_argument(&mut self) -> Result<Expr> {
        if !self.take("|") {
            return self.expr(0);
        }
        let param = self.name()?;
        self.expect("|")?;
        let body = self.expr(0)?;
        Ok(Expr {
            span: body.span,
            kind: ExprKind::Transform(param, Box::new(body)),
            ty: None,
        })
    }

    pub(super) fn expr_postfix(&mut self, mut left: Expr, min: u8) -> Result<Expr> {
        while self.peek().s == "."
            || (matches!(self.peek().s, "[" | "(") && !self.peek().newline_before)
        {
            self.extend_expression()?;
            let start = left.span.start;
            let kind = if self.take("(") {
                ExprKind::Invoke(Box::new(left), self.list(")", |p| p.expr(0))?)
            } else if self.take("[") {
                if self.take("]") {
                    ExprKind::ExtractOption(Box::new(left))
                } else {
                    let key = self.expr(0)?;
                    self.expect("]")?;
                    ExprKind::MapGet(Box::new(left), Box::new(key), Default::default())
                }
            } else {
                self.expect(".")?;
                let t = self.peek();
                let field = if t.s.bytes().all(|b| b.is_ascii_digit()) && !t.s.is_empty() {
                    self.at += 1;
                    Name {
                        text: t.s.into(),
                        span: t.span,
                    }
                } else {
                    self.name()?
                };
                if self.take("(") {
                    let args = if field.text == "connect"
                        && (self.peek().s == "|" || self.peek().s == "||")
                    {
                        let mut args = vec![self.event_handler()?];
                        if self.take(",") {
                            args.push(self.expr(0)?);
                        }
                        self.expect(")")?;
                        args
                    } else if matches!(
                        field.text.as_str(),
                        "on_input"
                            | "on_click"
                            | "on_hover"
                            | "on_press"
                            | "on_text_change"
                            | "on_submit"
                    ) && (self.peek().s == "|" || self.peek().s == "||")
                    {
                        let handler = self.event_handler()?;
                        self.expect(")")?;
                        vec![handler]
                    } else if matches!(field.text.as_str(), "keyed_rows" | "mount_state") {
                        self.list(")", |p| p.transform_argument())?
                    } else if matches!(field.text.as_str(), "update" | "filter")
                        && self.peek().s == "|"
                    {
                        let transform = self.transform_argument()?;
                        self.expect(")")?;
                        vec![transform]
                    } else {
                        self.list(")", |p| p.expr(0))?
                    };
                    if let ExprKind::Name(n) = &left.kind {
                        if let Some(ty) = self.signals.get(&n.text) {
                            let op = match field.text.as_str() {
                                "connect" => {
                                    self.features.has_scopes = true;
                                    SignalOp::Connect
                                }
                                "emit" => SignalOp::Emit,
                                _ => {
                                    return Err(error(
                                        "E0225",
                                        field.span,
                                        "unknown signal operation",
                                    ))
                                }
                            };
                            ExprKind::Signal(n.clone(), op, *ty, args)
                        } else {
                            ExprKind::Method(Box::new(left), field, args)
                        }
                    } else {
                        ExprKind::Method(Box::new(left), field, args)
                    }
                } else {
                    ExprKind::Field(Box::new(left), field)
                }
            };
            left = Expr {
                span: Span {
                    start,
                    end: self.tokens[self.at - 1].span.end,
                },
                ty: None,
                kind,
            };
        }
        loop {
            // Keep each '>' as a type delimiter with its own span. Only a
            // pair of adjacent tokens in infix position forms a right shift.
            let token = self.peek();
            let right_shift = token.s == ">"
                && self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|next| next.s == ">" && token.span.end == next.span.start);
            let (prec, op) = match if right_shift { ">>" } else { token.s } {
                "||" => (1, Op::Or),
                "&&" => (2, Op::And),
                "==" => (3, Op::Eq),
                "!=" => (3, Op::Ne),
                "<" => (4, Op::Lt),
                "<=" => (4, Op::Le),
                ">" => (4, Op::Gt),
                ">=" => (4, Op::Ge),
                // From loose to tight: comparisons, OR, XOR, AND, shifts, sums,
                // products, then prefix operators. Infix operators associate left.
                "|" => (5, Op::Word(WordOp::Or)),
                "^" => (6, Op::Word(WordOp::Xor)),
                "&" => (7, Op::Word(WordOp::And)),
                "<<" => (8, Op::Word(WordOp::Shl)),
                ">>" => (8, Op::Word(WordOp::Shr)),
                "+" => (9, Op::Add),
                "-" => (9, Op::Sub),
                "*" => (10, Op::Mul),
                "/" => (10, Op::Div),
                _ => break,
            };
            if prec < min {
                break;
            }
            self.extend_expression()?;
            if right_shift {
                self.at += 1;
            }
            self.at += 1;
            let right = self.expr(prec + 1)?;
            let span = Span {
                start: left.span.start,
                end: right.span.end,
            };
            left = Expr {
                kind: ExprKind::Bin(op, Box::new(left), Box::new(right)),
                span,
                ty: None,
            };
        }
        if min == 0 && self.take("??") {
            self.extend_expression()?;
            let right = self.expr(0)?;
            let span = Span {
                start: left.span.start,
                end: right.span.end,
            };
            left = Expr {
                kind: ExprKind::Default(Box::new(left), Box::new(right)),
                span,
                ty: None,
            };
        }
        Ok(left)
    }

    fn closure_params(&mut self) -> Result<Vec<Name>> {
        if self.take("||") {
            return Ok(Vec::new());
        }
        self.expect("|")?;
        let mut params = Vec::new();
        while !self.take("|") {
            params.push(self.name()?);
            if !self.take(",") {
                self.expect("|")?;
                break;
            }
        }
        Ok(params)
    }

    fn event_handler(&mut self) -> Result<Expr> {
        let params = self.closure_params()?;
        let body = self.callback_body(true)?;
        Ok(Expr {
            span: body.span,
            kind: ExprKind::EventHandler(params, body),
            ty: None,
        })
    }

    fn inline_closure(&mut self) -> Result<ExprKind> {
        let params = self.closure_params()?;
        let body = self.callback_body(false)?;
        Ok(ExprKind::Closure(params, body))
    }

    fn callback_body(&mut self, require_block: bool) -> Result<Block> {
        // Closure bodies capture lexical bindings. Unlike a long chain
        // of operands they cannot be outlined as sibling functions.
        // Deeply nested ones can exhaust the Luau analyzer's stack.
        if self.callback_depth >= 64 {
            return Err(error(
                "E0302",
                self.peek().span,
                "closure nesting exceeds 64 levels; extract a named function",
            ));
        }
        self.callback_depth += 1;
        let body = if require_block || self.peek().s == "{" {
            self.block()
        } else {
            self.expr(0).map(|e| Block {
                span: e.span,
                statements: Vec::new(),
                value: Some(Box::new(e)),
            })
        };
        self.callback_depth -= 1;
        body
    }
}
