use super::*;
use crate::providers::{Providers, Service};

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
        self.features.has_engine = true;
        let body = self.block()?;
        self.take(";");
        self.expect("}")?;
        Ok((body, Some(providers)))
    }
}
