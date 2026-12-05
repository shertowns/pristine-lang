use super::*;

pub(super) type OwnerConstructor = (OwnerKind, Option<(Name, Vec<Expr>)>);

impl Parser<'_> {
    pub(super) fn activation_block(&mut self) -> Result<Block> {
        let outer = std::mem::take(&mut self.branches);
        let parent = std::mem::replace(&mut self.activation, self.tokens[self.at].span.start);
        let mut block = self.block()?;
        if std::mem::replace(&mut self.branches, outer) {
            let name = Name {
                text: format!("0branches_{}", self.activation),
                span: block.span,
            };
            block
                .statements
                .insert(0, Statement::OpenScope(name, OwnerKind::Task(0), None));
        }
        self.activation = parent;
        Ok(block)
    }

    pub(super) fn group(&mut self, bindings: Vec<Name>, hint: Option<Type>) -> Result<Statement> {
        let race = self.take("race");
        if !race {
            self.expect("sync")?;
        }
        self.has_scopes = true;
        self.has_scheduler = true;
        let mut arms = Vec::new();
        let wrapped =
            self.peek().s == "{" && self.tokens.get(self.at + 1).is_some_and(|t| t.s == "{") && {
                let mut depth = 0;
                let mut end = self.at + 1;
                for token in &self.tokens[self.at + 1..] {
                    end += 1;
                    match token.s {
                        "{" => depth += 1,
                        "}" => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        break;
                    }
                }
                self.tokens.get(end).is_some_and(|t| t.s == "{")
            };
        if wrapped {
            self.expect("{")?;
        }
        while self.peek().s == "{" {
            arms.push((self.activation_block()?, Vec::new()));
        }
        if wrapped {
            self.expect("}")?;
        }
        if arms.len() < 2 {
            return Err(self.expected("two or more task arms"));
        }
        if !race && !bindings.is_empty() && bindings.len() != arms.len() {
            return Err(self.expected("one binding for every sync arm"));
        }
        Ok(Statement::Group {
            race,
            arms,
            bindings,
            hint,
            types: Vec::new(),
        })
    }

    pub(super) fn group_expression(mut group: Statement, span: Span) -> Expr {
        let value = Some(Box::new(Self::group_value(&mut group,span)));
        Expr { kind: ExprKind::Block(Block { statements: vec![group], value, span }), span, ty:None }
    }

    pub(super) fn group_value(group: &mut Statement, span: Span) -> Expr {
        let Statement::Group {
            race,
            arms,
            bindings,
            ..
        } = group
        else {
            unreachable!()
        };
        let mut fields = Vec::new();
        for index in 0..if *race { 1 } else { arms.len() } {
            let n = Name {
                text: format!("0group_{}_{}", span.start, index),
                span,
            };
            bindings.push(n.clone());
            fields.push(Expr {
                kind: ExprKind::Name(n),
                span,
                ty: None,
            });
        }
        if *race {
            fields.pop().unwrap()
        } else {
            Expr {
                kind: ExprKind::Tuple(fields),
                span,
                ty: None,
            }
        }
    }

    pub(super) fn owner_type(&mut self) -> Result<OwnerKind> {
        self.has_scopes = true;
        self.has_scheduler = true;
        if self.take("Scope") {
            return Ok(OwnerKind::Scope);
        }
        self.expect("TaskScope")?;
        Ok(OwnerKind::Task(self.task_bound()?))
    }

    pub(super) fn task_bound(&mut self) -> Result<u16> {
        let mut bound = Effects::new();
        if self.take("<") {
            bound = self.effect_list(false)?;
            if bound.contains(&Effect::Fails) {
                return Err(error(
                    "E0232",
                    self.tokens[self.at - 1].span,
                    "TaskScope cleanup cannot propagate failure",
                ));
            }
            bound.remove(&Effect::Yields); // Every TaskScope already charges yields.
            self.close_angle()?;
        }
        Ok(OwnerKind::mask(&bound))
    }

    pub(super) fn owner_constructor(&mut self) -> Result<Option<OwnerConstructor>> {
        let start = self.at;
        let (kind, cleanup) = if matches!(self.peek().s, "Scope" | "TaskScope") {
            (self.owner_type()?, None)
        } else if let Some((kind, cleanup)) = self.resources.get(self.peek().s).cloned() {
            self.at += 1;
            (kind, Some(cleanup))
        } else {
            return Ok(None);
        };
        if !self.take(".") || !self.take("new") {
            self.at = start;
            return Ok(None);
        }
        if self.opaque_resources.contains(self.tokens[start].s) { return Err(error("E0240",self.tokens[start].span,"opaque resource requires native acquisition")); }
        self.expect("(")?;
        let cleanup = if let Some(name) = cleanup {
            Some((name, self.list(")", |p| p.expr(0))?))
        } else {
            self.expect(")")?;
            None
        };
        Ok(Some((kind, cleanup)))
    }

    pub(super) fn resource_declaration(&mut self) -> Result<Function> {
        self.take("record");
        let token = self.name()?;
        self.expect("{")?;
        let mut fields = Vec::new();
        while self.tokens.get(self.at + 1).is_some_and(|t| t.s == ":") {
            let field = self.name()?;
            self.expect(":")?;
            let ty = self.ty()?;
            if !matches!(Applied::of(ty, &self.applied), Some(Applied::Completion(_))) {
                return Err(error("E0201", field.span, "resource destructor field requires Completion<T>"));
            }
            fields.push((field, ty));
            self.expect(",")?;
        }
        let asynchronous = self.take("async");
        self.expect(if asynchronous { "close" } else { "deinit" })?;
        if self.take("(") {
            self.expect(")")?;
        }
        let contract_start = self.at;
        let (mut effects, _) = self.effect_contract(false)?;
        if asynchronous
            && effects.context != Context::Serial
            && self.tokens[contract_start..self.at]
                .iter()
                .any(|t| t.s == "in")
        {
            return Err(error(
                "E0221",
                token.span,
                "async close requires serial context",
            ));
        }
        if asynchronous && effects.authority.contains(&Effect::Fails) {
            return Err(error(
                "E0232",
                token.span,
                "async close requires a non-failable cleanup body",
            ));
        }
        if asynchronous {
            effects.context = Context::Serial;
            effects.invocation.insert(Effect::Yields);
            effects.authority.insert(Effect::Yields);
        }
        let name = Name {
            text: format!("__release_{}", token.text),
            span: token.span,
        };
        let kind = OwnerKind::Token {
            module: self.module_id,
            declaration: token.span.start,
            asynchronous,
            effects: OwnerKind::mask(&effects.authority),
            context: effects.context,
        };
        if self.types.contains_key(&token.text)
            || self.aliases.contains_key(&token.text)
            || matches!(token.text.as_str(), "Scope" | "TaskScope")
            || self
                .resources
                .insert(token.text, (kind, name.clone()))
                .is_some()
        {
            return Err(error("E0202", token.span, "duplicate resource"));
        }
        let body = self.block()?;
        self.expect("}")?;
        Ok(Function {
            references: Vec::new(),
            config: None,
            signature_end: name.span.end,
            native: false, native_wait: false, native_net: None, native_client: false,
            deinit: !asynchronous,
            acquires: false,
            public: false,
            source: None,
            name,
            inout: vec![false; fields.len()],
            params: fields,
            body,
            effects,
            explicit_authority: true,
            generic: false,
            dense: false,
            bound: None,
            requires: vec![],
            ensures: vec![],
            result: Type::Unit,
            propagates: false,
            guard_arguments: false,
            checked_entry: false,
            checked_return: false,
            snapshots: Vec::new(),
        })
    }

    pub(super) fn owner_operation(&mut self) -> Result<Option<Statement>> {
        let ts = &self.tokens[self.at..];
        if ts.len() >= 6
            && ts[1].s == "."
            && ts[2].s == "own"
            && ts[3].s == "("
            && self
                .scope_names
                .iter()
                .any(|n| n == ts[0].s || n == ts[4].s)
        {
            let parent = self.name()?;
            self.at += 3;
            let child = self.name()?;
            self.expect(")")?;
            return Ok(Some(Statement::Own(parent, child)));
        }
        if ts.len() >= 4
            && ts[1].s == "("
            && ts[3].s == ")"
            && self.scope_names.iter().any(|n| n == ts[2].s)
            && !matches!(ts[0].s, "spawn" | "detach" | "close" | "join" | "Some" | "Ok" | "Err")
        {
            let op = self.name()?;
            self.at += 1;
            let owner = self.name()?;
            self.at += 1;
            return Ok(Some(Statement::PassOwner(op, owner)));
        }
        Ok(None)
    }
    pub(super) fn task_operation(&self) -> bool {
        let [op, left, owner, right, next, ..] = &self.tokens[self.at..] else {
            return false;
        };
        left.s == "("
            && right.s == ")"
            && match op.s {
                "spawn" | "detach" => next.s == "{",
                "close" | "join" => self.scope_names.iter().any(|name| name == owner.s),
                _ => false,
            }
    }

    pub(super) fn task_submission_or_drain(&mut self) -> Result<Statement> {
        let op = self.peek().s;
        self.at += 1;
        self.expect("(")?;
        let owner = self.name()?;
        self.expect(")")?;
        Ok(if matches!(op, "spawn" | "detach") {
            Statement::Spawn(owner, self.activation_block()?, Vec::new())
        } else {
            Statement::Drain(owner, op == "close")
        })
    }
}
