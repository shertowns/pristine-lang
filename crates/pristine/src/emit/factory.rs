use super::*;

/// Producers return checked Pristine values. Only this Luau boundary makes
/// mutable tables and translates nominal record fields to source names.
pub(super) fn emit(module: &Module, out: &mut String) -> String {
    if module.factories.is_empty() {
        return String::new();
    }
    out.push_str("local host_copy: {(any) -> any} = {}\n");
    let mut shapes = Vec::new();
    let mut exports = String::new();
    for factory in &module.factories {
        let producer = &factory.producer.text;
        let f = module.functions.iter().find(|f| f.name.text == *producer)
            .expect("checked host factory producer");
        let result = materialize(module, f.result, &format!("functions.f_{producer}()"), &mut shapes, out);
        writeln!(exports, "    [\"{}\"] = function() return {result} end,", factory.name.text).unwrap();
    }
    exports
}

fn materialize(module: &Module, ty: Type, value: &str, shapes: &mut Vec<Type>, out: &mut String) -> String {
    match ty {
        Type::Spatial(kind) => {
            let name = kind.factory_type().expect("checked native factory type");
            if spatial::Kind::enum_family(name).is_some() {
                return format!("(assert(engine.spatial.toEnum('{name}', {value}), 'invalid native {name} in factory'))");
            }
            return format!("(assert(engine.spatial.to{name}({value}), 'invalid native {name} in factory'))");
        }
        Type::Nominal(_) | Type::Applied(_) => (),
        _ => return value.to_owned(),
    }
    if let Some(i) = shapes.iter().position(|&shape| shape == ty) {
        return format!("host_copy[{}]({value})", i + 1);
    }
    let id = shapes.len() + 1;
    shapes.push(ty);
    let mut body = String::new();
    match ty {
        Type::Nominal(n) => {
            let Shape::Record(fields) = &module.declarations[n].shape else { unreachable!() };
            body.push_str("    return {\n");
            for (name, field_ty) in fields {
                let field = &name.text;
                let source = format!("v.f_{field}");
                let item = if let Some(Applied::Option(inner)) = Applied::of(*field_ty, &module.applied) {
                    let present = materialize(module, inner, &source, shapes, out);
                    format!("if {source} == nil then nil else {present}")
                } else {
                    materialize(module, *field_ty, &source, shapes, out)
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
            let item = materialize(module, item_ty, "item", shapes, out);
            writeln!(body, "    local copy: any = {alloc}\n    for key, item in next, v do copy[key] = {item} end\n    return copy").unwrap();
        }
        _ => unreachable!(),
    }
    writeln!(out, "host_copy[{id}] = function(v: any): any\n{body}end").unwrap();
    format!("host_copy[{id}]({value})")
}
