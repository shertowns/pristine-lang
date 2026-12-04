use super::*;

impl Checker {
    pub(super) fn check_decoder(
        &self,
        ty: Type,
        span: Span,
        path: &mut Vec<Type>,
        checked: &mut Vec<Type>,
    ) -> Result<()> {
        if checked.contains(&ty) {
            return Ok(());
        }
        if path.contains(&ty) {
            return Err(error(
                "E0240",
                span,
                "host decoder requires a nonrecursive data schema",
            ));
        }
        path.push(ty);
        let invalid = || {
            error(
                "E0240",
                span,
                "host decoder requires scalar data, plain records, dense arrays or string-keyed dictionaries",
            )
        };
        match ty {
            Type::Int
            | Type::U32
            | Type::I32
            | Type::Number
            | Type::Refined(_)
            | Type::Measured(_)
            | Type::Bytes
            | Type::String
            | Type::Bool => (),
            Type::Nominal(id) => {
                let d = &self.declarations[&id];
                let Shape::Record(fields) = &d.shape else {
                    return Err(invalid());
                };
                if d.resource || d.opaque {
                    return Err(invalid());
                }
                for (_, field) in fields {
                    self.check_decoder(*field, span, path, checked)?;
                }
            }
            Type::Applied(id) => {
                let item = match self.applied[id] {
                    Applied::Array(item) | Applied::Map(Type::String | Type::Bytes, item) => item,
                    _ => return Err(invalid()),
                };
                self.check_decoder(item, span, path, checked)?;
            }
            _ => return Err(invalid()),
        }
        path.pop();
        checked.push(ty);
        Ok(())
    }
}
