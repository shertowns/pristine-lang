//! Schema-driven typed JSON encoding and decoding for Pristine values.
use super::*;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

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
        checked: &mut Vec<Type>,
    ) -> Result<()> {
        if checked.contains(&ty) {
            return Ok(());
        }
        if path.contains(&ty) {
            return Err(error(
                "E0201",
                span,
                "JSON codec requires a nonrecursive type",
            ));
        }
        path.push(ty);
        let res = with_stack(|| {
            match ty {
            Type::Bool
            | Type::Int
            | Type::U32
            | Type::I32
            | Type::Number
            | Type::Refined(_)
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
                        check(inner, applied, declarations, span, path, checked)
                    }
                }
                Applied::Array(item) => check(item, applied, declarations, span, path, checked),
                Applied::Map(Type::String, val) => check(val, applied, declarations, span, path, checked),
                _ => Err(error(
                    "E0201",
                    span,
                    "JSON codec supports scalars, Option, Array, Map<string, V>, and plain records/enums",
                )),
            },
            Type::Nominal(id) => {
                let decl = &declarations[&id];
                if decl.resource {
                    Err(error(
                        "E0201",
                        span,
                        "JSON codec cannot encode or decode resource types",
                    ))
                } else {
                    match &decl.shape {
                        Shape::Record(fields) => {
                            for (_, fty) in fields {
                                check(*fty, applied, declarations, span, path, checked)?;
                            }
                            Ok(())
                        }
                        Shape::Enum(variants) => {
                            for (_, fields) in variants {
                                for (_, fty) in fields {
                                    check(*fty, applied, declarations, span, path, checked)?;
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
        }
        });
        path.pop();
        if res.is_ok() {
            checked.push(ty);
        }
        res
    }
    check(
        ty,
        applied,
        declarations,
        span,
        &mut Vec::new(),
        &mut Vec::new(),
    )
}

// Preserve the physical slot when sorting enum payload keys for the wire.
pub(crate) fn sorted_fields(fields: &[(Name, Type)]) -> Vec<(usize, &(Name, Type))> {
    let mut sorted: Vec<_> = fields.iter().enumerate().collect();
    sorted.sort_unstable_by_key(|(_, (name, _))| &name.text);
    sorted
}

/// One descriptor per distinct type. Children precede their parents so a
/// nominal chain or a shared subtree never becomes a nested Luau literal.
#[derive(Default)]
pub(crate) struct Schemas {
    order: Vec<Type>,
    pub(crate) definitions: String,
}

impl Schemas {
    pub(crate) fn intern(
        &mut self,
        ty: Type,
        applied: &[Applied],
        declarations: &[Declaration],
    ) -> String {
        if let Some(index) = self.order.iter().position(|t| *t == ty) {
            return format!("json_codec.schemas[{}]", index + 1);
        }
        let value = with_stack(|| self.descriptor(ty, applied, declarations));
        self.order.push(ty);
        let id = self.order.len();
        let slot = format!("json_codec.schemas[{id}]");
        writeln!(self.definitions, "{slot} = {value}").unwrap();
        slot
    }

    fn schema_field(
        &mut self,
        name: &str,
        slot_kv: &str,
        fty: Type,
        applied: &[Applied],
        declarations: &[Declaration],
    ) -> String {
        let opt = matches!(Applied::of(fty, applied), Some(Applied::Option(_)));
        let schema = self.intern(fty, applied, declarations);
        format!("{{name={name:?},{slot_kv},schema=({schema} :: any),opt={opt}}}")
    }

    fn descriptor(
        &mut self,
        ty: Type,
        applied: &[Applied],
        declarations: &[Declaration],
    ) -> String {
        match ty {
            Type::Bool => "{k='bool'}".into(),
            Type::Int => "{k='int'}".into(),
            Type::U32 => "{k='u32'}".into(),
            Type::I32 => "{k='i32'}".into(),
            Type::Number => "{k='number'}".into(),
            Type::Refined(b) => format!("{{k='refined',lo={:?},hi={:?}}}", b.lower(), b.upper()),
            Type::String => "{k='string'}".into(),
            Type::Applied(id) => match applied[id] {
                Applied::Option(inner) => format!(
                    "{{k='opt',inner={}}}",
                    self.intern(inner, applied, declarations)
                ),
                Applied::Array(item) => format!(
                    "{{k='arr',item={}}}",
                    self.intern(item, applied, declarations)
                ),
                Applied::Map(Type::String, val) => {
                    let opt = matches!(Applied::of(val, applied), Some(Applied::Option(_)));
                    format!(
                        "{{k='map',id=-{},val={},optVal={opt}}}",
                        id + 1,
                        self.intern(val, applied, declarations)
                    )
                }
                _ => unreachable!("validated JSON applied type"),
            },
            Type::Nominal(id) => match &declarations.get(id).expect("nominal declaration").shape {
                Shape::Record(fields) => {
                    let entries: Vec<_> = sorted_fields(fields)
                        .into_iter()
                        .map(|(_, (n, fty))| {
                            self.schema_field(
                                &n.text,
                                &format!("key='f_{}'", n.text),
                                *fty,
                                applied,
                                declarations,
                            )
                        })
                        .collect();
                    format!("{{k='rec',id={id},fields={{{}}}}}", entries.join(","))
                }
                Shape::Enum(variants) => {
                    let entries: Vec<_> = variants
                        .iter()
                        .map(|(vname, fields)| {
                            let fitems: Vec<_> = sorted_fields(fields)
                                .into_iter()
                                .map(|(i, (fnm, fty))| {
                                    self.schema_field(
                                        &fnm.text,
                                        &format!("slot='p_{i}'"),
                                        *fty,
                                        applied,
                                        declarations,
                                    )
                                })
                                .collect();
                            format!("[{:?}]={{{}}}", vname.text, fitems.join(","))
                        })
                        .collect();
                    format!(
                        "{{k='enum',id={id},variants=({{{}}} :: any)}}",
                        entries.join(",")
                    )
                }
            },
            _ => unreachable!("validated JSON type"),
        }
    }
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
        use serde_json::Value as J;
        match (ty, value) {
            (Type::Bool, Value::Bool(b)) => Ok(J::Bool(*b)),
            (Type::Int, Value::Int(n)) => Ok(J::Number((*n).into())),
            (Type::U32, Value::U32(n)) => Ok(J::Number((*n).into())),
            (Type::I32, Value::I32(n)) => Ok(J::Number((*n).into())),
            (Type::Number | Type::Refined(_), Value::Number(n)) => {
                let clean = if *n == 0.0 { 0.0 } else { *n };
                serde_json::Number::from_f64(clean)
                    .map(J::Number)
                    .ok_or_else(|| "nonfinite number".into())
            }
            (Type::String, Value::String(s)) => Ok(J::String(s.clone())),
            (Type::Applied(id), _) => match (&module.applied[id], value) {
                (Applied::Option(_), Value::Aggregate(agg)) if agg.tag() == Some("None") => {
                    Ok(J::Null)
                }
                (Applied::Option(inner), Value::Aggregate(agg)) if agg.tag() == Some("Some") => {
                    to_json(module, *inner, &agg.fields()[0].1)
                }
                (Applied::Option(_), _) => Err("expected Option".into()),
                (Applied::Array(item), Value::Array(items)) => items
                    .iter()
                    .map(|el| to_json(module, *item, el))
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map(J::Array),
                (Applied::Array(_), _) => Err("expected Array".into()),
                (Applied::Map(Type::String, val_ty), Value::Map(map)) => {
                    let mut obj = serde_json::Map::new();
                    for (path, v) in &map.entries {
                        let [maps::Component::Text(k)] = path.as_slice() else {
                            return Err("expected string map key".into());
                        };
                        obj.insert(k.clone(), to_json(module, *val_ty, v)?);
                    }
                    Ok(J::Object(obj))
                }
                (Applied::Map(Type::String, _), _) => Err("expected Map".into()),
                _ => Err("unsupported JSON type".into()),
            },
            (Type::Nominal(id), Value::Aggregate(agg)) => {
                let decl = module
                    .declarations
                    .get(id)
                    .ok_or_else(|| "unknown nominal type".to_string())?;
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
                        Ok(J::Object(obj))
                    }
                    Shape::Enum(variants) => {
                        let tag = agg.tag().ok_or_else(|| "expected enum tag".to_string())?;
                        let (_, vfields) = variants
                            .iter()
                            .find(|(vn, _)| vn.text == tag)
                            .ok_or_else(|| format!("unknown enum variant '{tag}'"))?;
                        let mut obj = serde_json::Map::new();
                        obj.insert("tag".into(), J::String(tag.into()));
                        if !vfields.is_empty() {
                            let mut fobj = serde_json::Map::new();
                            for ((fnm, fty), (_, fval)) in vfields.iter().zip(agg.fields()) {
                                fobj.insert(fnm.text.clone(), to_json(module, *fty, fval)?);
                            }
                            obj.insert("fields".into(), J::Object(fobj));
                        }
                        Ok(J::Object(obj))
                    }
                }
            }
            (Type::Nominal(_), _) => Err("expected nominal aggregate".into()),
            (Type::Bool, _) => Err("expected bool".into()),
            (Type::Int, _) => Err("expected int".into()),
            (Type::U32, _) => Err("expected u32".into()),
            (Type::I32, _) => Err("expected i32".into()),
            (Type::Number | Type::Refined(_), _) => Err("expected number".into()),
            (Type::String, _) => Err("expected string".into()),
            _ => Err("unsupported JSON type".into()),
        }
    }
    let jv = to_json(module, ty, value)?;
    serde_json::to_string(&jv).map_err(|e| e.to_string())
}

fn decode_int(
    raw: &serde_json::Value,
    lo: f64,
    hi: f64,
    msg: &str,
) -> std::result::Result<f64, String> {
    let n = raw.as_f64().ok_or_else(|| msg.to_string())?;
    if !n.is_finite() || n.fract() != 0.0 || !(lo..=hi).contains(&n) {
        return Err(msg.into());
    }
    Ok(n)
}

// Luau counts the root at depth zero and reads even ignored fields. Check
// the original token stream before serde collapses duplicate object keys.
// Strings and escaped quotes cannot introduce or close a container.
fn check_decode_depth(src: &str) -> std::result::Result<usize, String> {
    let mut keys = 0;
    let mut depth = 0usize;
    let mut bytes = src.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b']' | b'}' => depth = depth.saturating_sub(1),
            b' ' | b'\n' | b'\r' | b'\t' => {}
            _ if depth > 64 => return Err("JSON nesting exceeds maximum depth".into()),
            b'[' | b'{' => depth += 1,
            b':' => keys += 1,
            b'"' => {
                while let Some(c) = bytes.next() {
                    if c == b'"' {
                        break;
                    }
                    if c == b'\\' {
                        bytes.next();
                    }
                }
            }
            _ => {}
        }
    }
    Ok(keys)
}

// Count actual values in the parsed tree. A duplicate property, including
// escaped spellings, leaves fewer keys here than in the source token stream.
fn dimensions(value: &serde_json::Value) -> (usize, usize) {
    use serde_json::Value::*;
    let plus = |(values, keys), child| {
        let (n, k) = dimensions(child);
        (values + n, keys + k)
    };
    match value {
        Object(obj) => obj.values().fold((1, obj.len()), plus),
        Array(items) => items.iter().fold((1, 0), plus),
        _ => (1, 0),
    }
}

/// Decode JSON text into a checked Pristine runtime `Value`, returning `Ok(val)` or `Err(msg)`.
pub(crate) fn decode_value(
    module: &Module,
    ty: Type,
    src: &str,
    strict: bool,
) -> std::result::Result<Value, String> {
    let result = decode_inner(module, ty, src, strict);
    if strict {
        result.map_err(|_| "invalid schema document".into())
    } else {
        result
    }
}

fn decode_inner(
    module: &Module,
    ty: Type,
    src: &str,
    strict: bool,
) -> std::result::Result<Value, String> {
    if strict && src.len() > 262_144 {
        return Err("schema byte budget".into());
    }
    let raw_keys = check_decode_depth(src)?;
    let root: serde_json::Value =
        serde_json::from_str(src).map_err(|e| format!("invalid JSON: {e}"))?;
    if strict {
        let (nodes, keys) = dimensions(&root);
        if nodes > 16_384 || keys != raw_keys {
            return Err("schema size or duplicate property".into());
        }
    }

    fn decode_field(
        module: &Module,
        obj: &serde_json::Map<String, serde_json::Value>,
        name: &str,
        fty: Type,
        missing: &str,
        prefix: &str,
        strict: bool,
    ) -> std::result::Result<Value, String> {
        let is_opt = matches!(Applied::of(fty, &module.applied), Some(Applied::Option(_)));
        match obj.get(name) {
            None if strict => Err("missing schema field".into()),
            None | Some(serde_json::Value::Null) if is_opt => Ok(module.option_value(fty, None)),
            None | Some(serde_json::Value::Null) => Err(format!("{missing} '{name}'")),
            Some(rv) => {
                from_json(module, fty, rv, strict).map_err(|e| format!("{prefix} '{name}': {e}"))
            }
        }
    }

    fn from_json(
        module: &Module,
        ty: Type,
        raw: &serde_json::Value,
        strict: bool,
    ) -> std::result::Result<Value, String> {
        if strict && matches!(ty, Type::Int | Type::I32 | Type::U32) && !raw.is_i64() {
            return Err("expected integer literal".into());
        }
        match ty {
            Type::Bool => raw
                .as_bool()
                .map(Value::Bool)
                .ok_or_else(|| "expected boolean".into()),
            Type::Int => Ok(Value::Int(decode_int(
                raw,
                -(MAX_INT as f64),
                MAX_INT as f64,
                "expected exact int",
            )? as i64)),
            Type::U32 => Ok(Value::U32(
                decode_int(raw, 0.0, u32::MAX as f64, "expected u32")? as u32,
            )),
            Type::I32 => {
                Ok(Value::I32(
                    decode_int(raw, i32::MIN as f64, i32::MAX as f64, "expected i32")? as i32,
                ))
            }
            Type::Number | Type::Refined(_) => {
                let n = raw
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| "expected finite number".to_string())?;
                if let Type::Refined(b) = ty {
                    if n < b.lower() || n > b.upper() {
                        return Err("number outside refinement bounds".into());
                    }
                }
                Ok(Value::Number(if n == 0.0 { 0.0 } else { n }))
            }
            Type::String => raw
                .as_str()
                .map(|s| Value::String(s.to_owned()))
                .ok_or_else(|| "expected string".into()),
            Type::Applied(id) => match module.applied[id] {
                Applied::Option(inner) => {
                    let payload = (!raw.is_null())
                        .then(|| from_json(module, inner, raw, strict))
                        .transpose()?;
                    Ok(module.option_value(ty, payload))
                }
                Applied::Array(item) => raw
                    .as_array()
                    .ok_or_else(|| "expected JSON array".to_string())?
                    .iter()
                    .map(|el| from_json(module, item, el, strict))
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map(Value::Array),
                Applied::Map(Type::String, val_ty) => {
                    let obj = raw
                        .as_object()
                        .ok_or_else(|| "expected JSON object for Map".to_string())?;
                    #[allow(clippy::mutable_key_type)]
                    let mut entries = BTreeMap::new();
                    for (k, v) in obj {
                        entries.insert(
                            vec![maps::Component::Text(k.clone())],
                            from_json(module, val_ty, v, strict)?,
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
                    .get(id)
                    .ok_or_else(|| "unknown nominal type".to_string())?;
                let obj = raw
                    .as_object()
                    .ok_or_else(|| "expected JSON object".to_string())?;
                match &decl.shape {
                    Shape::Record(fields) => {
                        if strict && obj.len() != fields.len() {
                            return Err("schema fields".into());
                        }
                        let built = fields
                            .iter()
                            .map(|(fname, fty)| {
                                Ok((
                                    fname.text.clone(),
                                    decode_field(
                                        module,
                                        obj,
                                        &fname.text,
                                        *fty,
                                        "missing required field",
                                        "field",
                                        strict,
                                    )?,
                                ))
                            })
                            .collect::<std::result::Result<Vec<_>, String>>()?;
                        Ok(module.model_record(decl, built))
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
                        if strict && obj.len() != 1 + usize::from(!vfields.is_empty()) {
                            return Err("enum fields".into());
                        }
                        let mut built = Vec::with_capacity(vfields.len());
                        if !vfields.is_empty() {
                            let fobj = obj
                                .get("fields")
                                .and_then(serde_json::Value::as_object)
                                .ok_or_else(|| {
                                    format!("expected 'fields' object for enum variant '{tag}'")
                                })?;
                            if strict && fobj.len() != vfields.len() {
                                return Err("enum fields".into());
                            }
                            for (idx, (fnm, fty)) in vfields.iter().enumerate() {
                                built.push((
                                    idx.to_string(),
                                    decode_field(
                                        module,
                                        fobj,
                                        &fnm.text,
                                        *fty,
                                        "missing enum field",
                                        "enum field",
                                        strict,
                                    )?,
                                ));
                            }
                        }
                        Ok(module.model_nominal(decl, Some(tag.into()), built))
                    }
                }
            }
            _ => Err("unsupported JSON type".into()),
        }
    }

    from_json(module, ty, &root, strict)
}
