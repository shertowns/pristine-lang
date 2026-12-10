use super::*;
use std::fmt::Write;

fn luau_str(s: &str) -> String {
    strings::luau_literal(s)
}

fn json_key_str(name: &str) -> String {
    serde_json::to_string(name).expect("valid UTF-8 field name")
}

/// Emits a zero-allocation little-endian `buffer.readu32`/`readu16`/`readu8` check
/// matching `bytes` at 0-based byte offset `p` inside `buf` of length `len`.
fn emit_buf_match(bytes: &[u8], p: &str) -> String {
    let mut parts = Vec::new();
    let n = bytes.len();
    parts.push(format!("{p} + {n} <= len"));
    let mut i = 0usize;
    while i + 4 <= n {
        let w = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        if i == 0 {
            parts.push(format!("buffer.readu32(buf, {p}) == {w}"));
        } else {
            parts.push(format!("buffer.readu32(buf, {p} + {i}) == {w}"));
        }
        i += 4;
    }
    if i + 2 <= n {
        let h = u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        if i == 0 {
            parts.push(format!("buffer.readu16(buf, {p}) == {h}"));
        } else {
            parts.push(format!("buffer.readu16(buf, {p} + {i}) == {h}"));
        }
        i += 2;
    }
    if i < n {
        let b = bytes[i];
        if i == 0 {
            parts.push(format!("buffer.readu8(buf, {p}) == {b}"));
        } else {
            parts.push(format!("buffer.readu8(buf, {p} + {i}) == {b}"));
        }
    }
    parts.join(" and ")
}

struct JsonAotGen<'a> {
    applied: &'a [Applied],
    declarations: &'a [Declaration],
    sealed_nominals: &'a HashSet<usize>,
    seal_all: bool,
    has_present_none: bool,
    enc_fn_order: Vec<Type>,
    dec_fn_order: Vec<Type>,
}

impl<'a> JsonAotGen<'a> {
    fn enc_id(&self, ty: Type) -> usize {
        self.enc_fn_order.iter().position(|t| *t == ty).unwrap()
    }

    fn dec_id(&self, ty: Type) -> usize {
        self.dec_fn_order.iter().position(|t| *t == ty).unwrap()
    }
    fn needs_seal_nominal(&self, id: usize) -> bool {
        self.seal_all || self.sealed_nominals.contains(&id)
    }

    fn decl(&self, id: usize) -> &'a Declaration {
        self.declarations
            .iter()
            .find(|d| d.id == Type::Nominal(id))
            .expect("validated JSON nominal declaration")
    }

    fn collect_enc_type(&mut self, ty: Type) {
        if self.enc_fn_order.contains(&ty) {
            return;
        }
        match ty {
            Type::Applied(id) => match self.applied[id] {
                Applied::Option(inner) => {
                    self.collect_enc_type(inner);
                    return;
                }
                Applied::Array(item) => self.collect_enc_type(item),
                Applied::Map(Type::String, val) => self.collect_enc_type(val),
                _ => return,
            },
            Type::Nominal(id) => match &self.decl(id).shape {
                Shape::Record(fields) => {
                    for (_, fty) in fields {
                        self.collect_enc_type(*fty);
                    }
                }
                Shape::Enum(variants) => {
                    for (_, fields) in variants {
                        for (_, fty) in fields {
                            self.collect_enc_type(*fty);
                        }
                    }
                }
            },
            _ => return,
        }
        self.enc_fn_order.push(ty);
    }

    fn collect_dec_type(&mut self, ty: Type) {
        if self.dec_fn_order.contains(&ty) {
            return;
        }
        match ty {
            Type::Applied(id) => match self.applied[id] {
                Applied::Option(inner) => {
                    self.collect_dec_type(inner);
                }
                Applied::Array(item) => self.collect_dec_type(item),
                Applied::Map(Type::String, val) => self.collect_dec_type(val),
                _ => {}
            },
            Type::Nominal(id) => match &self.decl(id).shape {
                Shape::Record(fields) => {
                    for (_, fty) in fields {
                        self.collect_dec_type(*fty);
                    }
                }
                Shape::Enum(variants) => {
                    for (_, fields) in variants {
                        for (_, fty) in fields {
                            self.collect_dec_type(*fty);
                        }
                    }
                }
            },
            _ => {}
        }
        self.dec_fn_order.push(ty);
    }

    fn emit_enc_value(
        &self,
        out: &mut String,
        indent: &str,
        ty: Type,
        val: &str,
        prefix: Option<&str>,
    ) {
        match ty {
            Type::Bool => {
                if let Some(pre) = prefix {
                    writeln!(out, "{indent}out[n + 1] = {}", luau_str(pre)).unwrap();
                    writeln!(out, "{indent}out[n + 2] = if {val} then \"true\" else \"false\"").unwrap();
                    writeln!(out, "{indent}n += 2").unwrap();
                } else {
                    writeln!(out, "{indent}n += 1; out[n] = if {val} then \"true\" else \"false\"").unwrap();
                }
            }
            Type::Int | Type::U32 | Type::I32 => {
                if let Some(pre) = prefix {
                    writeln!(out, "{indent}out[n + 1] = {}", luau_str(pre)).unwrap();
                    writeln!(out, "{indent}out[n + 2] = _j_ints[{val}] or _j_int_str({val})").unwrap();
                    writeln!(out, "{indent}n += 2").unwrap();
                } else {
                    writeln!(out, "{indent}n += 1; out[n] = _j_ints[{val}] or _j_int_str({val})").unwrap();
                }
            }
            Type::Number | Type::Refined(_) => {
                if let Some(pre) = prefix {
                    writeln!(out, "{indent}out[n + 1] = {}", luau_str(pre)).unwrap();
                    writeln!(out, "{indent}out[n + 2] = if {val} == 0 then \"0\" else string.format(\"%.17g\", {val})").unwrap();
                    writeln!(out, "{indent}n += 2").unwrap();
                } else {
                    writeln!(out, "{indent}n += 1; out[n] = if {val} == 0 then \"0\" else string.format(\"%.17g\", {val})").unwrap();
                }
            }
            Type::String => {
                writeln!(out, "{indent}if _j_plain({val}) then").unwrap();
                if let Some(pre) = prefix {
                    let mut pre_q = String::from(pre);
                    pre_q.push('"');
                    writeln!(out, "{indent}  out[n + 1] = {}", luau_str(&pre_q)).unwrap();
                    writeln!(out, "{indent}  out[n + 2] = {val}").unwrap();
                    writeln!(out, "{indent}  out[n + 3] = '\"'").unwrap();
                    writeln!(out, "{indent}  n += 3").unwrap();
                    writeln!(out, "{indent}else").unwrap();
                    writeln!(out, "{indent}  out[n + 1] = {}", luau_str(pre)).unwrap();
                    writeln!(out, "{indent}  out[n + 2] = _j_esc({val})").unwrap();
                    writeln!(out, "{indent}  n += 2").unwrap();
                    writeln!(out, "{indent}end").unwrap();
                } else {
                    writeln!(out, "{indent}  out[n + 1] = '\"'").unwrap();
                    writeln!(out, "{indent}  out[n + 2] = {val}").unwrap();
                    writeln!(out, "{indent}  out[n + 3] = '\"'").unwrap();
                    writeln!(out, "{indent}  n += 3").unwrap();
                    writeln!(out, "{indent}else").unwrap();
                    writeln!(out, "{indent}  n += 1; out[n] = _j_esc({val})").unwrap();
                    writeln!(out, "{indent}end").unwrap();
                }
            }
            Type::Applied(id) => match self.applied[id] {
                Applied::Option(inner) => {
                    writeln!(out, "{indent}if {val} == nil then").unwrap();
                    if let Some(pre) = prefix {
                        let mut pre_n = String::from(pre);
                        pre_n.push_str("null");
                        writeln!(out, "{indent}  n += 1; out[n] = {}", luau_str(&pre_n)).unwrap();
                    } else {
                        writeln!(out, "{indent}  n += 1; out[n] = \"null\"").unwrap();
                    }
                    writeln!(out, "{indent}else").unwrap();
                    self.emit_enc_value(out, &format!("{indent}  "), inner, val, prefix);
                    writeln!(out, "{indent}end").unwrap();
                }
                Applied::Array(_) | Applied::Map(..) => {
                    if let Some(pre) = prefix {
                        writeln!(out, "{indent}n += 1; out[n] = {}", luau_str(pre)).unwrap();
                    }
                    let fid = self.enc_id(ty);
                    writeln!(out, "{indent}n = _je.f{fid}({val}, out, n)").unwrap();
                }
                _ => unreachable!("validated JSON applied type"),
            },
            Type::Nominal(_) => {
                if let Some(pre) = prefix {
                    writeln!(out, "{indent}n += 1; out[n] = {}", luau_str(pre)).unwrap();
                }
                let fid = self.enc_id(ty);
                writeln!(out, "{indent}n = _je.f{fid}({val}, out, n)").unwrap();
            }
            _ => unreachable!("validated JSON type"),
        }
    }

    fn emit_enc_fn(&self, out: &mut String, ty: Type, fid: usize) {
        writeln!(
            out,
            "function _je.f{fid}(val: any, out: {{string}}, n: number): number"
        )
        .unwrap();
        match ty {
            Type::Applied(id) => match self.applied[id] {
                Applied::Array(item) => {
                    let item_is_opt =
                        matches!(Applied::of(item, self.applied), Some(Applied::Option(_)));
                    writeln!(out, "  local len = #val").unwrap();
                    writeln!(out, "  if len == 0 then n += 1; out[n] = \"[]\"; return n end").unwrap();
                    let sub_hoist = match item {
                        Type::Nominal(_) => Some(self.enc_id(item)),
                        Type::Applied(aid) if matches!(self.applied[aid], Applied::Array(_) | Applied::Map(..)) => {
                            Some(self.enc_id(item))
                        }
                        _ => None,
                    };
                    if let Some(sfid) = sub_hoist {
                        writeln!(out, "  local _sub = _je.f{sfid}").unwrap();
                    }
                    writeln!(out, "  n += 1; out[n] = \"[\"").unwrap();
                    writeln!(out, "  for _i = 1, len do").unwrap();
                    writeln!(out, "    local _v = val[_i]").unwrap();
                    if item_is_opt && self.has_present_none {
                        writeln!(out, "    if _v == present_none then _v = nil end").unwrap();
                    }
                    if item == Type::String {
                        writeln!(out, "    if _j_plain(_v) then").unwrap();
                        writeln!(out, "      out[n + 1] = if _i == 1 then '\"' else ',\"'").unwrap();
                        writeln!(out, "      out[n + 2] = _v").unwrap();
                        writeln!(out, "      out[n + 3] = '\"'").unwrap();
                        writeln!(out, "      n += 3").unwrap();
                        writeln!(out, "    else").unwrap();
                        writeln!(out, "      n += 1; out[n] = if _i == 1 then _j_esc(_v) else (',' .. _j_esc(_v))").unwrap();
                        writeln!(out, "    end").unwrap();
                    } else if sub_hoist.is_some() {
                        writeln!(out, "    if _i > 1 then n += 1; out[n] = \",\" end").unwrap();
                        writeln!(out, "    n = _sub(_v, out, n)").unwrap();
                    } else {
                        writeln!(out, "    if _i > 1 then n += 1; out[n] = \",\" end").unwrap();
                        self.emit_enc_value(out, "    ", item, "_v", None);
                    }
                    writeln!(out, "  end").unwrap();
                    writeln!(out, "  n += 1; out[n] = \"]\"").unwrap();
                }
                Applied::Map(Type::String, val_ty) => {
                    let val_is_opt =
                        matches!(Applied::of(val_ty, self.applied), Some(Applied::Option(_)));
                    let sub_hoist = match val_ty {
                        Type::Nominal(_) => Some(self.enc_id(val_ty)),
                        Type::Applied(aid) if matches!(self.applied[aid], Applied::Array(_) | Applied::Map(..)) => {
                            Some(self.enc_id(val_ty))
                        }
                        _ => None,
                    };
                    writeln!(out, "  local keys: {{string}} = table.create(map_sizes[val] or 8)").unwrap();
                    writeln!(out, "  local kc = 0").unwrap();
                    writeln!(out, "  for _k in val do kc += 1; keys[kc] = _k end").unwrap();
                    writeln!(out, "  if kc == 0 then n += 1; out[n] = \"{{}}\"; return n end").unwrap();
                    writeln!(out, "  table.sort(keys)").unwrap();
                    if let Some(sfid) = sub_hoist {
                        writeln!(out, "  local _sub = _je.f{sfid}").unwrap();
                    }
                    writeln!(out, "  n += 1; out[n] = \"{{\"").unwrap();
                    writeln!(out, "  for _i = 1, kc do").unwrap();
                    writeln!(out, "    local _k = keys[_i]").unwrap();
                    writeln!(out, "    if _j_plain(_k) then").unwrap();
                    writeln!(out, "      out[n + 1] = if _i == 1 then '\"' else ',\"'").unwrap();
                    writeln!(out, "      out[n + 2] = _k").unwrap();
                    writeln!(out, "      out[n + 3] = '\":'").unwrap();
                    writeln!(out, "      n += 3").unwrap();
                    writeln!(out, "    else").unwrap();
                    writeln!(out, "      n += 1; out[n] = if _i == 1 then (_j_esc(_k) .. ':') else (',' .. _j_esc(_k) .. ':')").unwrap();
                    writeln!(out, "    end").unwrap();
                    writeln!(out, "    local _v = val[_k]").unwrap();
                    if val_is_opt && self.has_present_none {
                        writeln!(out, "    if _v == present_none then _v = nil end").unwrap();
                    }
                    if sub_hoist.is_some() {
                        writeln!(out, "    n = _sub(_v, out, n)").unwrap();
                    } else {
                        self.emit_enc_value(out, "    ", val_ty, "_v", None);
                    }
                    writeln!(out, "  end").unwrap();
                    writeln!(out, "  n += 1; out[n] = \"}}\"").unwrap();
                }
                _ => unreachable!(),
            },
            Type::Nominal(id) => match &self.decl(id).shape {
                Shape::Record(fields) => {
                    if fields.is_empty() {
                        writeln!(out, "  n += 1; out[n] = \"{{}}\"").unwrap();
                    } else {
                        writeln!(out, "  local _f: any").unwrap();
                        for (i, (fname, fty)) in fields.iter().enumerate() {
                            let mut pre = String::new();
                            pre.push(if i == 0 { '{' } else { ',' });
                            pre.push_str(&json_key_str(&fname.text));
                            pre.push(':');
                            writeln!(out, "  _f = val.f_{}", fname.text).unwrap();
                            self.emit_enc_value(out, "  ", *fty, "_f", Some(&pre));
                        }
                        writeln!(out, "  n += 1; out[n] = \"}}\"").unwrap();
                    }
                }
                Shape::Enum(variants) => {
                    writeln!(out, "  local tag = val.tag").unwrap();
                    for (vi, (vname, vfields)) in variants.iter().enumerate() {
                        let kw = if vi == 0 { "if" } else { "elseif" };
                        writeln!(out, "  {kw} tag == {} then", luau_str(&vname.text)).unwrap();
                        if vfields.is_empty() {
                            let lit = format!("{{\"tag\":{}}}", json_key_str(&vname.text));
                            writeln!(out, "    n += 1; out[n] = {}", luau_str(&lit)).unwrap();
                        } else {
                            writeln!(out, "    local _f: any").unwrap();
                            for (fi, (fname, fty)) in vfields.iter().enumerate() {
                                let mut pre = String::new();
                                if fi == 0 {
                                    write!(
                                        pre,
                                        "{{\"tag\":{},\"fields\":{{",
                                        json_key_str(&vname.text)
                                    )
                                    .unwrap();
                                } else {
                                    pre.push(',');
                                }
                                pre.push_str(&json_key_str(&fname.text));
                                pre.push(':');
                                writeln!(out, "    _f = val.p_{fi}").unwrap();
                                self.emit_enc_value(out, "    ", *fty, "_f", Some(&pre));
                            }
                            writeln!(out, "    n += 1; out[n] = \"}}}}\"").unwrap();
                        }
                    }
                    if !variants.is_empty() {
                        writeln!(out, "  end").unwrap();
                    }
                }
            },
            _ => unreachable!(),
        }
        writeln!(out, "  return n\nend").unwrap();
    }

    fn emit_fast_int_parse(
        &self,
        out: &mut String,
        indent: &str,
        ty: Type,
        dst: &str,
        next_delim: u8,
    ) {
        let range_check = match ty {
            Type::Int => "",
            Type::U32 => " and _v >= 0 and _v <= 4294967295",
            Type::I32 => " and _v >= -2147483648 and _v <= 2147483647",
            _ => unreachable!(),
        };
        writeln!(out, "{indent}if _p < len then").unwrap();
        writeln!(out, "{indent}  local _b = buffer.readu8(buf, _p)").unwrap();
        writeln!(out, "{indent}  local _neg = false").unwrap();
        writeln!(out, "{indent}  if _b == 45 then _neg = true; _p += 1; if _p < len then _b = buffer.readu8(buf, _p) else _ok = false end end").unwrap();
        writeln!(out, "{indent}  if _ok then").unwrap();
        writeln!(out, "{indent}    if _b == 48 then").unwrap();
        writeln!(out, "{indent}      _p += 1").unwrap();
        writeln!(out, "{indent}      if _p < len and buffer.readu8(buf, _p) == {next_delim} then {dst} = 0 else _ok = false end").unwrap();
        writeln!(out, "{indent}    elseif _b >= 49 and _b <= 57 then").unwrap();
        writeln!(out, "{indent}      local _acc = _b - 48; local _digs = 1; _p += 1").unwrap();
        writeln!(out, "{indent}      while _p < len do").unwrap();
        writeln!(out, "{indent}        local _c = buffer.readu8(buf, _p)").unwrap();
        writeln!(out, "{indent}        if _c >= 48 and _c <= 57 then _acc = _acc * 10 + (_c - 48); _digs += 1; _p += 1 else break end").unwrap();
        writeln!(out, "{indent}      end").unwrap();
        writeln!(out, "{indent}      if _digs <= 15 and _p < len and buffer.readu8(buf, _p) == {next_delim} then").unwrap();
        writeln!(out, "{indent}        local _v = if _neg then -_acc else _acc").unwrap();
        if range_check.is_empty() {
            writeln!(out, "{indent}        {dst} = _v").unwrap();
        } else {
            writeln!(out, "{indent}        if true{range_check} then {dst} = _v else _ok = false end").unwrap();
        }
        writeln!(out, "{indent}      else _ok = false end").unwrap();
        writeln!(out, "{indent}    else _ok = false end").unwrap();
        writeln!(out, "{indent}  end").unwrap();
        writeln!(out, "{indent}else _ok = false end").unwrap();
    }

    fn emit_fast_field_parse(
        &self,
        out: &mut String,
        indent: &str,
        ty: Type,
        dst: &str,
        next_delim: u8,
        child_depth: &str,
    ) {
        match ty {
            Type::String => {
                writeln!(out, "{indent}if _p < len and buffer.readu8(buf, _p) == 34 then").unwrap();
                writeln!(out, "{indent}  local _s = _p + 1; local _okS = false").unwrap();
                writeln!(out, "{indent}  while _s < len do local _ch = buffer.readu8(buf, _s); if _ch == 34 then _okS = true; break elseif _ch < 32 or _ch == 92 then break end; _s += 1 end").unwrap();
                writeln!(out, "{indent}  if _okS then {dst} = string.sub(src, _p + 2, _s); _p = _s + 1 else _ok = false end").unwrap();
                writeln!(out, "{indent}else _ok = false end").unwrap();
            }
            Type::Int | Type::U32 | Type::I32 => {
                self.emit_fast_int_parse(out, indent, ty, dst, next_delim);
            }
            Type::Bool => {
                writeln!(out, "{indent}if _p + 4 <= len and buffer.readu32(buf, _p) == 1702195828 then").unwrap();
                writeln!(out, "{indent}  {dst} = true; _p += 4").unwrap();
                writeln!(out, "{indent}elseif _p + 5 <= len and buffer.readu32(buf, _p) == 1936482662 and buffer.readu8(buf, _p + 4) == 101 then").unwrap();
                writeln!(out, "{indent}  {dst} = false; _p += 5").unwrap();
                writeln!(out, "{indent}else _ok = false end").unwrap();
            }
            Type::Applied(id) => match self.applied[id] {
                Applied::Option(inner) => {
                    writeln!(out, "{indent}if _p + 4 <= len and buffer.readu32(buf, _p) == 1819047278 then").unwrap();
                    writeln!(out, "{indent}  {dst} = nil; _p += 4").unwrap();
                    writeln!(out, "{indent}else").unwrap();
                    self.emit_fast_field_parse(out, &format!("{indent}  "), inner, dst, next_delim, child_depth);
                    writeln!(out, "{indent}end").unwrap();
                }
                _ => {
                    let sub = self.dec_id(ty);
                    writeln!(out, "{indent}local _fv_ok, _fv, _np = _jd.f{sub}(src, buf, len, _p, {child_depth})").unwrap();
                    writeln!(out, "{indent}if _fv_ok then {dst} = _fv; _p = _np else return false, nil, pos end").unwrap();
                }
            },
            _ => {
                let sub = self.dec_id(ty);
                writeln!(out, "{indent}local _fv_ok, _fv, _np = _jd.f{sub}(src, buf, len, _p, {child_depth})").unwrap();
                writeln!(out, "{indent}if _fv_ok then {dst} = _fv; _p = _np else return false, nil, pos end").unwrap();
            }
        }
    }

    fn emit_dec_fn(&self, out: &mut String, ty: Type, fid: usize) {
        writeln!(
            out,
            "function _jd.f{fid}(src: string, buf: buffer, len: number, pos: number, depth: number): (boolean, any, number)"
        )
        .unwrap();
        writeln!(out, "  if depth > 64 then return false, nil, pos end").unwrap();
        writeln!(out, "  if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end").unwrap();
        writeln!(out, "  if pos >= len then return false, nil, pos end").unwrap();
        match ty {
            Type::Bool => {
                writeln!(out, "  if pos + 4 <= len and buffer.readu32(buf, pos) == 1702195828 then return true, true, pos + 4 end").unwrap();
                writeln!(out, "  if pos + 5 <= len and buffer.readu32(buf, pos) == 1936482662 and buffer.readu8(buf, pos + 4) == 101 then return true, false, pos + 5 end").unwrap();
                writeln!(out, "  return false, nil, pos").unwrap();
            }
            Type::Int | Type::U32 | Type::I32 | Type::Number | Type::Refined(_) => {
                writeln!(out, "  local ok, n, np = _j_parse_num(src, buf, len, pos)").unwrap();
                writeln!(out, "  if not ok then return false, nil, pos end").unwrap();
                match ty {
                    Type::Int => {
                        writeln!(out, "  if n % 1 ~= 0 or math.abs(n) > 9007199254740991 then return false, nil, pos end").unwrap();
                    }
                    Type::U32 => {
                        writeln!(out, "  if n % 1 ~= 0 or n < 0 or n > 4294967295 then return false, nil, pos end").unwrap();
                    }
                    Type::I32 => {
                        writeln!(out, "  if n % 1 ~= 0 or n < -2147483648 or n > 2147483647 then return false, nil, pos end").unwrap();
                    }
                    Type::Refined(bounds) => {
                        writeln!(out, "  if n < {:?} or n > {:?} then return false, nil, pos end", bounds.lower(), bounds.upper()).unwrap();
                    }
                    Type::Number => {}
                    _ => unreachable!(),
                }
                writeln!(out, "  return true, if n == 0 then 0 else n, np").unwrap();
            }
            Type::String => {
                writeln!(out, "  if buffer.readu8(buf, pos) ~= 34 then return false, nil, pos end").unwrap();
                writeln!(out, "  local _s = pos + 1").unwrap();
                writeln!(out, "  while _s < len do local _ch = buffer.readu8(buf, _s); if _ch == 34 then return true, string.sub(src, pos + 2, _s), _s + 1 elseif _ch < 32 or _ch == 92 then break end; _s += 1 end").unwrap();
                writeln!(out, "  return _j_parse_str(src, buf, len, pos)").unwrap();
            }
            Type::Applied(id) => match self.applied[id] {
                Applied::Option(inner) => {
                    let sub = self.dec_id(inner);
                    writeln!(out, "  if pos + 4 <= len and buffer.readu32(buf, pos) == 1819047278 then return true, nil, pos + 4 end").unwrap();
                    writeln!(out, "  return _jd.f{sub}(src, buf, len, pos, depth)").unwrap();
                }
                Applied::Array(item) => {
                    let item_is_opt =
                        matches!(Applied::of(item, self.applied), Some(Applied::Option(_)));
                    let sub = self.dec_id(item);
                    writeln!(out, "  if buffer.readu8(buf, pos) ~= 91 then return false, nil, pos end").unwrap();
                    writeln!(out, "  pos += 1").unwrap();
                    writeln!(out, "  if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end").unwrap();
                    writeln!(out, "  local arr: {{any}} = {{}}").unwrap();
                    writeln!(out, "  if pos < len and buffer.readu8(buf, pos) == 93 then return true, table.freeze(arr), pos + 1 end").unwrap();
                    if item != Type::String {
                        writeln!(out, "  local _sub = _jd.f{sub}").unwrap();
                    }
                    writeln!(out, "  local idx = 0").unwrap();
                    writeln!(out, "  while true do").unwrap();
                    if item == Type::String {
                        writeln!(out, "    if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end").unwrap();
                        writeln!(out, "    if pos >= len or buffer.readu8(buf, pos) ~= 34 or depth + 1 > 64 then return false, nil, pos end").unwrap();
                        writeln!(out, "    local _s = pos + 1; local _okS = false").unwrap();
                        writeln!(out, "    while _s < len do local _ch = buffer.readu8(buf, _s); if _ch == 34 then _okS = true; break elseif _ch < 32 or _ch == 92 then break end; _s += 1 end").unwrap();
                        writeln!(out, "    local v: any").unwrap();
                        writeln!(out, "    if _okS then").unwrap();
                        writeln!(out, "      v = string.sub(src, pos + 2, _s); pos = _s + 1").unwrap();
                        writeln!(out, "    else").unwrap();
                        writeln!(out, "      local okS, sVal, np = _j_parse_str(src, buf, len, pos)").unwrap();
                        writeln!(out, "      if not okS then return false, nil, pos end").unwrap();
                        writeln!(out, "      v = sVal; pos = np").unwrap();
                        writeln!(out, "    end").unwrap();
                    } else {
                        writeln!(out, "    local okV, v, np = _sub(src, buf, len, pos, depth + 1)").unwrap();
                        writeln!(out, "    if not okV then return false, nil, pos end").unwrap();
                        writeln!(out, "    pos = np").unwrap();
                    }
                    writeln!(out, "    idx += 1").unwrap();
                    if item_is_opt && self.has_present_none {
                        writeln!(out, "    arr[idx] = if v == nil then present_none else v").unwrap();
                    } else {
                        writeln!(out, "    arr[idx] = v").unwrap();
                    }
                    writeln!(out, "    if pos < len then").unwrap();
                    writeln!(out, "      local sep = buffer.readu8(buf, pos)").unwrap();
                    writeln!(out, "      if sep == 44 then pos += 1").unwrap();
                    writeln!(out, "      elseif sep == 93 then return true, table.freeze(arr), pos + 1").unwrap();
                    writeln!(out, "      else").unwrap();
                    writeln!(out, "        pos = _j_skip_ws(buf, len, pos)").unwrap();
                    writeln!(out, "        if pos >= len then return false, nil, pos end").unwrap();
                    writeln!(out, "        sep = buffer.readu8(buf, pos)").unwrap();
                    writeln!(out, "        if sep == 44 then pos += 1 elseif sep == 93 then return true, table.freeze(arr), pos + 1 else return false, nil, pos end").unwrap();
                    writeln!(out, "      end").unwrap();
                    writeln!(out, "    else return false, nil, pos end").unwrap();
                    writeln!(out, "  end").unwrap();
                }
                Applied::Map(Type::String, val_ty) => {
                    let val_is_opt =
                        matches!(Applied::of(val_ty, self.applied), Some(Applied::Option(_)));
                    let sub = self.dec_id(val_ty);
                    let tag = id + 1;
                    writeln!(out, "  if buffer.readu8(buf, pos) ~= 123 then return false, nil, pos end").unwrap();
                    writeln!(out, "  pos += 1").unwrap();
                    writeln!(out, "  if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end").unwrap();
                    writeln!(out, "  local m: {{[string]: any}} = {{}}").unwrap();
                    writeln!(out, "  local count = 0").unwrap();
                    writeln!(out, "  if pos < len and buffer.readu8(buf, pos) == 125 then map_sizes[m] = 0; return true, seal(-{tag}, m), pos + 1 end").unwrap();
                    writeln!(out, "  local _sub = _jd.f{sub}").unwrap();
                    writeln!(out, "  while true do").unwrap();
                    writeln!(out, "    if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end").unwrap();
                    writeln!(out, "    if pos >= len or buffer.readu8(buf, pos) ~= 34 then return false, nil, pos end").unwrap();
                    writeln!(out, "    local key: string").unwrap();
                    writeln!(out, "    local _s = pos + 1; local _okK = false").unwrap();
                    writeln!(out, "    while _s < len do local _ch = buffer.readu8(buf, _s); if _ch == 34 then _okK = true; break elseif _ch < 32 or _ch == 92 then break end; _s += 1 end").unwrap();
                    writeln!(out, "    if _okK then").unwrap();
                    writeln!(out, "      key = string.sub(src, pos + 2, _s); pos = _s + 1").unwrap();
                    writeln!(out, "    else").unwrap();
                    writeln!(out, "      local okK, kVal, np = _j_parse_str(src, buf, len, pos)").unwrap();
                    writeln!(out, "      if not okK then return false, nil, pos end").unwrap();
                    writeln!(out, "      key = kVal; pos = np").unwrap();
                    writeln!(out, "    end").unwrap();
                    writeln!(out, "    if pos < len and buffer.readu8(buf, pos) == 58 then pos += 1 else pos = _j_skip_ws(buf, len, pos); if pos >= len or buffer.readu8(buf, pos) ~= 58 then return false, nil, pos end; pos += 1 end").unwrap();
                    writeln!(out, "    local okV, v, np = _sub(src, buf, len, pos, depth + 1)").unwrap();
                    writeln!(out, "    if not okV then return false, nil, pos end").unwrap();
                    writeln!(out, "    pos = np").unwrap();
                    writeln!(out, "    if m[key] == nil then count += 1 end").unwrap();
                    if val_is_opt && self.has_present_none {
                        writeln!(out, "    m[key] = if v == nil then present_none else v").unwrap();
                    } else {
                        writeln!(out, "    m[key] = v").unwrap();
                    }
                    writeln!(out, "    if pos < len then").unwrap();
                    writeln!(out, "      local sep = buffer.readu8(buf, pos)").unwrap();
                    writeln!(out, "      if sep == 44 then pos += 1").unwrap();
                    writeln!(out, "      elseif sep == 125 then map_sizes[m] = count; return true, seal(-{tag}, m), pos + 1").unwrap();
                    writeln!(out, "      else").unwrap();
                    writeln!(out, "        pos = _j_skip_ws(buf, len, pos)").unwrap();
                    writeln!(out, "        if pos >= len then return false, nil, pos end").unwrap();
                    writeln!(out, "        sep = buffer.readu8(buf, pos)").unwrap();
                    writeln!(out, "        if sep == 44 then pos += 1 elseif sep == 125 then map_sizes[m] = count; return true, seal(-{tag}, m), pos + 1 else return false, nil, pos end").unwrap();
                    writeln!(out, "      end").unwrap();
                    writeln!(out, "    else return false, nil, pos end").unwrap();
                    writeln!(out, "  end").unwrap();
                }
                _ => unreachable!(),
            },
            Type::Nominal(id) => match &self.decl(id).shape {
                Shape::Record(fields) => {
                    let wrap_rec = |tbl: &str| {
                        if self.needs_seal_nominal(id) {
                            format!("seal({id}, {tbl})")
                        } else {
                            format!("table.freeze({tbl})")
                        }
                    };
                    writeln!(out, "  if buffer.readu8(buf, pos) ~= 123 then return false, nil, pos end").unwrap();
                    // Speculative canonical-order fast path (zero key allocations, zero hash lookups!).
                    if !fields.is_empty() && fields.len() <= 24 {
                        writeln!(out, "  if depth < 64 then").unwrap();
                        writeln!(out, "    local _p = pos + 1").unwrap();
                        writeln!(out, "    local _ok = true").unwrap();
                        for i in 0..fields.len() {
                            writeln!(out, "    local _f{i}: any = nil").unwrap();
                        }
                        for (i, (fname, fty)) in fields.iter().enumerate() {
                            let mut pre = String::new();
                            if i > 0 {
                                pre.push(',');
                            }
                            pre.push_str(&json_key_str(&fname.text));
                            pre.push(':');
                            let bytes = pre.as_bytes();
                            let cond = emit_buf_match(bytes, "_p");
                            let next_delim = if i + 1 < fields.len() { 44u8 } else { 125u8 };
                            if i == 0 {
                                writeln!(out, "    if {cond} then").unwrap();
                            } else {
                                writeln!(out, "    if _ok and {cond} then").unwrap();
                            }
                            writeln!(out, "      _p += {}", bytes.len()).unwrap();
                            self.emit_fast_field_parse(out, "      ", *fty, &format!("_f{i}"), next_delim, "depth + 1");
                            writeln!(out, "    else _ok = false end").unwrap();
                        }
                        let ctor_fields: Vec<String> = fields
                            .iter()
                            .enumerate()
                            .map(|(i, (fname, _))| format!("f_{} = _f{i}", fname.text))
                            .collect();
                        let ctor = format!("{{{}}}", ctor_fields.join(", "));
                        writeln!(
                            out,
                            "    if _ok and _p < len and buffer.readu8(buf, _p) == 125 then return true, {}, _p + 1 end",
                            wrap_rec(&ctor)
                        )
                        .unwrap();
                        writeln!(out, "  end").unwrap();
                    }
                    // General AOT key-order loop (handles whitespace, reordered keys, extra unknown fields, null).
                    // Wide records (>24 fields) store decoded fields in a single table to stay well under
                    // Luau's 200-local limit.
                    let use_tbl = fields.len() > 24;
                    let g_ref = |i: usize| {
                        if use_tbl {
                            format!("_g[{}]", i + 1)
                        } else {
                            format!("_g{i}")
                        }
                    };
                    writeln!(out, "  pos += 1").unwrap();
                    writeln!(out, "  if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end").unwrap();
                    if use_tbl {
                        writeln!(out, "  local _g: {{[number]: any}} = {{}}").unwrap();
                    } else {
                        for i in 0..fields.len() {
                            writeln!(out, "  local _g{i}: any = nil").unwrap();
                        }
                    }
                    writeln!(out, "  if pos < len and buffer.readu8(buf, pos) == 125 then").unwrap();
                    writeln!(out, "    pos += 1").unwrap();
                    writeln!(out, "  else").unwrap();
                    writeln!(out, "    while true do").unwrap();
                    writeln!(out, "      if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end").unwrap();
                    writeln!(out, "      if pos >= len or buffer.readu8(buf, pos) ~= 34 then return false, nil, pos end").unwrap();
                    writeln!(out, "      local key: string").unwrap();
                    writeln!(out, "      local _q = string.find(src, '[%z\\1-\\31\"\\\\]', pos + 2)").unwrap();
                    writeln!(out, "      if _q ~= nil and buffer.readu8(buf, _q - 1) == 34 then").unwrap();
                    writeln!(out, "        key = string.sub(src, pos + 2, _q - 1); pos = _q").unwrap();
                    writeln!(out, "      else").unwrap();
                    writeln!(out, "        local okK, kVal, np = _j_parse_str(src, buf, len, pos)").unwrap();
                    writeln!(out, "        if not okK then return false, nil, pos end").unwrap();
                    writeln!(out, "        key = kVal; pos = np").unwrap();
                    writeln!(out, "      end").unwrap();
                    writeln!(out, "      if pos < len and buffer.readu8(buf, pos) == 58 then pos += 1 else pos = _j_skip_ws(buf, len, pos); if pos >= len or buffer.readu8(buf, pos) ~= 58 then return false, nil, pos end; pos += 1 end").unwrap();
                    for (i, (fname, fty)) in fields.iter().enumerate() {
                        let kw = if i == 0 { "if" } else { "elseif" };
                        let sub = self.dec_id(*fty);
                        let slot = g_ref(i);
                        writeln!(out, "      {kw} key == {} then", luau_str(&fname.text)).unwrap();
                        writeln!(out, "        if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end").unwrap();
                        writeln!(out, "        if pos + 4 <= len and buffer.readu32(buf, pos) == 1819047278 then").unwrap();
                        writeln!(out, "          if depth + 1 > 64 then return false, nil, pos end").unwrap();
                        writeln!(out, "          pos += 4; {slot} = nil").unwrap();
                        writeln!(out, "        else").unwrap();
                        writeln!(out, "          local okV, v, np = _jd.f{sub}(src, buf, len, pos, depth + 1)").unwrap();
                        writeln!(out, "          if not okV then return false, nil, pos end").unwrap();
                        writeln!(out, "          {slot} = v; pos = np").unwrap();
                        writeln!(out, "        end").unwrap();
                    }
                    if fields.is_empty() {
                        writeln!(out, "      local okS, np = _j_skip_val(src, buf, len, pos, depth + 1)").unwrap();
                        writeln!(out, "      if not okS then return false, nil, pos end").unwrap();
                        writeln!(out, "      pos = np").unwrap();
                    } else {
                        writeln!(out, "      else").unwrap();
                        writeln!(out, "        local okS, np = _j_skip_val(src, buf, len, pos, depth + 1)").unwrap();
                        writeln!(out, "        if not okS then return false, nil, pos end").unwrap();
                        writeln!(out, "        pos = np").unwrap();
                        writeln!(out, "      end").unwrap();
                    }
                    writeln!(out, "      if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end").unwrap();
                    writeln!(out, "      if pos >= len then return false, nil, pos end").unwrap();
                    writeln!(out, "      local sep = buffer.readu8(buf, pos)").unwrap();
                    writeln!(out, "      if sep == 125 then pos += 1; break elseif sep == 44 then pos += 1 else return false, nil, pos end").unwrap();
                    writeln!(out, "    end").unwrap();
                    writeln!(out, "  end").unwrap();
                    for (i, (_, fty)) in fields.iter().enumerate() {
                        let is_opt =
                            matches!(Applied::of(*fty, self.applied), Some(Applied::Option(_)));
                        if !is_opt {
                            writeln!(out, "  if {} == nil then return false, nil, pos end", g_ref(i)).unwrap();
                        }
                    }
                    let ctor_fields: Vec<String> = fields
                        .iter()
                        .enumerate()
                        .map(|(i, (fname, _))| format!("f_{} = {}", fname.text, g_ref(i)))
                        .collect();
                    let ctor = format!("{{{}}}", ctor_fields.join(", "));
                    writeln!(out, "  return true, {}, pos", wrap_rec(&ctor)).unwrap();
                }
                Shape::Enum(variants) => {
                    // Fast canonical-order match for `{"tag":"V"}` and `{"tag":"V","fields":{...}}`;
                    // any reordered / non-canonical enum falls back cleanly to `json_codec.decode`.
                    let wrap_enum = |tbl: &str| {
                        if self.needs_seal_nominal(id) {
                            format!("seal({id}, {tbl})")
                        } else {
                            format!("table.freeze({tbl})")
                        }
                    };
                    writeln!(out, "  if depth >= 64 or buffer.readu8(buf, pos) ~= 123 then return false, nil, pos end").unwrap();
                    writeln!(out, "  local _p = pos + 1").unwrap();
                    let tag_key = b"\"tag\":";
                    let tag_cond = emit_buf_match(tag_key, "_p");
                    writeln!(out, "  if not ({tag_cond}) then return false, nil, pos end").unwrap();
                    writeln!(out, "  _p += {}", tag_key.len()).unwrap();
                    writeln!(out, "  if _p >= len or buffer.readu8(buf, _p) ~= 34 then return false, nil, pos end").unwrap();
                    writeln!(out, "  local _tq = string.find(src, '[%z\\1-\\31\"\\\\]', _p + 2)").unwrap();
                    writeln!(out, "  if _tq == nil or buffer.readu8(buf, _tq - 1) ~= 34 then return false, nil, pos end").unwrap();
                    writeln!(out, "  local tag = string.sub(src, _p + 2, _tq - 1)").unwrap();
                    writeln!(out, "  _p = _tq").unwrap();
                    for (vi, (vname, vfields)) in variants.iter().enumerate() {
                        let kw = if vi == 0 { "if" } else { "elseif" };
                        writeln!(out, "  {kw} tag == {} then", luau_str(&vname.text)).unwrap();
                        if vfields.is_empty() {
                            let lit = format!("{{tag = {}}}", luau_str(&vname.text));
                            writeln!(
                                out,
                                "    if _p < len and buffer.readu8(buf, _p) == 125 then return true, {}, _p + 1 end",
                                wrap_enum(&lit)
                            )
                            .unwrap();
                        } else if depth_safe_enum_fields(vfields.len()) {
                            let fields_hdr = b",\"fields\":{";
                            let fhdr_cond = emit_buf_match(fields_hdr, "_p");
                            writeln!(out, "    if depth + 1 < 64 and {fhdr_cond} then").unwrap();
                            writeln!(out, "      _p += {}", fields_hdr.len()).unwrap();
                            writeln!(out, "      local _ok = true").unwrap();
                            for fi in 0..vfields.len() {
                                writeln!(out, "      local _f{fi}: any = nil").unwrap();
                            }
                            for (fi, (fname, fty)) in vfields.iter().enumerate() {
                                let mut pre = String::new();
                                if fi > 0 {
                                    pre.push(',');
                                }
                                pre.push_str(&json_key_str(&fname.text));
                                pre.push(':');
                                let bytes = pre.as_bytes();
                                let cond = emit_buf_match(bytes, "_p");
                                let next_delim = if fi + 1 < vfields.len() { 44u8 } else { 125u8 };
                                if fi == 0 {
                                    writeln!(out, "      if {cond} then").unwrap();
                                } else {
                                    writeln!(out, "      if _ok and {cond} then").unwrap();
                                }
                                writeln!(out, "        _p += {}", bytes.len()).unwrap();
                                self.emit_fast_field_parse(out, "        ", *fty, &format!("_f{fi}"), next_delim, "depth + 2");
                                writeln!(out, "      else _ok = false end").unwrap();
                            }
                            let mut ctor_fields = vec![format!("tag = {}", luau_str(&vname.text))];
                            for fi in 0..vfields.len() {
                                ctor_fields.push(format!("p_{fi} = _f{fi}"));
                            }
                            let ctor = format!("{{{}}}", ctor_fields.join(", "));
                            writeln!(
                                out,
                                "      if _ok and _p + 1 < len and buffer.readu8(buf, _p) == 125 and buffer.readu8(buf, _p + 1) == 125 then return true, {}, _p + 2 end",
                                wrap_enum(&ctor)
                            )
                            .unwrap();
                            writeln!(out, "    end").unwrap();
                        }
                    }
                    if !variants.is_empty() {
                        writeln!(out, "  end").unwrap();
                    }
                    writeln!(out, "  return false, nil, pos").unwrap();
                }
            },
            _ => unreachable!(),
        }
        writeln!(out, "end").unwrap();
    }
}

fn depth_safe_enum_fields(count: usize) -> bool {
    count > 0 && count <= 16
}

const AOT_ENCODE_RUNTIME: &str = r#"local _j_escapes: {[string]: string} = {
    ['"'] = '\\"', ['\\'] = '\\\\', ['\b'] = '\\b', ['\f'] = '\\f',
    ['\n'] = '\\n', ['\r'] = '\\r', ['\t'] = '\\t',
}
local function _j_esc_ch(ch: string): string
    return _j_escapes[ch] or string.format("\\u%04x", string.byte(ch))
end
local function _j_plain(s: string): boolean
    for i = 1, #s do
        local b = string.byte(s, i)
        if b < 32 or b == 34 or b == 92 then return false end
    end
    return true
end
local function _j_esc(s: string): string
    return '"' .. (string.gsub(s, '[%z\1-\31"\\]', _j_esc_ch)) .. '"'
end
local _j_ints: {[number]: string} = {}
for _i = 0, 255 do _j_ints[_i] = tostring(_i) end
local function _j_int_str(v: number): string
    if v >= -9999999999999 and v <= 9999999999999 then return tostring(v) end
    return string.format("%.0f", v)
end
"#;

const AOT_DECODE_RUNTIME: &str = r#"local function _j_skip_ws(buf: buffer, len: number, pos: number): number
    while pos < len do
        local b = buffer.readu8(buf, pos)
        if b == 32 or b == 9 or b == 10 or b == 13 then
            pos += 1
        else
            break
        end
    end
    return pos
end
local function _j_hex4(buf: buffer, len: number, pos: number): number?
    if pos + 4 > len then return nil end
    local v = 0
    for i = 0, 3 do
        local c = buffer.readu8(buf, pos + i)
        local d: number
        if c >= 48 and c <= 57 then d = c - 48
        elseif c >= 65 and c <= 70 then d = c - 55
        elseif c >= 97 and c <= 102 then d = c - 87
        else return nil end
        v = v * 16 + d
    end
    return v
end
local function _j_parse_str(src: string, buf: buffer, len: number, pos: number): (boolean, any, number)
    pos += 1
    local q = string.find(src, '[%z\1-\31"\\]', pos + 1)
    if q == nil then return false, nil, pos end
    if buffer.readu8(buf, q - 1) == 34 then
        return true, string.sub(src, pos + 1, q - 1), q
    end
    local out: {string} = {}
    if q - 1 > pos then table.insert(out, string.sub(src, pos + 1, q - 1)) end
    pos = q - 1
    while pos < len do
        local cb = buffer.readu8(buf, pos)
        if cb == 34 then
            return true, table.concat(out), pos + 1
        elseif cb == 92 then
            pos += 1
            if pos >= len then return false, nil, pos end
            local eb = buffer.readu8(buf, pos)
            pos += 1
            if eb == 34 then table.insert(out, '"')
            elseif eb == 92 then table.insert(out, '\\')
            elseif eb == 47 then table.insert(out, '/')
            elseif eb == 98 then table.insert(out, '\b')
            elseif eb == 102 then table.insert(out, '\f')
            elseif eb == 110 then table.insert(out, '\n')
            elseif eb == 114 then table.insert(out, '\r')
            elseif eb == 116 then table.insert(out, '\t')
            elseif eb == 117 then
                local code = _j_hex4(buf, len, pos)
                if code == nil then return false, nil, pos end
                pos += 4
                if code >= 0xD800 and code <= 0xDBFF then
                    if pos + 6 > len or buffer.readu8(buf, pos) ~= 92 or buffer.readu8(buf, pos + 1) ~= 117 then
                        return false, nil, pos
                    end
                    local low = _j_hex4(buf, len, pos + 2)
                    if low == nil or low < 0xDC00 or low > 0xDFFF then return false, nil, pos end
                    pos += 6
                    code = 0x10000 + (code - 0xD800) * 0x400 + (low - 0xDC00)
                elseif code >= 0xDC00 and code <= 0xDFFF then
                    return false, nil, pos
                end
                table.insert(out, utf8.char(code))
            else
                return false, nil, pos
            end
        elseif cb < 0x20 then
            return false, nil, pos
        else
            local nxt = string.find(src, '[%z\1-\31"\\]', pos + 1)
            if nxt == nil then return false, nil, pos end
            if nxt - 1 > pos then table.insert(out, string.sub(src, pos + 1, nxt - 1)) end
            pos = nxt - 1
        end
    end
    return false, nil, pos
end
local function _j_parse_num(src: string, buf: buffer, len: number, pos: number): (boolean, any, number)
    local startPos = pos
    local neg = false
    if buffer.readu8(buf, pos) == 45 then
        neg = true
        pos += 1
    end
    if pos >= len then return false, nil, pos end
    local d = buffer.readu8(buf, pos)
    local acc = 0
    local digits = 0
    if d == 48 then
        pos += 1
        digits = 1
    elseif d >= 49 and d <= 57 then
        acc = d - 48
        digits = 1
        pos += 1
        while pos < len do
            local c = buffer.readu8(buf, pos)
            if c >= 48 and c <= 57 then
                acc = acc * 10 + (c - 48)
                digits += 1
                pos += 1
            else
                break
            end
        end
    else
        return false, nil, pos
    end
    local isFloat = false
    if pos < len and buffer.readu8(buf, pos) == 46 then
        isFloat = true
        pos += 1
        local fracStart = pos
        while pos < len do
            local c = buffer.readu8(buf, pos)
            if c >= 48 and c <= 57 then pos += 1 else break end
        end
        if pos == fracStart then return false, nil, pos end
    end
    if pos < len then
        local e = buffer.readu8(buf, pos)
        if e == 101 or e == 69 then
            isFloat = true
            pos += 1
            if pos < len then
                local sign = buffer.readu8(buf, pos)
                if sign == 43 or sign == 45 then pos += 1 end
            end
            local expStart = pos
            while pos < len do
                local c = buffer.readu8(buf, pos)
                if c >= 48 and c <= 57 then pos += 1 else break end
            end
            if pos == expStart then return false, nil, pos end
        end
    end
    if not isFloat and digits <= 15 then
        return true, if neg then (if acc == 0 then 0 else -acc) else acc, pos
    end
    local n = tonumber(string.sub(src, startPos + 1, pos))
    if n == nil or math.abs(n) == math.huge or n ~= n then
        return false, nil, pos
    end
    return true, n, pos
end
local _j_skip_val: (string, buffer, number, number, number) -> (boolean, number)
_j_skip_val = function(src: string, buf: buffer, len: number, pos: number, depth: number): (boolean, number)
    if depth > 64 then return false, pos end
    if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end
    if pos >= len then return false, pos end
    local b = buffer.readu8(buf, pos)
    if b == 34 then
        local ok, _, np = _j_parse_str(src, buf, len, pos)
        return ok, np
    elseif b == 123 then
        pos += 1
        if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end
        if pos < len and buffer.readu8(buf, pos) == 125 then return true, pos + 1 end
        while true do
            if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end
            if pos >= len or buffer.readu8(buf, pos) ~= 34 then return false, pos end
            local okK, _, np = _j_parse_str(src, buf, len, pos)
            if not okK then return false, pos end
            pos = np
            if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end
            if pos >= len or buffer.readu8(buf, pos) ~= 58 then return false, pos end
            pos += 1
            local okV, np2 = _j_skip_val(src, buf, len, pos, depth + 1)
            if not okV then return false, pos end
            pos = np2
            if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end
            if pos >= len then return false, pos end
            local sep = buffer.readu8(buf, pos)
            if sep == 125 then return true, pos + 1 elseif sep == 44 then pos += 1 else return false, pos end
        end
    elseif b == 91 then
        pos += 1
        if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end
        if pos < len and buffer.readu8(buf, pos) == 93 then return true, pos + 1 end
        while true do
            local okV, np = _j_skip_val(src, buf, len, pos, depth + 1)
            if not okV then return false, pos end
            pos = np
            if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end
            if pos >= len then return false, pos end
            local sep = buffer.readu8(buf, pos)
            if sep == 93 then return true, pos + 1 elseif sep == 44 then pos += 1 else return false, pos end
        end
    elseif b == 116 and pos + 4 <= len and buffer.readu32(buf, pos) == 1702195828 then
        return true, pos + 4
    elseif b == 102 and pos + 5 <= len and buffer.readu32(buf, pos) == 1936482662 and buffer.readu8(buf, pos + 4) == 101 then
        return true, pos + 5
    elseif b == 110 and pos + 4 <= len and buffer.readu32(buf, pos) == 1819047278 then
        return true, pos + 4
    elseif b == 45 or (b >= 48 and b <= 57) then
        local ok, _, np = _j_parse_num(src, buf, len, pos)
        return ok, np
    end
    return false, pos
end
"#;

pub(super) fn emit_aot_codecs(
    enc_roots: &[Type],
    dec_roots: &[Type],
    applied: &[Applied],
    declarations: &[Declaration],
    sealed_nominals: &HashSet<usize>,
    seal_all: bool,
    has_present_none: bool,
) -> String {
    if enc_roots.is_empty() && dec_roots.is_empty() {
        return String::new();
    }
    let mut gen = JsonAotGen {
        applied,
        declarations,
        sealed_nominals,
        seal_all,
        has_present_none,
        enc_fn_order: Vec::new(),
        dec_fn_order: Vec::new(),
    };
    let mut out = String::new();

    if !enc_roots.is_empty() {
        out.push_str(AOT_ENCODE_RUNTIME);
        out.push_str("local _je: any = {}\n");
        for &ty in enc_roots {
            gen.collect_enc_type(ty);
        }
        for (fid, &ty) in gen.enc_fn_order.iter().enumerate() {
            gen.emit_enc_fn(&mut out, ty, fid);
        }
        for (rid, &ty) in enc_roots.iter().enumerate() {
            writeln!(out, "function _je.r{rid}(val: any): string").unwrap();
            writeln!(out, "  local out: {{string}} = table.create(256)").unwrap();
            writeln!(out, "  local n = 0").unwrap();
            gen.emit_enc_value(&mut out, "  ", ty, "val", None);
            writeln!(out, "  return table.concat(out)\nend").unwrap();
        }
    }

    if !dec_roots.is_empty() {
        out.push_str(AOT_DECODE_RUNTIME);
        out.push_str("local _jd: any = {}\n");
        for &ty in dec_roots {
            gen.collect_dec_type(ty);
        }
        for (fid, &ty) in gen.dec_fn_order.iter().enumerate() {
            gen.emit_dec_fn(&mut out, ty, fid);
        }
        for (rid, &ty) in dec_roots.iter().enumerate() {
            let schema = json_codec::luau_schema(ty, applied, declarations);
            let fn_id = gen.dec_id(ty);
            writeln!(out, "_jd.s{rid} = {schema}").unwrap();
            writeln!(out, "function _jd.r{rid}(src: string, resId: number): any").unwrap();
            writeln!(out, "  if type(src) == \"string\" and utf8.len(src) ~= nil then").unwrap();
            writeln!(out, "    local len = #src").unwrap();
            writeln!(out, "    local buf = buffer.fromstring(src)").unwrap();
            writeln!(out, "    local ok, val, pos = _jd.f{fn_id}(src, buf, len, 0, 0)").unwrap();
            writeln!(out, "    if ok then").unwrap();
            writeln!(out, "      if pos < len then pos = _j_skip_ws(buf, len, pos) end").unwrap();
            writeln!(out, "      if pos == len then return seal(resId, {{ tag = \"Ok\", p_0 = val }}) end").unwrap();
            writeln!(out, "    end").unwrap();
            writeln!(out, "  end").unwrap();
            writeln!(out, "  return json_codec.decode(src, _jd.s{rid}, resId)").unwrap();
            writeln!(out, "end").unwrap();
        }
    }
    out
}
