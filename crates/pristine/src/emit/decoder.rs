use super::*;

/// Each supported shape has one decoder. Nil denotes rejection, so false and
/// zero are ordinary successful values. The checker rejects recursive decoder schemas.
pub(super) fn emit_exports(
    module: &Module,
    emitter: &mut Emitter<'_>,
    shapes: &mut Vec<(Type, u32)>,
    out: &mut String,
) -> String {
    let mut exports = String::new();
    for decoder in &module.decoders {
        let id = emit_type(
            decoder.ty,
            decoder.max_entries.as_ref().map(|limit| match limit {
                DecoderLimit::Count(count) => *count,
                DecoderLimit::Constant(_) => unreachable!("checked decoder limit"),
            }),
            module,
            emitter,
            shapes,
            out,
        );
        writeln!(
            exports,
            "    [\"{}\"] = host_decode[{id}],",
            decoder.name.text
        )
        .unwrap();
    }
    exports
}

pub(super) fn emit_type(
    ty: Type,
    max_entries: Option<u32>,
    module: &Module,
    emitter: &mut Emitter<'_>,
    shapes: &mut Vec<(Type, u32)>,
    out: &mut String,
) -> usize {
    let max_entries = max_entries.unwrap_or(DEFAULT_DECODER_MAP_ENTRIES);
    if let Some(i) = shapes.iter().position(|t| *t == (ty, max_entries)) {
        return i + 1;
    }
    if shapes.is_empty() {
        out.push_str("local host_decode: {(any) -> any} = {}\n");
    }
    let id = shapes.len() + 1;
    shapes.push((ty, max_entries));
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
                let sub = emit_type(*field_ty, None, module, emitter, shapes, out);
                let name = &name.text;
                writeln!(body, "    copy.f_{name} = host_decode[{sub}](rawget(raw, \"{name}\"))\n    if copy.f_{name} == nil then return nil end").unwrap();
            }
            writeln!(body, "    return seal({n}, copy)").unwrap();
        }
        Type::Applied(i) => {
            body.push_str(table_guard);
            match module.applied[i] {
                Applied::Map(key, item) => {
                    let sub = emit_type(item, None, module, emitter, shapes, out);
                    body.push_str(
                        "    local count = 0\n    for key in next, raw do\n        count += 1\n",
                    );
                    let valid_key = emitter.guard(key, "key");
                    writeln!(
                        body,
                        "        if count > {max_entries} or not ({valid_key}) then return nil end"
                    )
                    .unwrap();
                    body.push_str("    end\n    local copy: {[string]:any} = {}\n    for key, value in next, raw do\n");
                    writeln!(body, "        local item = host_decode[{sub}](value)").unwrap();
                    body.push_str("        if item == nil then return nil end\n        copy[key] = item\n    end\n    map_sizes[copy] = count\n");
                    writeln!(body, "    return seal(-{}, copy)", i + 1).unwrap();
                }
                Applied::Array(item) => {
                    let sub = emit_type(item, None, module, emitter, shapes, out);
                    // Check the key set before allocating. A lone high index can never
                    // cause the decoder to allocate an array of that length.
                    body.push_str("    local count, highest = 0, 0\n    for key in next, raw do\n        if type(key) ~= 'number' or key < 1 or key ~= math.floor(key) then return nil end\n        highest = math.max(highest, key)\n        count += 1\n    end\n    if count ~= highest then return nil end\n    local copy: {any} = table.create(count)\n    for i = 1, count do\n");
                    writeln!(body, "        local item = host_decode[{sub}](rawget(raw,i))\n        if item == nil then return nil end\n        copy[i] = item\n    end\n    return table.freeze(copy)").unwrap();
                }
                _ => unreachable!(),
            }
        }
        _ => {
            let guard = emitter.guard(ty, "raw");
            let value = if matches!(ty, Type::Int | Type::I32 | Type::U32) {
                "(if raw == 0 then 0 else raw)"
            } else {
                "raw"
            };
            writeln!(body, "    return if {guard} then {value} else nil").unwrap();
        }
    }
    writeln!(
        out,
        "host_decode[{id}] = function(raw: any): any\n{body}end"
    )
    .unwrap();
    id
}
