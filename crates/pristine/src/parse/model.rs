use super::*;
use crate::explore::Model;
use std::collections::BTreeMap;

impl Parser<'_> {
    pub(super) fn model(&mut self) -> Result<Model> {
        let title = self.peek();
        if !title.s.starts_with('"') {
            return Err(self.expected("quoted model name"));
        }
        self.at += 1;
        let name = Name {
            text: strings::literal(title.s, 0)?.0,
            span: title.span,
        };
        if name.text.trim().is_empty() || name.text.chars().any(char::is_control) {
            return Err(error(
                "E0253",
                name.span,
                "expected a nonempty printable model name",
            ));
        }
        self.expect("{")?;
        let mut fields = BTreeMap::new();
        self.list("}", |p| {
            let key = p.name()?;
            if !matches!(
                key.text.as_str(),
                "initial" | "actions" | "step" | "invariant"
            ) {
                return Err(error(
                    "E0253",
                    key.span,
                    "expected initial, actions, step or invariant",
                ));
            }
            p.expect(":")?;
            if fields.insert(key.text, p.name()?).is_some() {
                return Err(error("E0202", key.span, "duplicate model entry"));
            }
            Ok(())
        })?;
        let mut take = |field: &str| {
            fields
                .remove(field)
                .ok_or_else(|| error("E0253", name.span, format!("model is missing '{field}'")))
        };
        Ok(Model {
            initial: take("initial")?,
            actions: take("actions")?,
            step: take("step")?,
            invariant: take("invariant")?,
            name,
        })
    }
}
