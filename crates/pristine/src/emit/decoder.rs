use super::*;

/// Each supported shape has one decoder. Nil denotes rejection, so false and
/// zero are ordinary successful values. The checker rejects recursive decoder schemas.
pub(super) fn emit(module: &Module, emitter: &mut Emitter<'_>, out: &mut String) -> String {
    if module.decoders.is_empty() {
        return String::new();
    }
    out.push_str("local host_decode: {(any) -> any} = {}\n");
    let mut shapes = Vec::new();
    let mut exports = String::new();
    for (name, ty) in &module.decoders {
        let id = emit_type(*ty, module, emitter, &mut shapes, out);
        writeln!(exports, "    [\"{}\"] = host_decode[{id}],", name.text).unwrap();
    }
    exports
}

fn emit_type(
    ty: Type,
    module: &Module,
    emitter: &mut Emitter<'_>,
    shapes: &mut Vec<Type>,
    out: &mut String,
) -> usize {
    if let Some(i) = shapes.iter().position(|t| *t == ty) {
        return i + 1;
    }
    let id = shapes.len() + 1;
    shapes.push(ty);
    let mut body = String::new();
    let table_guard = "    if type(raw) ~= 'table' or getmetatable(raw) ~= nil or nominal_types[raw] ~= nil then return nil end\n";
    match ty {
        Type::Nominal(n) => {
            let Shape::Record(fields) = &module.declarations[n].shape else {
                unreachable!()
            };
            body.push_str(table_guard);
            body.push_str("    local copy: {[string]:any} = {}\n");
            for (name, field_ty) in fields {
                let sub = emit_type(*field_ty, module, emitter, shapes, out);
                let name = &name.text;
                writeln!(body, "    copy.f_{name} = host_decode[{sub}](rawget(raw, \"{name}\"))\n    if copy.f_{name} == nil then return nil end").unwrap();
            }
            writeln!(body, "    return seal({n}, copy)").unwrap();
        }
        Type::Applied(i) => {
            let Applied::Array(item) = module.applied[i] else {
                unreachable!()
            };
            let sub = emit_type(item, module, emitter, shapes, out);
            body.push_str(table_guard);
            // Check the key set before allocating. A lone high index can never
            // cause the decoder to allocate an array of that length.
            body.push_str("    local count, highest = 0, 0\n    for key in next, raw do\n        if type(key) ~= 'number' or key < 1 or key ~= math.floor(key) then return nil end\n        highest = math.max(highest, key)\n        count += 1\n    end\n    if count ~= highest then return nil end\n    local copy: {any} = table.create(count)\n    for i = 1, count do\n");
            writeln!(body, "        local item = host_decode[{sub}](rawget(raw,i))\n        if item == nil then return nil end\n        copy[i] = item\n    end\n    return table.freeze(copy)").unwrap();
        }
        _ => {
            let guard = emitter.guard(ty, "raw");
            writeln!(body, "    return if {guard} then raw else nil").unwrap();
        }
    }
    writeln!(
        out,
        "host_decode[{id}] = function(raw: any): any\n{body}end"
    )
    .unwrap();
    id
}
