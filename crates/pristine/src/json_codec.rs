//! Schema-driven typed JSON encoding and decoding for Pristine values.
use super::*;
use std::collections::{BTreeMap, HashMap};

/// Validate that `ty` is non-recursive and representable in JSON.
pub(crate) fn validate_type(
    ty: Type,
    applied: &[Applied],
    declarations: &HashMap<usize, Declaration>,
    span: Span,
) -> Result<()> {
    fn check(
        ty: Type,
        applied: &[Applied],
        declarations: &HashMap<usize, Declaration>,
        span: Span,
        path: &mut Vec<Type>,
    ) -> Result<()> {
        if path.contains(&ty) {
            return Err(error("E0201", span, "JSON codec requires a nonrecursive type"));
        }
        path.push(ty);
        let res = match ty {
            Type::Bool
            | Type::Int
            | Type::U32
            | Type::I32
            | Type::Number
            | Type::Refined(_)
            | Type::Measured(_)
            | Type::String => Ok(()),
            Type::Applied(id) => match applied[id] {
                Applied::Option(inner) => {
                    if matches!(Applied::of(inner, applied), Some(Applied::Option(_))) {
                        Err(error(
                            "E0201",
                            span,
                            "JSON codec does not support nested Option<Option<T>>",
                        ))
                    } else {
                        check(inner, applied, declarations, span, path)
                    }
                }
                Applied::Array(item) => check(item, applied, declarations, span, path),
                Applied::Map(Type::String, val) => check(val, applied, declarations, span, path),
                _ => Err(error(
                    "E0201",
                    span,
                    "JSON codec supports scalars, Option, Array, Map<string, V>, and plain records/enums",
                )),
            },
            Type::Nominal(id) => {
                let decl = &declarations[&id];
                if decl.resource || decl.opaque {
                    Err(error(
                        "E0201",
                        span,
                        "JSON codec cannot encode or decode opaque or resource types",
                    ))
                } else {
                    match &decl.shape {
                        Shape::Record(fields) => {
                            for (_, fty) in fields {
                                check(*fty, applied, declarations, span, path)?;
                            }
                            Ok(())
                        }
                        Shape::Enum(variants) => {
                            for (_, fields) in variants {
                                for (_, fty) in fields {
                                    check(*fty, applied, declarations, span, path)?;
                                }
                            }
                            Ok(())
                        }
                    }
                }
            }
            _ => Err(error(
                "E0201",
                span,
                "JSON codec supports scalars, Option, Array, Map<string, V>, and plain records/enums",
            )),
        };
        path.pop();
        res
    }
    check(ty, applied, declarations, span, &mut Vec::new())
}

/// Emit a Luau schema descriptor literal for a validated JSON type.
pub(crate) fn luau_schema(
    ty: Type,
    applied: &[Applied],
    declarations: &[Declaration],
) -> String {
    fn build(ty: Type, applied: &[Applied], declarations: &[Declaration]) -> String {
        match ty {
            Type::Bool => "{k='bool'}".into(),
            Type::Int => "{k='int'}".into(),
            Type::U32 => "{k='u32'}".into(),
            Type::I32 => "{k='i32'}".into(),
            Type::Number | Type::Measured(_) => "{k='number'}".into(),
            Type::Refined(bounds) => {
                format!("{{k='refined',lo={:?},hi={:?}}}", bounds.lower(), bounds.upper())
            }
            Type::String => "{k='string'}".into(),
            Type::Applied(id) => match applied[id] {
                Applied::Option(inner) => {
                    format!("{{k='opt',inner={}}}", build(inner, applied, declarations))
                }
                Applied::Array(item) => {
                    format!("{{k='arr',item={}}}", build(item, applied, declarations))
                }
                Applied::Map(Type::String, val) => {
                    let opt = matches!(Applied::of(val, applied), Some(Applied::Option(_)));
                    format!(
                        "{{k='map',id=-{id},val={},optVal={opt}}}",
                        build(val, applied, declarations)
                    )
                }
                _ => unreachable!("validated JSON applied type"),
            },
            Type::Nominal(id) => {
                let decl = declarations
                    .iter()
                    .find(|d| d.id == Type::Nominal(id))
                    .expect("nominal declaration");
                match &decl.shape {
                    Shape::Record(fields) => {
                        let entries: Vec<String> = fields
                            .iter()
                            .map(|(n, fty)| {
                                let opt =
                                    matches!(Applied::of(*fty, applied), Some(Applied::Option(_)));
                                format!(
                                    "{{name={:?},key='f_{}',schema={},opt={opt}}}",
                                    n.text,
                                    n.text,
                                    build(*fty, applied, declarations)
                                )
                            })
                            .collect();
                        format!("{{k='rec',id={id},fields={{{}}}}}", entries.join(","))
                    }
                    Shape::Enum(variants) => {
                        let entries: Vec<String> = variants
                            .iter()
                            .map(|(vname, fields)| {
                                let fitems: Vec<String> = fields
                                    .iter()
                                    .enumerate()
                                    .map(|(i, (fnm, fty))| {
                                        let opt = matches!(
                                            Applied::of(*fty, applied),
                                            Some(Applied::Option(_))
                                        );
                                        format!(
                                            "{{name={:?},slot='p_{i}',schema={},opt={opt}}}",
                                            fnm.text,
                                            build(*fty, applied, declarations)
                                        )
                                    })
                                    .collect();
                                format!("[{:?}]={{{}}}", vname.text, fitems.join(","))
                            })
                            .collect();
                        format!("{{k='enum',id={id},variants={{{}}}}}", entries.join(","))
                    }
                }
            }
            _ => unreachable!("validated JSON type"),
        }
    }
    build(ty, applied, declarations)
}

/// Encode a checked Pristine runtime `Value` into canonical JSON text.
pub(crate) fn encode_value(
    module: &Module,
    ty: Type,
    value: &Value,
) -> std::result::Result<String, String> {
    fn to_json(
        module: &Module,
        ty: Type,
        value: &Value,
    ) -> std::result::Result<serde_json::Value, String> {
        match ty {
            Type::Bool => match value {
                Value::Bool(b) => Ok(serde_json::Value::Bool(*b)),
                _ => Err("expected bool".into()),
            },
            Type::Int => match value {
                Value::Int(n) => Ok(serde_json::Value::Number((*n).into())),
                _ => Err("expected int".into()),
            },
            Type::U32 => match value {
                Value::U32(n) => Ok(serde_json::Value::Number((*n).into())),
                _ => Err("expected u32".into()),
            },
            Type::I32 => match value {
                Value::I32(n) => Ok(serde_json::Value::Number((*n).into())),
                _ => Err("expected i32".into()),
            },
            Type::Number | Type::Refined(_) | Type::Measured(_) => match value {
                Value::Number(n) => {
                    let clean = if *n == 0.0 { 0.0 } else { *n };
                    serde_json::Number::from_f64(clean)
                        .map(serde_json::Value::Number)
                        .ok_or_else(|| "nonfinite number".into())
                }
                _ => Err("expected number".into()),
            },
            Type::String => match value {
                Value::String(s) => Ok(serde_json::Value::String(s.clone())),
                _ => Err("expected string".into()),
            },
            Type::Applied(id) => match module.applied[id] {
                Applied::Option(inner) => match value {
                    Value::Aggregate(agg) if agg.tag() == Some("None") => {
                        Ok(serde_json::Value::Null)
                    }
                    Value::Aggregate(agg) if agg.tag() == Some("Some") => {
                        to_json(module, inner, &agg.fields()[0].1)
                    }
                    _ => Err("expected Option".into()),
                },
                Applied::Array(item) => match value {
                    Value::Array(items) => {
                        let mut out = Vec::with_capacity(items.len());
                        for el in items {
                            out.push(to_json(module, item, el)?);
                        }
                        Ok(serde_json::Value::Array(out))
                    }
                    _ => Err("expected Array".into()),
                },
                Applied::Map(Type::String, val_ty) => match value {
                    Value::Map(map) => {
                        let mut sorted = BTreeMap::new();
                        for (path, v) in &map.entries {
                            let [maps::Component::Text(k)] = path.as_slice() else {
                                return Err("expected string map key".into());
                            };
                            sorted.insert(k.clone(), to_json(module, val_ty, v)?);
                        }
                        let mut obj = serde_json::Map::new();
                        for (k, v) in sorted {
                            obj.insert(k, v);
                        }
                        Ok(serde_json::Value::Object(obj))
                    }
                    _ => Err("expected Map".into()),
                },
                _ => Err("unsupported JSON type".into()),
            },
            Type::Nominal(id) => {
                let decl = module
                    .declarations
                    .iter()
                    .find(|d| d.id == Type::Nominal(id))
                    .ok_or_else(|| "unknown nominal type".to_string())?;
                let Value::Aggregate(agg) = value else {
                    return Err("expected nominal aggregate".into());
                };
                match &decl.shape {
                    Shape::Record(fields) => {
                        let mut obj = serde_json::Map::new();
                        for (fname, fty) in fields {
                            let (_, fval) = agg
                                .fields()
                                .iter()
                                .find(|(k, _)| k == &fname.text)
                                .ok_or_else(|| format!("missing record field '{}'", fname.text))?;
                            obj.insert(fname.text.clone(), to_json(module, *fty, fval)?);
                        }
                        Ok(serde_json::Value::Object(obj))
                    }
                    Shape::Enum(variants) => {
                        let tag = agg.tag().ok_or_else(|| "expected enum tag".to_string())?;
                        let (_, vfields) = variants
                            .iter()
                            .find(|(vn, _)| vn.text == tag)
                            .ok_or_else(|| format!("unknown enum variant '{tag}'"))?;
                        let mut obj = serde_json::Map::new();
                        obj.insert("tag".into(), serde_json::Value::String(tag.into()));
                        if !vfields.is_empty() {
                            let mut fobj = serde_json::Map::new();
                            for ((fnm, fty), (_, fval)) in vfields.iter().zip(agg.fields()) {
                                fobj.insert(fnm.text.clone(), to_json(module, *fty, fval)?);
                            }
                            obj.insert("fields".into(), serde_json::Value::Object(fobj));
                        }
                        Ok(serde_json::Value::Object(obj))
                    }
                }
            }
            _ => Err("unsupported JSON type".into()),
        }
    }
    let jv = to_json(module, ty, value)?;
    serde_json::to_string(&jv).map_err(|e| e.to_string())
}

/// Decode JSON text into a checked Pristine runtime `Value`, returning `Ok(val)` or `Err(msg)`.
pub(crate) fn decode_value(
    module: &Module,
    ty: Type,
    src: &str,
) -> std::result::Result<Value, String> {
    let root: serde_json::Value =
        serde_json::from_str(src).map_err(|e| format!("invalid JSON: {e}"))?;

    fn from_json(
        module: &Module,
        ty: Type,
        raw: &serde_json::Value,
    ) -> std::result::Result<Value, String> {
        match ty {
            Type::Bool => raw
                .as_bool()
                .map(Value::Bool)
                .ok_or_else(|| "expected boolean".into()),
            Type::Int => {
                let n = raw.as_f64().ok_or_else(|| "expected exact int".to_string())?;
                if !n.is_finite() || n.fract() != 0.0 || n.abs() > MAX_INT as f64 {
                    return Err("expected exact int".into());
                }
                Ok(Value::Int(n as i64))
            }
            Type::U32 => {
                let n = raw.as_f64().ok_or_else(|| "expected u32".to_string())?;
                if !n.is_finite() || n.fract() != 0.0 || !(0.0..=u32::MAX as f64).contains(&n) {
                    return Err("expected u32".into());
                }
                Ok(Value::U32(n as u32))
            }
            Type::I32 => {
                let n = raw.as_f64().ok_or_else(|| "expected i32".to_string())?;
                if !n.is_finite()
                    || n.fract() != 0.0
                    || !(i32::MIN as f64..=i32::MAX as f64).contains(&n)
                {
                    return Err("expected i32".into());
                }
                Ok(Value::I32(n as i32))
            }
            Type::Number | Type::Measured(_) => {
                let n = raw
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| "expected finite number".to_string())?;
                Ok(Value::Number(if n == 0.0 { 0.0 } else { n }))
            }
            Type::Refined(bounds) => {
                let n = raw
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| "expected finite number".to_string())?;
                if n < bounds.lower() || n > bounds.upper() {
                    return Err("number outside refinement bounds".into());
                }
                Ok(Value::Number(if n == 0.0 { 0.0 } else { n }))
            }
            Type::String => raw
                .as_str()
                .map(|s| Value::String(s.to_owned()))
                .ok_or_else(|| "expected string".into()),
            Type::Applied(id) => match module.applied[id] {
                Applied::Option(inner) => {
                    if raw.is_null() {
                        Ok(module.option_value(ty, None))
                    } else {
                        Ok(module.option_value(ty, Some(from_json(module, inner, raw)?)))
                    }
                }
                Applied::Array(item) => {
                    let arr = raw
                        .as_array()
                        .ok_or_else(|| "expected JSON array".to_string())?;
                    let mut out = Vec::with_capacity(arr.len());
                    for el in arr {
                        out.push(from_json(module, item, el)?);
                    }
                    Ok(Value::Array(out))
                }
                Applied::Map(Type::String, val_ty) => {
                    let obj = raw
                        .as_object()
                        .ok_or_else(|| "expected JSON object for Map".to_string())?;
                    #[allow(clippy::mutable_key_type)]
                    let mut entries = BTreeMap::new();
                    for (k, v) in obj {
                        entries.insert(
                            vec![maps::Component::Text(k.clone())],
                            from_json(module, val_ty, v)?,
                        );
                    }
                    Ok(Value::Map(std::rc::Rc::new(maps::MapValue {
                        ty,
                        module: module.identity.clone(),
                        entries,
                    })))
                }
                _ => Err("unsupported JSON type".into()),
            },
            Type::Nominal(id) => {
                let decl = module
                    .declarations
                    .iter()
                    .find(|d| d.id == Type::Nominal(id))
                    .ok_or_else(|| "unknown nominal type".to_string())?;
                let obj = raw
                    .as_object()
                    .ok_or_else(|| "expected JSON object".to_string())?;
                match &decl.shape {
                    Shape::Record(fields) => {
                        let mut built = Vec::with_capacity(fields.len());
                        for (fname, fty) in fields {
                            let is_opt = matches!(
                                Applied::of(*fty, &module.applied),
                                Some(Applied::Option(_))
                            );
                            let val = match obj.get(&fname.text) {
                                None | Some(serde_json::Value::Null) if is_opt => {
                                    module.option_value(*fty, None)
                                }
                                None | Some(serde_json::Value::Null) => {
                                    return Err(format!("missing required field '{}'", fname.text));
                                }
                                Some(rv) => from_json(module, *fty, rv)
                                    .map_err(|e| format!("field '{}': {e}", fname.text))?,
                            };
                            built.push((fname.text.clone(), val));
                        }
                        Ok(module.record_value(ty, &decl.name.text, built))
                    }
                    Shape::Enum(variants) => {
                        let tag = obj
                            .get("tag")
                            .and_then(serde_json::Value::as_str)
                            .ok_or_else(|| "expected string 'tag' for enum".to_string())?;
                        let (_, vfields) = variants
                            .iter()
                            .find(|(vn, _)| vn.text == tag)
                            .ok_or_else(|| format!("unknown enum variant '{tag}'"))?;
                        let mut built = Vec::with_capacity(vfields.len());
                        if !vfields.is_empty() {
                            let fobj = obj
                                .get("fields")
                                .and_then(serde_json::Value::as_object)
                                .ok_or_else(|| {
                                    format!("expected 'fields' object for enum variant '{tag}'")
                                })?;
                            for (idx, (fnm, fty)) in vfields.iter().enumerate() {
                                let is_opt = matches!(
                                    Applied::of(*fty, &module.applied),
                                    Some(Applied::Option(_))
                                );
                                let val = match fobj.get(&fnm.text) {
                                    None | Some(serde_json::Value::Null) if is_opt => {
                                        module.option_value(*fty, None)
                                    }
                                    None | Some(serde_json::Value::Null) => {
                                        return Err(format!("missing enum field '{}'", fnm.text));
                                    }
                                    Some(rv) => from_json(module, *fty, rv)
                                        .map_err(|e| format!("enum field '{}': {e}", fnm.text))?,
                                };
                                built.push((idx.to_string(), val));
                            }
                        }
                        Ok(module.enum_value(ty, &decl.name.text, tag, built))
                    }
                }
            }
            _ => Err("unsupported JSON type".into()),
        }
    }

    from_json(module, ty, &root)
}
