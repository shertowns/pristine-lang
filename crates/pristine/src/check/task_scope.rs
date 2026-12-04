use super::*;

impl Checker {
    pub(super) fn callback_capture(&self, locals: &Locals) -> Locals {
        let mut capture = locals.clone();
        for state in capture.scopes.values_mut() {
            *state = tasks::ScopeState::Captured;
        }
        capture
            .captured_places
            .extend(capture.places.keys().cloned());
        capture.places.clear();
        capture.endpoints.retain(|_, ep| ep.copyable());
        capture.capture_uses.clear();
        capture.task_defer = false;
        capture
    }

    pub(super) fn spawn(&mut self, n: &Name, body: &mut Block, locals: &Locals) -> Result<()> {
        tasks::require_open(&locals.scopes, n)?;
        self.task_body(n.span, body, self.callback_capture(locals))
            .map(|_| ())
    }

    pub(super) fn task_body(
        &mut self,
        span: Span,
        body: &mut Block,
        mut capture: Locals,
    ) -> Result<Option<Type>> {
        if capture.failure_depth != 0 {
            return Err(error(
                "E0222",
                span,
                "spawn is forbidden in a failure context",
            ));
        }
        capture.task_defer = true;
        let result = self.enclosing_result.take();
        let awaits = self.context.invocation.remove(&Effect::Awaits);
        let ty = self.block(body, capture, None)?;
        if awaits {
            self.context.invocation.insert(Effect::Awaits);
        }
        self.enclosing_result = result;
        Ok(ty)
    }

    pub(super) fn defer(
        &mut self,
        span: Span,
        body: &mut Block,
        locals: &Locals,
        can_defer: bool,
    ) -> Result<()> {
        if !can_defer {
            return Err(error(
                "E0230",
                span,
                "defer requires the immediate body of a spawned task",
            ));
        }
        let mut captures = locals.clone();
        captures.capture_uses.clear();
        captures.endpoints.retain(|_, ep| ep.copyable());
        for state in captures.scopes.values_mut() {
            *state = tasks::ScopeState::Captured;
        }
        if self
            .block(body, captures, Some(Type::Unit))?
            .is_some_and(|t| t != Type::Unit)
        {
            return Err(error("E0201", body.span, "defer requires a unit body"));
        }
        Ok(())
    }
}
