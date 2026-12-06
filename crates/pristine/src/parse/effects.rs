use super::*;

impl Parser<'_> {
    pub(super) fn trait_declaration(&mut self, public: bool) -> Result<()> {
        let name = self.name()?;
        self.expect("{")?;
        self.expect("fn")?;
        let method = self.name()?;
        let ty = self.callable_type(Some((self.applied.len(), method.text)))?;
        self.take(";");
        self.expect("}")?;
        let alias = generic::Alias {
            generic: false,
            public,
            body: ty,
            dense: false,
        };
        if self.types.contains_key(&name.text)
            || self.aliases.insert(name.text.clone(), alias).is_some()
        {
            return Err(error("E0202", name.span, "duplicate type name"));
        }
        self.declaration_types.push((ty, name.span));
        self.declared_aliases.insert(name.text, alias);
        Ok(())
    }
    pub(super) fn signal_declaration(&mut self, public: bool) -> Result<()> {
        let name = self.name()?;
        if public {
            return Err(error("E0225", name.span, "signals are package-private"));
        }
        self.expect(":")?;
        let ty = self.ty()?;
        self.expect(";")?;
        let sig = Callable::of(ty, &self.applied)
            .ok_or_else(|| error("E0225", name.span, "signal requires a callable type"))?;
        if sig.result != Type::Unit || sig.slot.is_some() || sig.effects.context < Context::NoYield
        {
            return Err(error(
                "E0225",
                name.span,
                "signal requires a no_yield callback returning unit",
            ));
        }
        self.declaration_types.push((ty, name.span));
        if self.signals.insert(name.text, ty).is_some() {
            return Err(error("E0202", name.span, "duplicate signal"));
        }
        Ok(())
    }
    pub(super) fn implementation(&mut self) -> Result<ExprKind> {
        let name = self.name()?;
        let ty = self.trait_type(&name)?;
        self.expect("{")?;
        let method = self.name()?;
        let callable = Callable::of(ty, &self.applied).unwrap();
        if callable.slot.unwrap().1 != method.text {
            return Err(error("E0224", method.span, "unknown trait method"));
        }
        self.expect("=")?;
        let target = self.expr(0)?;
        self.expect("}")?;
        Ok(ExprKind::Implement(ty, Box::new(target)))
    }
    pub(super) fn trait_type(&self, name: &Name) -> Result<Type> {
        self.aliases
            .get(&name.text)
            .map(|a| a.body)
            .filter(|t| Callable::of(*t, &self.applied).is_some_and(|s| s.slot.is_some()))
            .ok_or_else(|| error("E0224", name.span, "unknown callable trait"))
    }

    pub(super) fn callable_type(&mut self, slot: Option<(usize, String)>) -> Result<Type> {
        self.expect("(")?;
        let params = self.list(")", |p| p.ty())?;
        let result = if self.take("->") {
            self.ty()?
        } else {
            Type::Unit
        };
        let (effects, _) = self.effect_contract(true)?;
        if effects.invocation.contains(&Effect::Fails) {
            return Err(error(
                "E0224",
                self.tokens[self.at - 1].span,
                "first-class failable callables require a bracket-call ABI",
            ));
        }
        Ok(Applied::intern(
            &mut self.applied,
            Applied::Callable(Callable {
                params,
                result,
                effects,
                slot,
            }),
        ))
    }

    pub(super) fn effect_contract(&mut self, in_type: bool) -> Result<(EffectContract, bool)> {
        let invocation = if self.take("uses") {
            self.effect_list(in_type)?
        } else {
            Effects::new()
        };
        let context = if self.take("in") {
            let token = self.peek();
            self.at += 1;
            match token.s {
                "serial" => Context::Serial,
                "no_yield" => Context::NoYield,
                "frame" => Context::Frame,
                _ => {
                    let hint = suggest(token.s, ["serial", "no_yield", "frame"]);
                    return Err(error("E0221", token.span, with_hint("unknown call context", hint)));
                }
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
        let mut authority = invocation.clone();
        let explicit = self.take("authority");
        if explicit {
            self.expect("(")?;
            if self.peek().s != ")" {
                authority.extend(self.effect_list(false)?);
            }
            self.expect(")")?;
        }
        Ok((
            EffectContract {
                authority,
                invocation,
                context,
            },
            explicit,
        ))
    }
    pub(super) fn effect_list(&mut self, in_type: bool) -> Result<Effects> {
        let mut effects = Effects::new();

        loop {
            let token = self.peek();
            let effect = if self.take("io") {
                self.expect("(")?;
                let group = self.name()?;
                self.expect(")")?;
                Effect::capability(&group.text)
                    .filter(|e| matches!(e, Effect::Io(_)))
                    .ok_or_else(|| {
                        let hint = suggest(
                            &group.text,
                            ["analytics", "datastore", "http", "messaging", "marketplace", "remotes", "entropy"],
                        );
                        error("E0220", group.span, with_hint("unknown io group", hint))
                    })?
            } else {
                let effect = Effect::capability(token.s)
                    .filter(|e| !matches!(e, Effect::Io(_)))
                    .ok_or_else(|| {
                        let hint = suggest(token.s, ["reads", "writes", "yields", "fails", "awaits"]);
                        error("E0220", token.span, with_hint("unknown effect", hint))
                    })?;
                self.at += 1;
                effect
            };
            if !effects.insert(effect) {
                return Err(error(
                    "E0220",
                    token.span,
                    format!("duplicate effect '{effect}'"),
                ));
            }
            if in_type && self.peek().s == "," {
                let next = self.tokens[self.at + 1].s;
                if next != "io"
                    && !Effect::capability(next).is_some_and(|e| !matches!(e, Effect::Io(_)))
                {
                    break;
                }
                if self.tokens.get(self.at + 2).is_some_and(|t| t.s == ":") {
                    break;
                }
            }
            if !self.take(",") {
                break;
            }
        }
        Ok(effects)
    }
}
