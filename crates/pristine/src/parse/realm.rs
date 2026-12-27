use super::*;

impl Parser<'_> {
    pub(super) fn realm_expression(&mut self, name: &Name) -> Result<Option<RealmExpr>> {
        let tokens = &self.tokens[self.at..];
        let op = if matches!(tokens, [dot, method, left, right, ..] if dot.s == "." && method.s == "spawner" && left.s == "(" && right.s == ")")
        {
            self.at += 4;
            self.features.has_scopes = true;
            self.features.has_scheduler = true;
            RealmExpr::Spawner(name.clone())
        } else if name.text == "game"
            && tokens
                .iter()
                .take(2)
                .map(|t| t.s)
                .eq([".", "bind_to_close"])
        {
            self.at += 2;
            self.expect("(")?;
            self.expect("||")?;
            let body = self.activation_block()?;
            self.expect(")")?;
            RealmExpr::Register(body)
        } else if matches!(name.text.as_str(), "spawn" | "detach")
            && matches!(tokens, [left, _, right, brace, ..] if left.s == "(" && right.s == ")" && brace.s == "{")
        {
            self.expect("(")?;
            let owner = self.expr(0)?;
            self.expect(")")?;
            RealmExpr::Submit(
                Box::new(owner),
                self.activation_block()?,
                name.text == "detach",
                Vec::new(),
            )
        } else {
            return Ok(None);
        };
        self.has_realm = true;
        Ok(Some(op))
    }
}
