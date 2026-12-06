use super::*;
use crate::generic;

impl Parser<'_> {
    pub(super) fn parameter(&mut self) -> Result<Option<Name>> {
        let (param, bound) = self.function_parameter()?;
        if bound.is_some() {
            return Err(self.expected("unbounded type alias parameter"));
        }
        Ok(param)
    }
    pub(super) fn function_parameter(&mut self) -> Result<(Option<Name>, Option<Type>)> {
        if !self.take("<") {
            return Ok((None, None));
        }
        let name = self.name()?;
        let bound = if self.take(":") {
            let ty = self.ty()?;
            Callable::of(ty, &self.applied)
                .ok_or_else(|| error("E0224", name.span, "expected callable parameter bound"))?;
            Some(ty)
        } else {
            None
        };
        self.close_angle()?;
        if self.types.contains_key(&name.text) || self.aliases.contains_key(&name.text) {
            return Err(error("E0202", name.span, "duplicate type name"));
        }
        self.types.insert(name.text.clone(), Type::Param);
        Ok((Some(name), bound))
    }
    pub(super) fn alias(&mut self, public: bool) -> Result<()> {
        let name = self.name()?;
        let param = self.parameter()?;
        self.expect("=")?;
        self.dense = false;
        let mut body = self.ty()?;
        if param.is_some() && self.peek().s == "where" {
            return Err(self.expected("non-generic refinement"));
        }
        body = self.inline_refinement(body)?;
        self.take(";");
        if let Some(param) = &param {
            self.types.remove(&param.text);
        }
        let alias = generic::Alias {
            generic: param.is_some(),
            public,
            body,
            dense: self.dense,
        };
        if self.types.contains_key(&name.text)
            || self.aliases.insert(name.text.clone(), alias).is_some()
        {
            return Err(error("E0202", name.span, "duplicate type name"));
        }
        self.declaration_types.push((body, name.span));
        self.declared_aliases.insert(name.text, alias);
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

    pub(super) fn number_type(&mut self) -> Result<Type> {
        if !self.take("<") {
            return Ok(Type::Number);
        }
        let mut dimension = [0; 5];
        let mut divide = false;
        loop {
            if !self.take("1") {
                let unit = self.name()?;
                let index = quantity::UNITS
                    .iter()
                    .position(|u| *u == unit.text)
                    .ok_or_else(|| error("E0201", unit.span, "unknown unit of measure"))?;
                let mut base = [0; 5];
                base[index] = 1;
                dimension = quantity::combine(dimension, base, divide, unit.span)?;
            }
            divide = self.take("/");
            if !divide && !self.take("*") {
                break;
            }
        }
        self.close_angle()?;
        Ok(Type::from_dimension(dimension))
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
                "," | "::" | "(" | ")" => (),
                s if s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') => (),
                _ => return false,
            }
        }
        false
    }
}
