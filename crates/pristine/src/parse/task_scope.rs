use super::*;

impl Parser<'_> {
    pub(super) fn scope_constructor(&self) -> bool {
        self.tokens[self.at..]
            .iter()
            .take(5)
            .map(|t| t.s)
            .eq(["TaskScope", ".", "new", "(", ")"])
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
