use super::*;

/// Producers return checked Pristine values. Only this Luau boundary makes
/// mutable tables and translates nominal record fields to source names.
pub(super) fn emit(module: &Module, out: &mut String) -> String {
    if module.materialized_exports.is_empty() {
        return String::new();
    }
    let mut shapes = Vec::new();
    let mut helpers = String::new();
    let mut uses_leaf_cache = false;
    let mut exports = String::new();
    for export in &module.materialized_exports {
        let producer = export.checked_producer(module);
        let call = format!("functions.f_{}()", producer.name.text);
        let root_seen = matches!(producer.result, Type::Nominal(_) | Type::Applied(_))
            && needs_cache(module, producer.result);
        let result = materialize(
            module,
            producer.result,
            &call,
            root_seen.then_some("{}"),
            &mut shapes,
            &mut helpers,
            &mut uses_leaf_cache,
        );
        let value = match export.mode {
            Materialization::Factory => format!("function() return {result} end"),
            Materialization::Config => result,
        };
        writeln!(exports, "    [\"{}\"] = {value},", export.name.text).unwrap();
    }
    if uses_leaf_cache {
        out.push_str(
            "local function host_leaf(seen: {[any]: any}, v: any, convert: (any) -> any, label: string): any\n\
             \x20   local cached = seen[v]\n\
             \x20   if cached ~= nil then return cached end\n\
             \x20   local native = assert(convert(v), label)\n\
             \x20   seen[v] = native\n\
             \x20   return native\n\
             end\n",
        );
    }
    if !shapes.is_empty() {
        out.push_str("local host_copy: {any} = {}\n");
        out.push_str(&helpers);
    }
    exports
}

fn needs_cache(module: &Module, ty: Type) -> bool {
    match ty {
        Type::Spatial(kind) => kind
            .factory_type()
            .is_some_and(|name| spatial::Kind::enum_family(name).is_none()),
        Type::Nominal(n) => {
            let Shape::Record(fields) = &module.declarations[n].shape else {
                return false;
            };
            fields.iter().any(|(_, field_ty)| {
                let inner = match Applied::of(*field_ty, &module.applied) {
                    Some(Applied::Option(inner)) => inner,
                    _ => *field_ty,
                };
                needs_cache(module, inner)
            })
        }
        Type::Applied(i) => match module.applied[i] {
            Applied::Array(item) | Applied::Map(_, item) => needs_cache(module, item),
            _ => false,
        },
        _ => false,
    }
}

fn materialize(
    module: &Module,
    ty: Type,
    value: &str,
    seen: Option<&str>,
    shapes: &mut Vec<Type>,
    out: &mut String,
    uses_leaf_cache: &mut bool,
) -> String {
    match ty {
        Type::Spatial(kind) => {
            let name = kind.factory_type().expect("checked native factory type");
            if spatial::Kind::enum_family(name).is_some() {
                return format!("(assert(engine.spatial.toEnum('{name}', {value}), 'invalid native {name} in factory'))");
            }
            if let Some(seen) = seen {
                *uses_leaf_cache = true;
                return format!(
                    "host_leaf({seen}, {value}, engine.spatial.to{name}, 'invalid native {name} in factory')"
                );
            }
            return format!("(assert(engine.spatial.to{name}({value}), 'invalid native {name} in factory'))");
        }
        Type::Nominal(_) | Type::Applied(_) => (),
        _ => return value.to_owned(),
    }
    let cached = needs_cache(module, ty);
    let call_for = |id: usize| {
        if cached {
            let seen = seen.expect("cached compound shape requires a per-materialization table");
            format!("host_copy[{id}]({value}, {seen})")
        } else {
            format!("host_copy[{id}]({value})")
        }
    };
    if let Some(i) = shapes.iter().position(|&shape| shape == ty) {
        return call_for(i + 1);
    }
    let id = shapes.len() + 1;
    shapes.push(ty);
    let child_seen = cached.then_some("seen");
    let mut body = String::new();
    match ty {
        Type::Nominal(n) => {
            let Shape::Record(fields) = &module.declarations[n].shape else { unreachable!() };
            body.push_str("    return {\n");
            for (name, field_ty) in fields {
                let field = &name.text;
                let source = format!("v.f_{field}");
                let item = if let Some(Applied::Option(inner)) = Applied::of(*field_ty, &module.applied) {
                    let present = materialize(module, inner, &source, child_seen, shapes, out, uses_leaf_cache);
                    format!("if {source} == nil then nil else {present}")
                } else {
                    materialize(module, *field_ty, &source, child_seen, shapes, out, uses_leaf_cache)
                };
                writeln!(body, "        [\"{field}\"] = {item},").unwrap();
            }
            body.push_str("    }\n");
        }
        Type::Applied(i) => {
            let (item_ty, alloc) = match module.applied[i] {
                Applied::Array(item) => (item, "table.create(#v)"),
                Applied::Map(_, item) => (item, "{}"),
                _ => unreachable!("checked host factory collection"),
            };
            let item = materialize(module, item_ty, "item", child_seen, shapes, out, uses_leaf_cache);
            writeln!(body, "    local copy: any = {alloc}\n    for key, item in next, v do copy[key] = {item} end\n    return copy").unwrap();
        }
        _ => unreachable!(),
    }
    let sig = if cached {
        "v: any, seen: {[any]: any}"
    } else {
        "v: any"
    };
    writeln!(out, "host_copy[{id}] = function({sig}): any\n{body}end").unwrap();
    call_for(id)
}
