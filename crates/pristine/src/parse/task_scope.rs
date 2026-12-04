use super::*;

impl Parser<'_> {
    pub(super) fn owner_type(&mut self) -> Result<OwnerKind> {
        self.has_scopes = true;
        if self.take("Scope") {
            return Ok(OwnerKind::Scope);
        }
        self.expect("TaskScope")?;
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
        Ok(OwnerKind::Task(OwnerKind::mask(&bound)))
    }

    pub(super) fn owner_constructor(&mut self) -> Result<Option<(OwnerKind, Option<Name>)>> {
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
        self.expect("(")?;
        self.expect(")")?;
        Ok(Some((kind, cleanup)))
    }

    pub(super) fn resource_declaration(&mut self) -> Result<Function> {
        self.take("record");
        let token = self.name()?;
        self.expect("{")?;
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
            deinit: !asynchronous,
            acquires: false,
            public: false,
            source: None,
            name,
            params: vec![],
            inout: vec![],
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
            checked_entry: false,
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
            && !matches!(ts[0].s, "spawn" | "close" | "join")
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
                "spawn" => next.s == "{",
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
        Ok(if op == "spawn" {
            Statement::Spawn(owner, self.block()?)
        } else {
            Statement::Drain(owner, op == "close")
        })
    }
}
