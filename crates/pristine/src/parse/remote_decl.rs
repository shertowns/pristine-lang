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
            let span = self.peek().span;
            let value = self.wire_limit()?;
            if key.text == "rate" {
                self.expect("per")?;
                seconds = self.wire_limit()?;
                self.expect("s")?;
                if seconds == 0 {
                    return Err(error("E0252", key.span, "expected positive rate window"));
                }
            }
            if limits.insert(key.text, (value, span)).is_some() {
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
                params: 0,
            },
        );
        let (bytes, bytes_span) = limits["bytes"];
        Ok((
            remote::Remote {
                source: None,
                name,
                request: id,
                bytes,
                bytes_span,
                depth: limits["depth"].0,
                elements: limits["elements"].0,
                rate: limits["rate"].0,
                seconds,
            },
            Declaration {
                id,
                name: request,
                shape: Shape::Record(fields),
                wire_fields: true,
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
