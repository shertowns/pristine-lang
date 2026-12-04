use super::*;

impl Parser<'_> {
    pub(super) fn effect_contract(&mut self) -> Result<EffectContract> {
        let mut invocation = Effects::new();
        if self.take("uses") {
            loop {
                let token = self.peek();
                let effect = if self.take("io") {
                    self.expect("(")?;
                    let group = self.name()?;
                    self.expect(")")?;
                    Effect::capability(&group.text)
                        .filter(|e| matches!(e, Effect::Io(_)))
                        .ok_or_else(|| error("E0220", group.span, "unknown io group"))?
                } else {
                    let effect = Effect::capability(token.s)
                        .filter(|e| !matches!(e, Effect::Io(_)))
                        .ok_or_else(|| error("E0220", token.span, "unknown effect"))?;
                    self.at += 1;
                    effect
                };
                if !invocation.insert(effect) {
                    return Err(error(
                        "E0220",
                        token.span,
                        format!("duplicate effect '{effect}'"),
                    ));
                }
                if !self.take(",") {
                    break;
                }
            }
        }
        let context = if self.take("in") {
            let token = self.peek();
            self.at += 1;
            match token.s {
                "serial" => Context::Serial,
                "no_yield" => Context::NoYield,
                "frame" => Context::Frame,
                _ => return Err(error("E0221", token.span, "unknown call context")),
            }
        } else if invocation.iter().all(|e| *e == Effect::Fails) {
            Context::Frame
        } else {
            Context::Serial
        };
        if context != Context::Serial
            && invocation
                .iter()
                .any(|e| matches!(e, Effect::Yields | Effect::Awaits))
        {
            return Err(error(
                "E0221",
                self.tokens[self.at - 1].span,
                format!("{} context cannot suspend", context.name()),
            ));
        }
        Ok(EffectContract {
            authority: invocation.clone(),
            invocation,
            context,
        })
    }
}
