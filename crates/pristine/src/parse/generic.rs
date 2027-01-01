use super::*;
use crate::generic;

impl Parser<'_> {
    // An alias expansion may reuse a shape interned for a different
    // function. Validate each use under its own parameter bounds.
    pub(super) fn validate_alias_arguments(&mut self, root: Type, span: Span) {
        let mut pending = vec![root];
        let mut seen = std::collections::HashSet::new();
        while let Some(ty) = pending.pop() {
            let Type::Applied(id) = ty else { continue };
            if !seen.insert(id) {
                continue;
            }
            match self.applied[id] {
                Applied::Map(key, _) => self.map_keys.push((key, span)),
                Applied::Completion(_) | Applied::Atom(_) | Applied::Set(_) => {
                    self.shared_types.push((ty, span, self.data_bounds))
                }
                _ => {}
            }
            self.applied[id].for_each_argument(|child| pending.push(child));
        }
    }

    pub(super) fn alias_parameters(&mut self) -> Result<Vec<Name>> {
        let (params, bounds) = self.function_parameters()?;
        if bounds.iter().any(Option::is_some) || self.data_bounds != generic::DataBounds::default()
        {
            return Err(self.expected("unbounded type alias parameter"));
        }
        Ok(params)
    }
    // Existing callable aliases remain valid bounds. Other aliases named
    // "data" cannot be bounds and must not hide the contextual marker.
    fn take_data_bound(&mut self) -> bool {
        if self.peek().s != "data" || self.tokens[self.at + 1].s == "<" {
            return false;
        }
        if self.aliases.get("data").is_some_and(|alias| {
            alias.params == 0 && Callable::of(alias.body, &self.applied).is_some()
        }) {
            return false;
        }
        self.take("data")
    }

    pub(super) fn function_parameters(&mut self) -> Result<(Vec<Name>, Vec<Option<Type>>)> {
        if !self.take("<") {
            return Ok((Vec::new(), Vec::new()));
        }
        let mut names = Vec::new();
        let mut bounds = Vec::new();
        loop {
            let name = self.name()?;
            let idx = names.len();
            if idx >= generic::MAX_TYPE_PARAMS {
                return Err(error(
                    "E0201",
                    name.span,
                    "too many type parameters (max 8)",
                ));
            }
            if self.types.contains_key(&name.text) || self.aliases.contains_key(&name.text) {
                return Err(error("E0202", name.span, "duplicate type name"));
            }
            let bound = if !self.take(":") {
                None
            } else if self.take_data_bound() {
                self.data_bounds.insert(idx);
                None
            } else {
                let ty = self.ty()?;
                Callable::of(ty, &self.applied).ok_or_else(|| {
                    error(
                        "E0224",
                        name.span,
                        "expected callable parameter bound or data",
                    )
                })?;
                Some(ty)
            };
            self.types.insert(name.text.clone(), Type::Param(idx as u8));
            names.push(name);
            bounds.push(bound);
            if !self.take(",") {
                break;
            }
            if matches!(self.peek().s, ">" | ">=") {
                break;
            }
        }
        self.close_angle()?;
        Ok((names, bounds))
    }
    pub(super) fn alias(&mut self, public: bool) -> Result<()> {
        let name = self.name()?;
        let params = self.alias_parameters()?;
        self.expect("=")?;
        self.in_alias = !params.is_empty();
        let body = self.ty();
        self.in_alias = false;
        let mut body = body?;
        if !params.is_empty() && self.peek().s == "where" {
            return Err(self.expected("non-generic refinement"));
        }
        body = self.inline_refinement(body)?;
        self.take(";");
        for param in &params {
            self.types.remove(&param.text);
        }
        let alias = generic::Alias {
            params: params.len() as u8,
            public,
            body,
        };
        if self.types.contains_key(&name.text)
            || self.aliases.insert(name.text.clone(), alias).is_some()
        {
            return Err(error("E0202", name.span, "duplicate type name"));
        }
        self.declared_types
            .insert(name.text, project::TypeBinding::Alias(alias));
        Ok(())
    }
    pub(super) fn inline_refinement(&mut self, ty: Type) -> Result<Type> {
        if !self.take("where") {
            return Ok(ty);
        }
        let span = self.peek().span;
        if ty != Type::Number {
            return Err(error("E0201", span, "expected number before where"));
        }
        if self.peek().s != "self" {
            let lower = self.interval_endpoint()?;
            let strict = self.take("<");
            if !strict {
                self.expect("<=")?;
            }
            self.expect("self")?;
            self.expect("&&")?;
            self.expect("self")?;
            let strict_upper = self.take("<");
            if !strict_upper {
                self.expect("<=")?;
            }
            let upper = self.interval_endpoint()?;
            return Ok(Type::Refined(Bounds::new(
                if strict { lower.next_up() } else { lower },
                if strict_upper {
                    upper.next_down()
                } else {
                    upper
                },
                span,
            )?));
        }
        self.expect("self")?;
        let op = self.peek().s;
        if !matches!(op, "<" | "<=" | ">" | ">=") {
            return Err(self.expected("interval comparison"));
        }
        self.at += 1;
        let x = self.interval_endpoint()?;
        let (lo, hi) = match op {
            "<" => (-f64::MAX, x.next_down()),
            "<=" => (-f64::MAX, x),
            ">" => (x.next_up(), f64::MAX),
            _ => (x, f64::MAX),
        };
        Ok(Type::Refined(Bounds::new(lo, hi, span)?))
    }

    pub(super) fn interval_endpoint(&mut self) -> Result<f64> {
        let negative = self.take("-");
        let token = self.peek();
        let value = token
            .s
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && token.s.starts_with(|c: char| c.is_ascii_digit()))
            .ok_or_else(|| error("E0101", token.span, "expected a finite decimal endpoint"))?;
        self.at += 1;
        Ok(if negative { -value } else { value })
    }

    pub(super) fn type_args(&mut self) -> Result<(Vec<(Type, Span)>, Span)> {
        self.expect("<")?;
        let first_start = self.peek().span.start;
        let mut args = Vec::new();
        loop {
            let arg_start = self.peek().span.start;
            let arg = self.ty()?;
            let arg_span = Span {
                start: arg_start,
                end: self.tokens[self.at - 1].span.end,
            };
            args.push((arg, arg_span));
            if !self.take(",") || matches!(self.peek().s, ">" | ">=") {
                break;
            }
        }
        let span = Span {
            start: first_start,
            end: self.tokens[self.at - 1].span.end,
        };
        self.close_angle()?;
        Ok((args, span))
    }
    pub(super) fn close_angle(&mut self) -> Result<()> {
        if self.peek().s == ">=" {
            let t = &mut self.tokens[self.at];
            t.s = "=";
            t.span.start += 1;
            Ok(())
        } else {
            self.expect(">")
        }
    }
    pub(super) fn explicit_call(&self) -> bool {
        if self.peek().s != "<" {
            return false;
        }
        let mut depth = 0;
        for (i, t) in self.tokens.iter().enumerate().skip(self.at) {
            match t.s {
                "<" => depth += 1,
                ">" => {
                    depth -= 1;
                    if depth == 0 {
                        return self.tokens.get(i + 1).is_some_and(|t| t.s == "(");
                    }
                }
                "," | "::" | "(" | ")" | "->" => (),
                s if s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') => (),
                _ => return false,
            }
        }
        false
    }
}
