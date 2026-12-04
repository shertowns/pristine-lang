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
        let body = self.ty()?;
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
        self.declared_aliases.insert(name.text, alias);
        Ok(())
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
                "," => (),
                s if s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') => (),
                _ => return false,
            }
        }
        false
    }
}
