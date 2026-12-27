use super::*;

fn luau_str(s: &str) -> String {
    strings::luau_literal(s)
}

fn json_key_str(name: &str) -> String {
    serde_json::to_string(name).expect("valid UTF-8 field name")
}

/// Emits a zero-allocation little-endian `buffer.readu32`/`readu16`/`readu8` check
/// matching `bytes` at 0-based byte offset `p` inside `buf` of length `len`.
fn emit_buf_match(bytes: &[u8], p: &str) -> String {
    let at = |i: usize| {
        if i == 0 {
            p.to_owned()
        } else {
            format!("{p} + {i}")
        }
    };
    let n = bytes.len();
    let mut parts = vec![format!("{p} + {n} <= len")];
    let mut i = 0usize;
    while i + 4 <= n {
        let w = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        parts.push(format!("buffer.readu32(buf, {}) == {w}", at(i)));
        i += 4;
    }
    if i + 2 <= n {
        let h = u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        parts.push(format!("buffer.readu16(buf, {}) == {h}", at(i)));
        i += 2;
    }
    if i < n {
        parts.push(format!("buffer.readu8(buf, {}) == {}", at(i), bytes[i]));
    }
    parts.join(" and ")
}

fn emit_enc_prim(out: &mut String, indent: &str, expr: &str, prefix: Option<&str>) {
    if let Some(pre) = prefix {
        emitln!(
            out,
            "{indent}out[n + 1] = {}\n{indent}out[n + 2] = {expr}\n{indent}n += 2",
            luau_str(pre)
        );
    } else {
        emitln!(out, "{indent}n += 1; out[n] = {expr}");
    }
}

fn emit_fast_str_scan(out: &mut String, indent: &str, dst: &str, flag: &str, tmp: &str) {
    emitln!(
        out,
        "{indent}local _s = pos + 1; local {flag} = false\n\
         {indent}while _s < len do local _ch = buffer.readu8(buf, _s); if _ch == 34 then {flag} = true; break elseif _ch < 32 or _ch == 92 then break end; _s += 1 end\n\
         {indent}if {flag} then\n\
         {indent}  {dst} = string.sub(src, pos + 2, _s); pos = _s + 1\n\
         {indent}else\n\
         {indent}  local okS, {tmp}, np = _j_parse_str(src, buf, len, pos)\n\
         {indent}  if not okS then return false, nil, pos end\n\
         {indent}  {dst} = {tmp}; pos = np\n\
         {indent}end"
    );
}

fn emit_delim_check(out: &mut String, indent: &str, close_byte: u8, finish: &str) {
    emitln!(
        out,
        "{indent}if pos < len then\n\
         {indent}  local sep = buffer.readu8(buf, pos)\n\
         {indent}  if sep == 44 then pos += 1\n\
         {indent}  elseif sep == {close_byte} then {finish}\n\
         {indent}  else\n\
         {indent}    pos = _j_skip_ws(buf, len, pos)\n\
         {indent}    if pos >= len then return false, nil, pos end\n\
         {indent}    sep = buffer.readu8(buf, pos)\n\
         {indent}    if sep == 44 then pos += 1 elseif sep == {close_byte} then {finish} else return false, nil, pos end\n\
         {indent}  end\n\
         {indent}else return false, nil, pos end"
    );
}

struct JsonAotGen<'a> {
    applied: &'a [Applied],
    declarations: &'a [Declaration],
    sealed_nominals: &'a HashSet<usize>,
    seal_all: bool,
    has_present_none: bool,
    needs_decimal: bool,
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
    fn wrap_nominal(&self, id: usize, tbl: &str) -> String {
        if self.seal_all || self.sealed_nominals.contains(&id) {
            format!("seal({id}, {tbl})")
        } else {
            format!("table.freeze({tbl})")
        }
    }

    fn sub_hoist(&self, ty: Type) -> Option<usize> {
        match ty {
            Type::Nominal(_) => Some(self.enc_id(ty)),
            Type::Applied(aid)
                if matches!(self.applied[aid], Applied::Array(_) | Applied::Map(..)) =>
            {
                Some(self.enc_id(ty))
            }
            _ => None,
        }
    }

    fn decl(&self, id: usize) -> &'a Declaration {
        self.declarations
            .iter()
            .find(|d| d.id == Type::Nominal(id))
            .expect("validated JSON nominal declaration")
    }

    fn collect_type(&mut self, ty: Type, is_enc: bool) {
        let order = if is_enc {
            &self.enc_fn_order
        } else {
            &self.dec_fn_order
        };
        if order.contains(&ty) {
            return;
        }
        let mut push = !is_enc;
        match ty {
            Type::Number | Type::Refined(_) if is_enc => self.needs_decimal = true,
            Type::Applied(id) => match self.applied[id] {
                Applied::Option(inner) => self.collect_type(inner, is_enc),
                Applied::Array(item) => {
                    self.collect_type(item, is_enc);
                    push = true;
                }
                Applied::Map(Type::String, val) => {
                    self.collect_type(val, is_enc);
                    push = true;
                }
                _ => {}
            },
            Type::Nominal(id) => {
                match &self.decl(id).shape {
                    Shape::Record(fields) => {
                        for (_, fty) in fields {
                            self.collect_type(*fty, is_enc);
                        }
                    }
                    Shape::Enum(variants) => {
                        for (_, fields) in variants {
                            for (_, fty) in fields {
                                self.collect_type(*fty, is_enc);
                            }
                        }
                    }
                }
                push = true;
            }
            _ => {}
        }
        if push {
            if is_enc {
                self.enc_fn_order.push(ty);
            } else {
                self.dec_fn_order.push(ty);
            }
        }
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
            Type::Bool => emit_enc_prim(
                out,
                indent,
                &format!("if {val} then \"true\" else \"false\""),
                prefix,
            ),
            Type::Int | Type::U32 | Type::I32 => emit_enc_prim(
                out,
                indent,
                &format!("_j_ints[{val}] or _j_int_str({val})"),
                prefix,
            ),
            Type::Number | Type::Refined(_) => {
                emit_enc_prim(out, indent, &format!("json_number({val})"), prefix)
            }
            Type::String => {
                let open = match prefix {
                    Some(pre) => luau_str(&format!("{pre}\"")),
                    None => "'\"'".into(),
                };
                emitln!(
                    out,
                    "{indent}if _j_plain({val}) then\n\
                     {indent}  out[n + 1] = {open}\n\
                     {indent}  out[n + 2] = {val}\n\
                     {indent}  out[n + 3] = '\"'\n\
                     {indent}  n += 3\n\
                     {indent}else"
                );
                emit_enc_prim(
                    out,
                    &format!("{indent}  "),
                    &format!("_j_esc({val})"),
                    prefix,
                );
                emitln!(out, "{indent}end");
            }
            Type::Applied(id) if matches!(self.applied[id], Applied::Option(_)) => {
                let Applied::Option(inner) = self.applied[id] else {
                    unreachable!()
                };
                let null_lit = match prefix {
                    Some(pre) => luau_str(&format!("{pre}null")),
                    None => "\"null\"".into(),
                };
                emitln!(out, "{indent}if {val} == nil then\n{indent}  n += 1; out[n] = {null_lit}\n{indent}else");
                self.emit_enc_value(out, &format!("{indent}  "), inner, val, prefix);
                emitln!(out, "{indent}end");
            }
            Type::Applied(_) | Type::Nominal(_) => {
                if let Some(pre) = prefix {
                    emitln!(out, "{indent}n += 1; out[n] = {}", luau_str(pre));
                }
                emitln!(out, "{indent}n = _je.f{}({val}, out, n)", self.enc_id(ty));
            }
            _ => unreachable!("validated JSON type"),
        }
    }

    fn emit_enc_fn(&self, out: &mut String, ty: Type, fid: usize) {
        emitln!(
            out,
            "function _je.f{fid}(val: any, out: {{string}}, n: number): number"
        );
        match ty {
            Type::Applied(id) => {
                match self.applied[id] {
                    Applied::Array(item) => {
                        let item_is_opt =
                            matches!(Applied::of(item, self.applied), Some(Applied::Option(_)));
                        let sub_hoist = self.sub_hoist(item);
                        emitln!(
                        out,
                        "  local len = #val\n  if len == 0 then n += 1; out[n] = \"[]\"; return n end"
                    );
                        if let Some(sfid) = sub_hoist {
                            emitln!(out, "  local _sub = _je.f{sfid}");
                        }
                        emitln!(out, "  n += 1; out[n] = \"[\"\n  for _i = 1, len do\n    local _v = val[_i]");
                        if item_is_opt && self.has_present_none {
                            emitln!(out, "    if _v == present_none then _v = nil end");
                        }
                        if item == Type::String {
                            emitln!(
                            out,
                            "    if _j_plain(_v) then\n\
                                   out[n + 1] = if _i == 1 then '\"' else ',\"'\n\
                                   out[n + 2] = _v\n\
                                   out[n + 3] = '\"'\n\
                                   n += 3\n\
                                 else\n\
                                   n += 1; out[n] = if _i == 1 then _j_esc(_v) else (',' .. _j_esc(_v))\n\
                                 end"
                        );
                        } else {
                            emitln!(out, "    if _i > 1 then n += 1; out[n] = \",\" end");
                            if sub_hoist.is_some() {
                                emitln!(out, "    n = _sub(_v, out, n)");
                            } else {
                                self.emit_enc_value(out, "    ", item, "_v", None);
                            }
                        }
                        emitln!(out, "  end\n  n += 1; out[n] = \"]\"");
                    }
                    Applied::Map(Type::String, val_ty) => {
                        let val_is_opt =
                            matches!(Applied::of(val_ty, self.applied), Some(Applied::Option(_)));
                        let sub_hoist = self.sub_hoist(val_ty);
                        emitln!(
                            out,
                            "  local keys: {{string}} = table.create(map_sizes[val] or 8)\n\
                           local kc = 0\n\
                           for _k in val do kc += 1; keys[kc] = _k end\n\
                           if kc == 0 then n += 1; out[n] = \"{{}}\"; return n end\n\
                           table.sort(keys)"
                        );
                        if let Some(sfid) = sub_hoist {
                            emitln!(out, "  local _sub = _je.f{sfid}");
                        }
                        emitln!(
                        out,
                        "  n += 1; out[n] = \"{{\"\n\
                           for _i = 1, kc do\n\
                             local _k = keys[_i]\n\
                             if _j_plain(_k) then\n\
                               out[n + 1] = if _i == 1 then '\"' else ',\"'\n\
                               out[n + 2] = _k\n\
                               out[n + 3] = '\":'\n\
                               n += 3\n\
                             else\n\
                               n += 1; out[n] = if _i == 1 then (_j_esc(_k) .. ':') else (',' .. _j_esc(_k) .. ':')\n\
                             end\n\
                             local _v = val[_k]"
                    );
                        if val_is_opt && self.has_present_none {
                            emitln!(out, "    if _v == present_none then _v = nil end");
                        }
                        if sub_hoist.is_some() {
                            emitln!(out, "    n = _sub(_v, out, n)");
                        } else {
                            self.emit_enc_value(out, "    ", val_ty, "_v", None);
                        }
                        emitln!(out, "  end\n  n += 1; out[n] = \"}}\"");
                    }
                    _ => unreachable!(),
                }
            }
            Type::Nominal(id) => match &self.decl(id).shape {
                Shape::Record(fields) => {
                    if fields.is_empty() {
                        emitln!(out, "  n += 1; out[n] = \"{{}}\"");
                    } else {
                        emitln!(out, "  local _f: any");
                        for (i, (_, (fname, fty))) in
                            json_codec::sorted_fields(fields).into_iter().enumerate()
                        {
                            let pre = format!(
                                "{}{}:",
                                if i == 0 { "{" } else { "," },
                                json_key_str(&fname.text)
                            );
                            emitln!(out, "  _f = val.f_{}", fname.text);
                            self.emit_enc_value(out, "  ", *fty, "_f", Some(&pre));
                        }
                        emitln!(out, "  n += 1; out[n] = \"}}\"");
                    }
                }
                Shape::Enum(variants) => {
                    emitln!(out, "  local tag = val.tag");
                    for (vi, (vname, vfields)) in variants.iter().enumerate() {
                        let kw = if vi == 0 { "if" } else { "elseif" };
                        emitln!(out, "  {kw} tag == {} then", luau_str(&vname.text));
                        if vfields.is_empty() {
                            let lit = format!("{{\"tag\":{}}}", json_key_str(&vname.text));
                            emitln!(out, "    n += 1; out[n] = {}", luau_str(&lit));
                        } else {
                            emitln!(out, "    local _f: any");
                            for (i, (fi, (fname, fty))) in
                                json_codec::sorted_fields(vfields).into_iter().enumerate()
                            {
                                let head = if i == 0 { "{\"fields\":{" } else { "," };
                                let pre = format!("{head}{}:", json_key_str(&fname.text));
                                emitln!(out, "    _f = val.p_{fi}");
                                self.emit_enc_value(out, "    ", *fty, "_f", Some(&pre));
                            }
                            let tail = format!("}},\"tag\":{}}}", json_key_str(&vname.text));
                            emitln!(out, "    n += 1; out[n] = {}", luau_str(&tail));
                        }
                    }
                    if !variants.is_empty() {
                        emitln!(out, "  end");
                    }
                }
            },
            _ => unreachable!(),
        }
        emitln!(out, "  return n\nend");
    }

    fn emit_fast_int_parse(
        &self,
        out: &mut String,
        indent: &str,
        ty: Type,
        dst: &str,
        next_delim: u8,
    ) {
        let assign = match ty {
            Type::Int => format!("{dst} = _v"),
            Type::U32 => {
                format!("if _v >= 0 and _v <= 4294967295 then {dst} = _v else _ok = false end")
            }
            Type::I32 => format!(
                "if _v >= -2147483648 and _v <= 2147483647 then {dst} = _v else _ok = false end"
            ),
            _ => unreachable!(),
        };
        emitln!(
            out,
            "{indent}if _p < len then\n\
             {indent}  local _b = buffer.readu8(buf, _p)\n\
             {indent}  local _neg = false\n\
             {indent}  if _b == 45 then _neg = true; _p += 1; if _p < len then _b = buffer.readu8(buf, _p) else _ok = false end end\n\
             {indent}  if _ok then\n\
             {indent}    if _b == 48 then\n\
             {indent}      _p += 1\n\
             {indent}      if _p < len and buffer.readu8(buf, _p) == {next_delim} then {dst} = 0 else _ok = false end\n\
             {indent}    elseif _b >= 49 and _b <= 57 then\n\
             {indent}      local _acc = _b - 48; local _digs = 1; _p += 1\n\
             {indent}      while _p < len do\n\
             {indent}        local _c = buffer.readu8(buf, _p)\n\
             {indent}        if _c >= 48 and _c <= 57 then _acc = _acc * 10 + (_c - 48); _digs += 1; _p += 1 else break end\n\
             {indent}      end\n\
             {indent}      if _digs <= 15 and _p < len and buffer.readu8(buf, _p) == {next_delim} then\n\
             {indent}        local _v = if _neg then -_acc else _acc\n\
             {indent}        {assign}\n\
             {indent}      else _ok = false end\n\
             {indent}    else _ok = false end\n\
             {indent}  end\n\
             {indent}else _ok = false end"
        );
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
            Type::String => emitln!(
                out,
                "{indent}if _p < len and buffer.readu8(buf, _p) == 34 then\n\
                 {indent}  local _s = _p + 1; local _okS = false\n\
                 {indent}  while _s < len do local _ch = buffer.readu8(buf, _s); if _ch == 34 then _okS = true; break elseif _ch < 32 or _ch == 92 then break end; _s += 1 end\n\
                 {indent}  if _okS then {dst} = string.sub(src, _p + 2, _s); _p = _s + 1 else _ok = false end\n\
                 {indent}else _ok = false end"
            ),
            Type::Int | Type::U32 | Type::I32 => {
                self.emit_fast_int_parse(out, indent, ty, dst, next_delim);
            }
            Type::Bool => emitln!(
                out,
                "{indent}if _p + 4 <= len and buffer.readu32(buf, _p) == 1702195828 then\n\
                 {indent}  {dst} = true; _p += 4\n\
                 {indent}elseif _p + 5 <= len and buffer.readu32(buf, _p) == 1936482662 and buffer.readu8(buf, _p + 4) == 101 then\n\
                 {indent}  {dst} = false; _p += 5\n\
                 {indent}else _ok = false end"
            ),
            Type::Applied(id) if matches!(self.applied[id], Applied::Option(_)) => {
                let Applied::Option(inner) = self.applied[id] else { unreachable!() };
                emitln!(
                    out,
                    "{indent}if _p + 4 <= len and buffer.readu32(buf, _p) == 1819047278 then\n\
                     {indent}  {dst} = nil; _p += 4\n\
                     {indent}else"
                );
                self.emit_fast_field_parse(
                    out,
                    &format!("{indent}  "),
                    inner,
                    dst,
                    next_delim,
                    child_depth,
                );
                emitln!(out, "{indent}end");
            }
            _ => {
                let sub = self.dec_id(ty);
                emitln!(
                    out,
                    "{indent}local _fv_ok, _fv, _np = _jd.f{sub}(src, buf, len, _p, {child_depth})\n\
                     {indent}if _fv_ok then {dst} = _fv; _p = _np else return false, nil, pos end"
                );
            }
        }
    }

    fn emit_fast_fields(
        &self,
        out: &mut String,
        indent: &str,
        fields: &[(Name, Type)],
        child_depth: &str,
    ) {
        let inner = format!("{indent}  ");
        for i in 0..fields.len() {
            emitln!(out, "{indent}local _f{i}: any = nil");
        }
        for (i, (slot, (fname, fty))) in json_codec::sorted_fields(fields).into_iter().enumerate() {
            let pre = format!(
                "{}{}:",
                if i > 0 { "," } else { "" },
                json_key_str(&fname.text)
            );
            let bytes = pre.as_bytes();
            let cond = emit_buf_match(bytes, "_p");
            let next_delim = if i + 1 < fields.len() { 44u8 } else { 125u8 };
            let guard = if i == 0 {
                cond
            } else {
                format!("_ok and {cond}")
            };
            emitln!(out, "{indent}if {guard} then\n{inner}_p += {}", bytes.len());
            self.emit_fast_field_parse(
                out,
                &inner,
                *fty,
                &format!("_f{slot}"),
                next_delim,
                child_depth,
            );
            emitln!(out, "{indent}else _ok = false end");
        }
    }

    fn emit_dec_fn(&self, out: &mut String, ty: Type, fid: usize) {
        emitln!(
            out,
            "function _jd.f{fid}(src: string, buf: buffer, len: number, pos: number, depth: number): (boolean, any, number)\n\
               if depth > 64 then return false, nil, pos end\n\
               if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end\n\
               if pos >= len then return false, nil, pos end"
        );
        match ty {
            Type::Bool => emitln!(
                out,
                "  if pos + 4 <= len and buffer.readu32(buf, pos) == 1702195828 then return true, true, pos + 4 end\n\
                   if pos + 5 <= len and buffer.readu32(buf, pos) == 1936482662 and buffer.readu8(buf, pos + 4) == 101 then return true, false, pos + 5 end\n\
                   return false, nil, pos"
            ),
            Type::Int | Type::U32 | Type::I32 | Type::Number | Type::Refined(_) => {
                emitln!(
                    out,
                    "  local ok, n, np = _j_parse_num(src, buf, len, pos)\n\
                       if not ok then return false, nil, pos end"
                );
                let check = match ty {
                    Type::Int => Some("n % 1 ~= 0 or math.abs(n) > 9007199254740991".to_owned()),
                    Type::U32 => Some("n % 1 ~= 0 or n < 0 or n > 4294967295".to_owned()),
                    Type::I32 => Some("n % 1 ~= 0 or n < -2147483648 or n > 2147483647".to_owned()),
                    Type::Refined(bounds) => Some(format!("n < {:?} or n > {:?}", bounds.lower(), bounds.upper())),
                    Type::Number => None,
                    _ => unreachable!(),
                };
                if let Some(cond) = check {
                    emitln!(out, "  if {cond} then return false, nil, pos end");
                }
                emitln!(out, "  return true, if n == 0 then 0 else n, np");
            }
            Type::String => emitln!(
                out,
                "  if buffer.readu8(buf, pos) ~= 34 then return false, nil, pos end\n\
                   local _s = pos + 1\n\
                   while _s < len do local _ch = buffer.readu8(buf, _s); if _ch == 34 then return true, string.sub(src, pos + 2, _s), _s + 1 elseif _ch < 32 or _ch == 92 then break end; _s += 1 end\n\
                   return _j_parse_str(src, buf, len, pos)"
            ),
            Type::Applied(id) => match self.applied[id] {
                Applied::Option(inner) => {
                    let sub = self.dec_id(inner);
                    emitln!(
                        out,
                        "  if pos + 4 <= len and buffer.readu32(buf, pos) == 1819047278 then return true, nil, pos + 4 end\n\
                           return _jd.f{sub}(src, buf, len, pos, depth)"
                    );
                }
                Applied::Array(item) => {
                    let item_is_opt =
                        matches!(Applied::of(item, self.applied), Some(Applied::Option(_)));
                    let sub = self.dec_id(item);
                    emitln!(
                        out,
                        "  if buffer.readu8(buf, pos) ~= 91 then return false, nil, pos end\n\
                           pos += 1\n\
                           if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end\n\
                           local arr: {{any}} = {{}}\n\
                           if pos < len and buffer.readu8(buf, pos) == 93 then return true, table.freeze(arr), pos + 1 end"
                    );
                    if item != Type::String {
                        emitln!(out, "  local _sub = _jd.f{sub}");
                    }
                    emitln!(out, "  local idx = 0\n  while true do");
                    if item == Type::String {
                        emitln!(
                            out,
                            "    if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end\n\
                                 if pos >= len or buffer.readu8(buf, pos) ~= 34 or depth + 1 > 64 then return false, nil, pos end\n\
                                 local v: any"
                        );
                        emit_fast_str_scan(out, "    ", "v", "_okS", "sVal");
                    } else {
                        emitln!(
                            out,
                            "    local okV, v, np = _sub(src, buf, len, pos, depth + 1)\n\
                                 if not okV then return false, nil, pos end\n\
                                 pos = np"
                        );
                    }
                    let val_expr = if item_is_opt && self.has_present_none {
                        "if v == nil then present_none else v"
                    } else {
                        "v"
                    };
                    emitln!(out, "    idx += 1\n    arr[idx] = {val_expr}");
                    emit_delim_check(out, "    ", 93, "return true, table.freeze(arr), pos + 1");
                    emitln!(out, "  end");
                }
                Applied::Map(Type::String, val_ty) => {
                    let val_is_opt =
                        matches!(Applied::of(val_ty, self.applied), Some(Applied::Option(_)));
                    let sub = self.dec_id(val_ty);
                    let tag = id + 1;
                    emitln!(
                        out,
                        "  if buffer.readu8(buf, pos) ~= 123 then return false, nil, pos end\n\
                           pos += 1\n\
                           if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end\n\
                           local m: {{[string]: any}} = {{}}\n\
                           local count = 0\n\
                           if pos < len and buffer.readu8(buf, pos) == 125 then map_sizes[m] = 0; return true, seal(-{tag}, m), pos + 1 end\n\
                           local _sub = _jd.f{sub}\n\
                           while true do\n\
                             if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end\n\
                             if pos >= len or buffer.readu8(buf, pos) ~= 34 then return false, nil, pos end\n\
                             local key: string"
                    );
                    emit_fast_str_scan(out, "    ", "key", "_okK", "kVal");
                    let val_expr = if val_is_opt && self.has_present_none {
                        "if v == nil then present_none else v"
                    } else {
                        "v"
                    };
                    emitln!(
                        out,
                        "    if pos < len and buffer.readu8(buf, pos) == 58 then pos += 1 else pos = _j_skip_ws(buf, len, pos); if pos >= len or buffer.readu8(buf, pos) ~= 58 then return false, nil, pos end; pos += 1 end\n\
                             local okV, v, np = _sub(src, buf, len, pos, depth + 1)\n\
                             if not okV then return false, nil, pos end\n\
                             pos = np\n\
                             if m[key] == nil then count += 1 end\n\
                             m[key] = {val_expr}"
                    );
                    emit_delim_check(
                        out,
                        "    ",
                        125,
                        &format!("map_sizes[m] = count; return true, seal(-{tag}, m), pos + 1"),
                    );
                    emitln!(out, "  end");
                }
                _ => unreachable!(),
            },
            Type::Nominal(id) => match &self.decl(id).shape {
                Shape::Record(fields) if fields.is_empty() => {
                    // Every field is unknown. Validate the whole object,
                    // including nested values, without dispatching on keys.
                    emitln!(
                        out,
                        "  if buffer.readu8(buf, pos) ~= 123 then return false, nil, pos end\n\
                           local ok, after = _j_skip_val(src, buf, len, pos, depth)\n\
                           if not ok then return false, nil, pos end\n\
                           return true, {}, after",
                        self.wrap_nominal(id, "{}")
                    );
                }
                Shape::Record(fields) => {
                    emitln!(out, "  if buffer.readu8(buf, pos) ~= 123 then return false, nil, pos end");
                    // Speculative canonical-order fast path (zero key allocations, zero hash lookups!).
                    if fields.len() <= 24 {
                        emitln!(out, "  if depth < 64 then\n    local _p = pos + 1\n    local _ok = true");
                        self.emit_fast_fields(out, "    ", fields, "depth + 1");
                        let ctor = format!(
                            "{{{}}}",
                            fields
                                .iter()
                                .enumerate()
                                .map(|(i, (fname, _))| format!("f_{} = _f{i}", fname.text))
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                        emitln!(
                            out,
                            "    if _ok and _p < len and buffer.readu8(buf, _p) == 125 then return true, {}, _p + 1 end\n  end",
                            self.wrap_nominal(id, &ctor)
                        );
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
                    emitln!(
                        out,
                        "  pos += 1\n  if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end"
                    );
                    if use_tbl {
                        emitln!(out, "  local _g: {{[number]: any}} = {{}}");
                    } else {
                        for i in 0..fields.len() {
                            emitln!(out, "  local _g{i}: any = nil");
                        }
                    }
                    emitln!(
                        out,
                        "  if pos < len and buffer.readu8(buf, pos) == 125 then\n\
                             pos += 1\n\
                           else\n\
                             while true do\n\
                               if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end\n\
                               if pos >= len or buffer.readu8(buf, pos) ~= 34 then return false, nil, pos end\n\
                               local key: string\n\
                               local _q = string.find(src, '[%z\\1-\\31\"\\\\]', pos + 2)\n\
                               if _q ~= nil and buffer.readu8(buf, _q - 1) == 34 then\n\
                                 key = string.sub(src, pos + 2, _q - 1); pos = _q\n\
                               else\n\
                                 local okK, kVal, np = _j_parse_str(src, buf, len, pos)\n\
                                 if not okK then return false, nil, pos end\n\
                                 key = kVal; pos = np\n\
                               end\n\
                               if pos < len and buffer.readu8(buf, pos) == 58 then pos += 1 else pos = _j_skip_ws(buf, len, pos); if pos >= len or buffer.readu8(buf, pos) ~= 58 then return false, nil, pos end; pos += 1 end"
                    );
                    for (i, (fname, fty)) in fields.iter().enumerate() {
                        let kw = if i == 0 { "if" } else { "elseif" };
                        let sub = self.dec_id(*fty);
                        let slot = g_ref(i);
                        emitln!(
                            out,
                            "      {kw} key == {} then\n\
                                     if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end\n\
                                     if pos + 4 <= len and buffer.readu32(buf, pos) == 1819047278 then\n\
                                       if depth + 1 > 64 then return false, nil, pos end\n\
                                       pos += 4; {slot} = nil\n\
                                     else\n\
                                       local okV, v, np = _jd.f{sub}(src, buf, len, pos, depth + 1)\n\
                                       if not okV then return false, nil, pos end\n\
                                       {slot} = v; pos = np\n\
                                     end",
                            luau_str(&fname.text)
                        );
                    }
                    emitln!(out, "      else");
                    emitln!(out, "        local okS, np = _j_skip_val(src, buf, len, pos, depth + 1)");
                    emitln!(out, "        if not okS then return false, nil, pos end");
                    emitln!(out, "        pos = np");
                    emitln!(out, "      end");
                    emitln!(
                        out,
                        "      if pos < len and buffer.readu8(buf, pos) <= 32 then pos = _j_skip_ws(buf, len, pos) end\n\
                               if pos >= len then return false, nil, pos end\n\
                               local sep = buffer.readu8(buf, pos)\n\
                               if sep == 125 then pos += 1; break elseif sep == 44 then pos += 1 else return false, nil, pos end\n\
                             end\n\
                           end"
                    );
                    for (i, (_, fty)) in fields.iter().enumerate() {
                        if !matches!(Applied::of(*fty, self.applied), Some(Applied::Option(_))) {
                            emitln!(out, "  if {} == nil then return false, nil, pos end", g_ref(i));
                        }
                    }
                    let ctor = format!(
                        "{{{}}}",
                        fields
                            .iter()
                            .enumerate()
                            .map(|(i, (fname, _))| format!("f_{} = {}", fname.text, g_ref(i)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    emitln!(out, "  return true, {}, pos", self.wrap_nominal(id, &ctor));
                }
                Shape::Enum(variants) => {
                    // In canonical JSON, "fields" precedes the discriminator. Locate its
                    // end without materializing a raw object, then decode the selected
                    // payload into original slots. Legacy tag-first input falls back to
                    // the order-independent schema decoder.
                    let fields_header = b"\"fields\":{";
                    let fields_cond = emit_buf_match(fields_header, "_p");
                    let tag_key = b"\"tag\":";
                    let tag_cond = emit_buf_match(tag_key, "_p");
                    emitln!(
                        out,
                        "  if depth >= 64 or buffer.readu8(buf, pos) ~= 123 then return false, nil, pos end\n\
                           local _p = pos + 1\n\
                           local first, last = 0, 0\n\
                           if {fields_cond} then\n\
                             first = _p + {header_len}\n\
                             local ok, after = _j_skip_val(src, buf, len, first - 1, depth + 1)\n\
                             if not ok or after >= len or buffer.readu8(buf, after) ~= 44 then return false, nil, pos end\n\
                             last = after - 1\n\
                             _p = after + 1\n\
                           end\n\
                           if not ({tag_cond}) then return false, nil, pos end\n\
                           _p += {}\n\
                           if _p >= len or buffer.readu8(buf, _p) ~= 34 then return false, nil, pos end\n\
                           local _tq = string.find(src, '[%z\\1-\\31\"\\\\]', _p + 2)\n\
                           if _tq == nil or buffer.readu8(buf, _tq - 1) ~= 34 then return false, nil, pos end\n\
                           local tag = string.sub(src, _p + 2, _tq - 1)\n\
                           _p = _tq",
                        tag_key.len(), header_len = fields_header.len()
                    );
                    for (vi, (vname, vfields)) in variants.iter().enumerate() {
                        let kw = if vi == 0 { "if" } else { "elseif" };
                        emitln!(out, "  {kw} tag == {} then", luau_str(&vname.text));
                        if vfields.is_empty() {
                            let lit = format!("{{tag = {}}}", luau_str(&vname.text));
                            emitln!(
                                out,
                                "    if first == 0 and _p < len and buffer.readu8(buf, _p) == 125 then return true, {}, _p + 1 end",
                                self.wrap_nominal(id, &lit)
                            );
                        } else if depth_safe_enum_fields(vfields.len()) {
                            emitln!(
                                out,
                                "    if first > 0 and depth + 1 < 64 and _p < len and buffer.readu8(buf, _p) == 125 then\n\
                                       local finish = _p + 1\n\
                                       _p = first\n\
                                       local _ok = true"
                            );
                            self.emit_fast_fields(out, "      ", vfields, "depth + 2");
                            let mut ctor_fields = vec![format!("tag = {}", luau_str(&vname.text))];
                            for fi in 0..vfields.len() {
                                ctor_fields.push(format!("p_{fi} = _f{fi}"));
                            }
                            let ctor = format!("{{{}}}", ctor_fields.join(", "));
                            emitln!(
                                out,
                                "      if _ok and _p == last then return true, {}, finish end\n\
                                     end",
                                self.wrap_nominal(id, &ctor)
                            );
                        }
                    }
                    if !variants.is_empty() {
                        emitln!(out, "  end");
                    }
                    emitln!(out, "  return false, nil, pos");
                }
            },
            _ => unreachable!(),
        }
        emitln!(out, "end");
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

// Only floating-point fields of an encoder need the decimal formatter.
// Integer-only remotes can ship without it, including nested schemas.
pub(super) fn emit_aot_codecs(emitter: &mut Emitter<'_>, has_present_none: bool) -> (String, bool) {
    let enc_roots = &emitter.json_enc_order;
    let dec_roots = &emitter.json_dec_order;
    let applied = emitter.applied;
    let declarations = emitter.declarations;
    let sealed_nominals = &emitter.sealed_nominals;
    let seal_all = emitter.seal_all;
    if enc_roots.is_empty() && dec_roots.is_empty() {
        return (String::new(), false);
    }
    let mut gen = JsonAotGen {
        applied,
        declarations,
        sealed_nominals,
        seal_all,
        has_present_none,
        needs_decimal: false,
        enc_fn_order: Vec::new(),
        dec_fn_order: Vec::new(),
    };
    let mut out = String::new();

    if !enc_roots.is_empty() {
        out.push_str(AOT_ENCODE_RUNTIME);
        out.push_str("local _je: any = {}\n");
        for &ty in enc_roots {
            gen.collect_type(ty, true);
        }
        for (fid, &ty) in gen.enc_fn_order.iter().enumerate() {
            gen.emit_enc_fn(&mut out, ty, fid);
        }
        for (rid, &ty) in enc_roots.iter().enumerate() {
            emitln!(out, "function _je.r{rid}(val: any): string\n  local out: {{string}} = table.create(256)\n  local n = 0");
            gen.emit_enc_value(&mut out, "  ", ty, "val", None);
            emitln!(out, "  return table.concat(out)\nend");
        }
    }

    if !dec_roots.is_empty() {
        out.push_str(AOT_DECODE_RUNTIME);
        out.push_str("local _jd: any = {}\n");
        for &ty in dec_roots {
            gen.collect_type(ty, false);
        }
        for (fid, &ty) in gen.dec_fn_order.iter().enumerate() {
            gen.emit_dec_fn(&mut out, ty, fid);
        }
        // The slow fallback and strict decoders share one runtime table.
        // Allocate IDs from the module interner so neither can overwrite
        // a descriptor referenced by the other, including nested types.
        for (rid, &ty) in dec_roots.iter().enumerate() {
            let schema = emitter.json_schemas.intern(ty, applied, declarations);
            let fn_id = gen.dec_id(ty);
            emitln!(
                out,
                "function _jd.r{rid}(src: string, resId: number): any\n\
                   if type(src) == \"string\" and utf8.len(src) ~= nil then\n\
                     local len = #src\n\
                     local buf = buffer.fromstring(src)\n\
                     local ok, val, pos = _jd.f{fn_id}(src, buf, len, 0, 0)\n\
                     if ok then\n\
                       if pos < len then pos = _j_skip_ws(buf, len, pos) end\n\
                       if pos == len then return seal(resId, {{ tag = \"Ok\", p_0 = val }}) end\n\
                     end\n\
                   end\n\
                   return json_codec.decode(src, {schema}, resId)\n\
                 end"
            );
        }
    }
    (out, gen.needs_decimal)
}
