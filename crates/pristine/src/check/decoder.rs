use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HostSchema {
    Decoder,
    Materialized,
    NativeResult,
}

impl Checker {
    pub(super) fn check_host_schema(
        &self,
        schema: HostSchema,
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
                match schema {
                    HostSchema::Decoder => "host decoder requires a nonrecursive data schema",
                    HostSchema::Materialized => "writable host export requires a nonrecursive data schema",
                    HostSchema::NativeResult => "native record result requires a nonrecursive data schema",
                },
            ));
        }
        path.push(ty);
        let invalid = || {
            error(
                "E0240",
                span,
                match schema {
                    HostSchema::Decoder => "host decoder requires scalar data, plain records, dense arrays or string-keyed dictionaries",
                    HostSchema::Materialized => "writable host export requires scalar data, a supported Roblox datatype, plain records, dense arrays or scalar-keyed maps; Option is supported only on record fields",
                    HostSchema::NativeResult => "native record result requires scalar data or plain records",
                },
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
            Type::Spatial(kind) if schema == HostSchema::Materialized && kind.factory_type().is_some() => (),
            Type::Nominal(id) => {
                let d = &self.declarations[&id];
                let Shape::Record(fields) = &d.shape else {
                    return Err(invalid());
                };
                if d.resource || d.opaque {
                    return Err(invalid());
                }
                for (_, field) in fields {
                    // A missing record key represents None. It cannot represent
                    // a missing array element or distinguish nested options.
                    let ty = match (schema, Applied::of(*field, &self.applied)) {
                        (HostSchema::Materialized, Some(Applied::Option(inner))) => inner,
                        _ => *field,
                    };
                    self.check_host_schema(schema, ty, span, path, checked)?;
                }
            }
            Type::Applied(id) if schema != HostSchema::NativeResult => {
                let item = match self.applied[id] {
                    Applied::Array(item) | Applied::Map(Type::String | Type::Bytes, item) => item,
                    Applied::Map(Type::Int | Type::I32 | Type::U32 | Type::Bool, item)
                        if schema == HostSchema::Materialized => item,
                    _ => return Err(invalid()),
                };
                self.check_host_schema(schema, item, span, path, checked)?;
            }
            _ => return Err(invalid()),
        }
        path.pop();
        checked.push(ty);
        Ok(())
    }
}
