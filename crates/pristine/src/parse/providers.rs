use super::*;
use crate::providers::{Op, Providers, Service};

impl Parser<'_> {
    /// A provided test has one lexical lifetime, including all of its tasks.
    /// No cleanup edge is needed for an assertion, early return or cancellation.
    pub(super) fn test_body(&mut self, property: bool) -> Result<(Block, Option<Providers>)> {
        if self.peek().s != "{"
            || self
                .tokens
                .get(self.at + 1)
                .is_none_or(|t| t.s != "provide")
            || self.tokens.get(self.at + 2).is_none_or(|t| t.s != "{")
        {
            return Ok((self.block()?, None));
        }
        let start = self.peek().span;
        if property {
            return Err(error("E0250", start, "providers require an ordinary test"));
        }
        self.at += 3;
        let mut providers = Providers::default();
        self.list("}", |p| {
            let name = p.name()?;
            let service = Service::named(&name.text)
                .ok_or_else(|| error("E0231", name.span, "unknown test provider"))?;
            if !providers.services.insert(service) {
                return Err(error("E0231", name.span, "duplicate test provider"));
            }
            p.expect(".")?;
            if service == Service::Clock {
                p.expect("fixed")?;
                p.expect("(")?;
                let time = p.expr(0)?;
                providers.time = Some(match time.kind {
                    ExprKind::Int(n) => n as f64,
                    ExprKind::Number(n) => n,
                    _ => {
                        return Err(error(
                            "E0231",
                            time.span,
                            "expected a nonnegative literal time in seconds",
                        ))
                    }
                });
            } else {
                p.expect("simulated")?;
                p.expect("(")?;
            }
            p.expect(")")
        })?;
        if providers.services.is_empty() {
            return Err(error("E0231", start, "expected at least one test provider"));
        }
        let production_engine = self.has_engine;
        self.providers = Some(providers);
        let body = self.block()?;
        // A service-only test must not make an otherwise pure application
        // install the Engine adapter. Spatial and GUI layouts use it in the ABI.
        if !self.has_spatial && !self.has_client_engine && !self.has_analytics && !self.has_ui {
            self.has_engine = production_engine;
        }
        self.take(";");
        self.expect("}")?;
        Ok((body, self.providers.take()))
    }

    pub(super) fn provider_expr(&mut self, name: &Name) -> Result<Option<ExprKind>> {
        let Some(service) = Service::named(&name.text) else {
            return Ok(None);
        };
        let Some(providers) = &self.providers else {
            return Ok(None);
        };
        if self.peek().s != "." {
            return Ok(None);
        }
        if self.types.contains_key(&name.text)
            || self.tokens.get(self.at + 2).is_none_or(|t| t.s != "(")
        {
            return Ok(None);
        }
        if !providers.services.contains(&service) {
            return Err(error(
                "E0231",
                name.span,
                format!("{service:?} missing from provide"),
            ));
        }
        self.at += 1;
        let op = Op::named(service, &self.name()?)?;
        self.expect("(")?;
        Ok(Some(ExprKind::Engine(
            engine::Operation::Provider(op),
            self.list(")", |p| p.expr(0))?,
        )))
    }
}
