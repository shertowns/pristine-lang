use super::*;

impl Parser<'_> {
    pub(super) fn qualified_name(&mut self) -> Result<Name> {
        let mut name = self.name()?;
        if self.peek().s == "."
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|t| t.s == "Request")
        {
            let qualified = format!("{}.Request", name.text);
            if self.types.contains_key(&qualified) {
                self.at += 2;
                name.span.end = self.tokens[self.at - 1].span.end;
                name.text = qualified;
            }
        }
        Ok(name)
    }

    pub(super) fn remote_declaration(&mut self) -> Result<(remote::Remote, Declaration)> {
        let name = self.name()?;
        self.expect("{")?;
        self.expect("request")?;
        self.expect(":")?;
        self.expect("{")?;
        let fields = self.fields("}")?;
        self.take(",");
        self.expect("limits")?;
        self.expect(":")?;
        self.expect("{")?;
        let mut limits = std::collections::BTreeMap::new();
        let mut seconds = 0;
        while self.peek().s != "}" {
            let key = self.name()?;
            if !matches!(key.text.as_str(), "depth" | "elements" | "bytes" | "rate") {
                return Err(error("E0252", key.span, "unknown remote limit"));
            }
            self.expect(":")?;
            let value = self.wire_limit()?;
            if key.text == "rate" {
                self.expect("per")?;
                seconds = self.wire_limit()?;
                self.expect("s")?;
                if seconds == 0 {
                    return Err(error("E0252", key.span, "expected positive rate window"));
                }
            }
            if limits.insert(key.text, value).is_some() {
                return Err(error("E0252", key.span, "duplicate remote limit"));
            }
            if !self.take(",") {
                break;
            }
        }
        self.expect("}")?;
        self.take(",");
        self.expect("}")?;
        if limits.len() != 4 {
            return Err(error(
                "E0252",
                name.span,
                "expected depth, elements, bytes and rate",
            ));
        }
        let request = Name {
            text: format!("{}.Request", name.text),
            span: name.span,
        };
        let id = self.types[&request.text];
        self.declared_aliases.insert(
            request.text.clone(),
            generic::Alias {
                body: id,
                public: true,
                generic: false,
                dense: false,
            },
        );
        Ok((
            remote::Remote {
                source: None,
                declaration: Span {
                    start: name.span.start,
                    end: self.tokens[self.at - 1].span.end,
                },
                name,
                request: id,
                bytes: limits["bytes"],
                depth: limits["depth"],
                elements: limits["elements"],
                rate: limits["rate"],
                seconds,
            },
            Declaration {
                id,
                name: request,
                shape: Shape::Record(fields),
                opaque: false,
                wire_fields: true,
                client_class: None,
                resource: false,
            },
        ))
    }

    fn wire_limit(&mut self) -> Result<u32> {
        let n = self
            .peek()
            .s
            .parse()
            .map_err(|_| self.expected("unsigned 32-bit limit"))?;
        self.at += 1;
        Ok(n)
    }
}

impl Parser<'_> {
    pub(super) fn serve_binding(&mut self) -> Result<serve::Binding> {
        let endpoint = self.name()?;
        let request = *self
            .types
            .get(&format!("{}.Request", endpoint.text))
            .ok_or_else(|| {
                error(
                    "E0251",
                    endpoint.span,
                    "import the served remote schema before the binding",
                )
            })?;
        self.expect("{")?;
        fn field(p: &mut Parser, key: &str) -> Result<Name> {
            p.expect(key)?;
            p.expect(":")?;
            p.name()
        }
        let backend = if self.tokens[self.at].s == "state" {
            let state = field(self, "state")?;
            self.expect(",")?;
            let authorize = field(self, "authorize")?;
            self.expect(",")?;
            serve::Backend::Atom {
                state,
                authorize,
                commit: field(self, "commit")?,
            }
        } else {
            let store = field(self, "store")?;
            for token in [
                ",",
                "key",
                ":",
                "sender",
                ".",
                "user_id",
                ",",
                "transition",
                ":",
            ] {
                self.expect(token)?;
            }
            serve::Backend::Store {
                store,
                transition: self.name()?,
            }
        };
        self.take(",");
        self.expect("}")?;
        let mut requires = Vec::new();
        let mut ensures = Vec::new();
        while self.take("requires") {
            requires.push(self.expr(0)?);
        }
        while self.take("ensures") {
            ensures.push(self.expr(0)?);
        }
        if (!requires.is_empty() || !ensures.is_empty())
            && (ensures.is_empty() || !matches!(backend, serve::Backend::Atom { .. }))
        {
            return Err(error(
                "E0251",
                endpoint.span,
                "serve contract requires an atom binding and an ensures clause",
            ));
        }
        Ok(serve::Binding {
            requires,
            ensures,
            endpoint,
            request,
            backend,
        })
    }
}
