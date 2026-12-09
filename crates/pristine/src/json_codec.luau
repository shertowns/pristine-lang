local function newJsonCodec(sealFn: any, mapSizes: any, presentNone: any)
    local JSON_NULL: any = newproxy(false)
    local MAX_INT = 9007199254740991
    local FAST_INT_LIMIT = 9999999999999

    local escapes: {[string]: string} = {
        ['"'] = '\\"',
        ['\\'] = '\\\\',
        ['\b'] = '\\b',
        ['\f'] = '\\f',
        ['\n'] = '\\n',
        ['\r'] = '\\r',
        ['\t'] = '\\t',
    }

    local function escapeChar(ch: string): string
        local esc = escapes[ch]
        if esc ~= nil then return esc end
        return string.format("\\u%04x", string.byte(ch))
    end

    local function escapeString(s: string): string
        if string.find(s, '[%z\1-\31"\\]') == nil then
            return '"' .. s .. '"'
        end
        return '"' .. (string.gsub(s, '[%z\1-\31"\\]', escapeChar)) .. '"'
    end

    local function encode(rootVal: any, rootSchema: any): string
        local out: {string} = {}
        local n = 0

        local encodeInto: (any, any) -> ()
        encodeInto = function(val: any, schema: any)
            local k = schema.k
            if k == "opt" then
                if val == nil then
                    n += 1; out[n] = "null"
                    return
                end
                encodeInto(val, schema.inner)
            elseif k == "bool" then
                n += 1; out[n] = if val then "true" else "false"
            elseif k == "int" or k == "u32" or k == "i32" then
                n += 1
                if val == 0 then
                    out[n] = "0"
                elseif val >= -FAST_INT_LIMIT and val <= FAST_INT_LIMIT then
                    out[n] = tostring(val)
                else
                    out[n] = string.format("%.0f", val)
                end
            elseif k == "number" or k == "refined" then
                n += 1
                out[n] = if val == 0 then "0" else string.format("%.17g", val)
            elseif k == "string" then
                n += 1; out[n] = escapeString(val)
            elseif k == "arr" then
                n += 1; out[n] = "["
                local itemSchema = schema.item
                local len = #val
                for i = 1, len do
                    if i > 1 then n += 1; out[n] = "," end
                    local v = val[i]
                    if presentNone ~= nil and v == presentNone then v = nil end
                    encodeInto(v, itemSchema)
                end
                n += 1; out[n] = "]"
            elseif k == "map" then
                local keys: {string} = {}
                local kc = 0
                for key in val do
                    kc += 1
                    keys[kc] = key
                end
                table.sort(keys)
                n += 1; out[n] = "{"
                local valSchema = schema.val
                for i = 1, kc do
                    if i > 1 then n += 1; out[n] = "," end
                    local key = keys[i]
                    n += 1; out[n] = escapeString(key) .. ":"
                    local v = val[key]
                    if v == presentNone then v = nil end
                    encodeInto(v, valSchema)
                end
                n += 1; out[n] = "}"
            elseif k == "rec" then
                n += 1; out[n] = "{"
                local fields = schema.fields
                for i = 1, #fields do
                    if i > 1 then n += 1; out[n] = "," end
                    local field = fields[i]
                    local prefix = field._prefix
                    if prefix == nil then
                        prefix = escapeString(field.name) .. ":"
                        field._prefix = prefix
                    end
                    n += 1; out[n] = prefix
                    encodeInto(val[field.key], field.schema)
                end
                n += 1; out[n] = "}"
            elseif k == "enum" then
                local tag = val.tag
                local variant = schema.variants[tag]
                if #variant == 0 then
                    n += 1; out[n] = '{"tag":' .. escapeString(tag) .. '}'
                    return
                end
                n += 1; out[n] = '{"tag":' .. escapeString(tag) .. ',"fields":{'
                for i = 1, #variant do
                    if i > 1 then n += 1; out[n] = "," end
                    local field = variant[i]
                    local prefix = field._prefix
                    if prefix == nil then
                        prefix = escapeString(field.name) .. ":"
                        field._prefix = prefix
                    end
                    n += 1; out[n] = prefix
                    encodeInto(val[field.slot], field.schema)
                end
                n += 1; out[n] = "}}"
            else
                error("unsupported JSON schema kind", 0)
            end
        end

        encodeInto(rootVal, rootSchema)
        return table.concat(out)
    end

    local function decode(src: string, rootSchema: any, resId: number): any
        if type(src) ~= "string" or utf8.len(src) == nil then
            return sealFn(resId, { tag = "Err", p_0 = "invalid UTF-8 string" })
        end
        local len = #src
        local pos = 1

        local function skipWs()
            if pos <= len then
                local b = string.byte(src, pos)
                if b == 32 or b == 9 or b == 10 or b == 13 then
                    local nxt = string.find(src, "[^ \t\r\n]", pos + 1)
                    pos = if nxt ~= nil then nxt else (len + 1)
                end
            end
        end

        local function parseHex4(): number?
            if pos + 3 > len then return nil end
            local sub = string.sub(src, pos, pos + 3)
            if not string.match(sub, "^[0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F]$") then
                return nil
            end
            pos += 4
            return tonumber(sub, 16)
        end

        local function parseString(): (boolean, any)
            pos += 1 -- skip opening '"'
            local q = string.find(src, '[%z\1-\31"\\]', pos)
            if q == nil then return false, "unterminated string" end
            local b = string.byte(src, q)
            if b == 34 then
                local s = string.sub(src, pos, q - 1)
                pos = q + 1
                return true, s
            end
            local out: {string} = {}
            if q > pos then
                table.insert(out, string.sub(src, pos, q - 1))
            end
            pos = q
            while pos <= len do
                local cb = string.byte(src, pos)
                if cb == 34 then
                    pos += 1
                    return true, table.concat(out)
                elseif cb == 92 then
                    pos += 1
                    if pos > len then return false, "unterminated string escape" end
                    local e = string.sub(src, pos, pos)
                    pos += 1
                    if e == '"' then table.insert(out, '"')
                    elseif e == '\\' then table.insert(out, '\\')
                    elseif e == '/' then table.insert(out, '/')
                    elseif e == 'b' then table.insert(out, '\b')
                    elseif e == 'f' then table.insert(out, '\f')
                    elseif e == 'n' then table.insert(out, '\n')
                    elseif e == 'r' then table.insert(out, '\r')
                    elseif e == 't' then table.insert(out, '\t')
                    elseif e == 'u' then
                        local code = parseHex4()
                        if code == nil then return false, "invalid unicode escape" end
                        if code >= 0xD800 and code <= 0xDBFF then
                            if string.sub(src, pos, pos + 1) ~= "\\u" then
                                return false, "missing low surrogate"
                            end
                            pos += 2
                            local low = parseHex4()
                            if low == nil or low < 0xDC00 or low > 0xDFFF then
                                return false, "invalid low surrogate"
                            end
                            code = 0x10000 + (code - 0xD800) * 0x400 + (low - 0xDC00)
                        elseif code >= 0xDC00 and code <= 0xDFFF then
                            return false, "unexpected low surrogate"
                        end
                        table.insert(out, utf8.char(code))
                    else
                        return false, "invalid string escape"
                    end
                elseif cb < 0x20 then
                    return false, "unescaped control character in string"
                else
                    local nxt = string.find(src, '[%z\1-\31"\\]', pos)
                    if nxt == nil then return false, "unterminated string" end
                    if nxt > pos then
                        table.insert(out, string.sub(src, pos, nxt - 1))
                    end
                    pos = nxt
                end
            end
            return false, "unterminated string"
        end

        local function parseNumber(): (boolean, any)
            local startPos = pos
            local neg = false
            if string.byte(src, pos) == 45 then
                neg = true
                pos += 1
            end
            if pos > len then return false, "invalid number" end
            local d = string.byte(src, pos)
            local acc = 0
            local digits = 0
            if d == 48 then
                pos += 1
                digits = 1
            elseif d >= 49 and d <= 57 then
                acc = d - 48
                digits = 1
                pos += 1
                while pos <= len do
                    local c = string.byte(src, pos)
                    if c >= 48 and c <= 57 then
                        acc = acc * 10 + (c - 48)
                        digits += 1
                        pos += 1
                    else
                        break
                    end
                end
            else
                return false, "invalid number"
            end
            local isFloat = false
            if pos <= len and string.byte(src, pos) == 46 then
                isFloat = true
                pos += 1
                local fracStart = pos
                while pos <= len do
                    local c = string.byte(src, pos)
                    if c >= 48 and c <= 57 then pos += 1 else break end
                end
                if pos == fracStart then return false, "invalid fraction in number" end
            end
            if pos <= len then
                local e = string.byte(src, pos)
                if e == 101 or e == 69 then
                    isFloat = true
                    pos += 1
                    if pos <= len then
                        local sign = string.byte(src, pos)
                        if sign == 43 or sign == 45 then pos += 1 end
                    end
                    local expStart = pos
                    while pos <= len do
                        local c = string.byte(src, pos)
                        if c >= 48 and c <= 57 then pos += 1 else break end
                    end
                    if pos == expStart then return false, "invalid exponent in number" end
                end
            end
            if not isFloat and digits <= 15 then
                return true, if neg then (if acc == 0 then 0 else -acc) else acc
            end
            local n = tonumber(string.sub(src, startPos, pos - 1))
            if n == nil or math.abs(n) == math.huge or n ~= n then
                return false, "non-finite number"
            end
            return true, n
        end

        local skipValue: (number) -> (boolean, any)
        skipValue = function(depth: number): (boolean, any)
            if depth > 64 then return false, "JSON nesting exceeds maximum depth" end
            skipWs()
            if pos > len then return false, "unexpected end of JSON" end
            local b = string.byte(src, pos)
            if b == 34 then
                local ok, err = parseString()
                return ok, err
            elseif b == 123 then
                pos += 1
                skipWs()
                if pos <= len and string.byte(src, pos) == 125 then
                    pos += 1
                    return true, nil
                end
                while true do
                    skipWs()
                    if pos > len or string.byte(src, pos) ~= 34 then
                        return false, "expected object key string"
                    end
                    local okK, errK = parseString()
                    if not okK then return false, errK end
                    skipWs()
                    if pos > len or string.byte(src, pos) ~= 58 then
                        return false, "expected ':' after object key"
                    end
                    pos += 1
                    local okV, errV = skipValue(depth + 1)
                    if not okV then return false, errV end
                    skipWs()
                    if pos > len then return false, "unterminated object" end
                    local sep = string.byte(src, pos)
                    if sep == 125 then
                        pos += 1
                        return true, nil
                    elseif sep == 44 then
                        pos += 1
                    else
                        return false, "expected ',' or '}' in object"
                    end
                end
            elseif b == 91 then
                pos += 1
                skipWs()
                if pos <= len and string.byte(src, pos) == 93 then
                    pos += 1
                    return true, nil
                end
                while true do
                    local okV, errV = skipValue(depth + 1)
                    if not okV then return false, errV end
                    skipWs()
                    if pos > len then return false, "unterminated array" end
                    local sep = string.byte(src, pos)
                    if sep == 93 then
                        pos += 1
                        return true, nil
                    elseif sep == 44 then
                        pos += 1
                    else
                        return false, "expected ',' or ']' in array"
                    end
                end
            elseif b == 116 and string.sub(src, pos, pos + 3) == "true" then
                pos += 4
                return true, nil
            elseif b == 102 and string.sub(src, pos, pos + 4) == "false" then
                pos += 5
                return true, nil
            elseif b == 110 and string.sub(src, pos, pos + 3) == "null" then
                pos += 4
                return true, nil
            elseif b == 45 or (b >= 48 and b <= 57) then
                local ok, err = parseNumber()
                return ok, err
            end
            return false, "unexpected token in JSON"
        end

        local parseRaw: (number) -> (boolean, any)
        parseRaw = function(depth: number): (boolean, any)
            if depth > 64 then return false, "JSON nesting exceeds maximum depth" end
            skipWs()
            if pos > len then return false, "unexpected end of JSON" end
            local b = string.byte(src, pos)
            if b == 34 then
                return parseString()
            elseif b == 123 then
                pos += 1
                skipWs()
                local entries: {[string]: any} = {}
                if pos <= len and string.byte(src, pos) == 125 then
                    pos += 1
                    return true, { __json_obj = true, entries = entries }
                end
                while true do
                    skipWs()
                    if pos > len or string.byte(src, pos) ~= 34 then
                        return false, "expected object key string"
                    end
                    local okK, key = parseString()
                    if not okK then return false, key end
                    skipWs()
                    if pos > len or string.byte(src, pos) ~= 58 then
                        return false, "expected ':' after object key"
                    end
                    pos += 1
                    local okV, val = parseRaw(depth + 1)
                    if not okV then return false, val end
                    entries[key] = val
                    skipWs()
                    if pos > len then return false, "unterminated object" end
                    local sep = string.byte(src, pos)
                    if sep == 125 then
                        pos += 1
                        return true, { __json_obj = true, entries = entries }
                    elseif sep == 44 then
                        pos += 1
                    else
                        return false, "expected ',' or '}' in object"
                    end
                end
            elseif b == 91 then
                pos += 1
                skipWs()
                local items: {any} = {}
                if pos <= len and string.byte(src, pos) == 93 then
                    pos += 1
                    return true, { __json_arr = true, items = items }
                end
                while true do
                    local okV, val = parseRaw(depth + 1)
                    if not okV then return false, val end
                    table.insert(items, val)
                    skipWs()
                    if pos > len then return false, "unterminated array" end
                    local sep = string.byte(src, pos)
                    if sep == 93 then
                        pos += 1
                        return true, { __json_arr = true, items = items }
                    elseif sep == 44 then
                        pos += 1
                    else
                        return false, "expected ',' or ']' in array"
                    end
                end
            elseif b == 116 and string.sub(src, pos, pos + 3) == "true" then
                pos += 4
                return true, true
            elseif b == 102 and string.sub(src, pos, pos + 4) == "false" then
                pos += 5
                return true, false
            elseif b == 110 and string.sub(src, pos, pos + 3) == "null" then
                pos += 4
                return true, JSON_NULL
            elseif b == 45 or (b >= 48 and b <= 57) then
                return parseNumber()
            end
            return false, "unexpected token in JSON"
        end

        local coerce: (any, any) -> (boolean, any)
        coerce = function(raw: any, schema: any): (boolean, any)
            local k = schema.k
            if k == "opt" then
                if raw == nil or raw == JSON_NULL then return true, nil end
                return coerce(raw, schema.inner)
            elseif k == "bool" then
                if type(raw) ~= "boolean" then return false, "expected boolean" end
                return true, raw
            elseif k == "int" then
                if type(raw) ~= "number" or raw % 1 ~= 0 or math.abs(raw) > MAX_INT then
                    return false, "expected exact int"
                end
                return true, if raw == 0 then 0 else raw
            elseif k == "u32" then
                if type(raw) ~= "number" or raw % 1 ~= 0 or raw < 0 or raw > 4294967295 then
                    return false, "expected u32"
                end
                return true, if raw == 0 then 0 else raw
            elseif k == "i32" then
                if type(raw) ~= "number" or raw % 1 ~= 0 or raw < -2147483648 or raw > 2147483647 then
                    return false, "expected i32"
                end
                return true, if raw == 0 then 0 else raw
            elseif k == "number" then
                if type(raw) ~= "number" or math.abs(raw) == math.huge or raw ~= raw then
                    return false, "expected finite number"
                end
                return true, if raw == 0 then 0 else raw
            elseif k == "refined" then
                if type(raw) ~= "number" or math.abs(raw) == math.huge or raw ~= raw then
                    return false, "expected finite number"
                end
                if raw < schema.lo or raw > schema.hi then
                    return false, "number outside refinement bounds"
                end
                return true, if raw == 0 then 0 else raw
            elseif k == "string" then
                if type(raw) ~= "string" then return false, "expected string" end
                return true, raw
            elseif k == "arr" then
                if type(raw) ~= "table" or not raw.__json_arr then
                    return false, "expected JSON array"
                end
                local out: {any} = {}
                for i, item in raw.items do
                    local ok, v = coerce(item, schema.item)
                    if not ok then return false, v end
                    out[i] = if v == nil and presentNone ~= nil then presentNone else v
                end
                return true, table.freeze(out)
            elseif k == "map" then
                if type(raw) ~= "table" or not raw.__json_obj then
                    return false, "expected JSON object for Map"
                end
                local out: {[string]: any} = {}
                local count = 0
                for key, item in raw.entries do
                    local ok, v = coerce(item, schema.val)
                    if not ok then return false, v end
                    if out[key] == nil then count += 1 end
                    out[key] = if v == nil then presentNone else v
                end
                mapSizes[out] = count
                return true, sealFn(schema.id, out)
            elseif k == "rec" then
                if type(raw) ~= "table" or not raw.__json_obj then
                    return false, "expected JSON object for record"
                end
                local entries = raw.entries
                local out: {[string]: any} = {}
                for _, field in schema.fields do
                    local rv = entries[field.name]
                    if rv == nil or rv == JSON_NULL then
                        if field.opt then
                            out[field.key] = nil
                        else
                            return false, "missing required field '" .. field.name .. "'"
                        end
                    else
                        local ok, v = coerce(rv, field.schema)
                        if not ok then return false, "field '" .. field.name .. "': " .. v end
                        out[field.key] = v
                    end
                end
                return true, sealFn(schema.id, out)
            elseif k == "enum" then
                if type(raw) ~= "table" or not raw.__json_obj then
                    return false, "expected JSON object for enum"
                end
                local entries = raw.entries
                local tag = entries.tag
                if type(tag) ~= "string" then
                    return false, "expected string 'tag' for enum"
                end
                local variant = schema.variants[tag]
                if variant == nil then
                    return false, "unknown enum variant '" .. tag .. "'"
                end
                local out: {[string]: any} = { tag = tag }
                if #variant > 0 then
                    local fieldsObj = entries.fields
                    if type(fieldsObj) ~= "table" or not fieldsObj.__json_obj then
                        return false, "expected 'fields' object for enum variant '" .. tag .. "'"
                    end
                    local fEntries = fieldsObj.entries
                    for _, field in variant do
                        local rv = fEntries[field.name]
                        if rv == nil or rv == JSON_NULL then
                            if field.opt then
                                out[field.slot] = nil
                            else
                                return false, "missing enum field '" .. field.name .. "'"
                            end
                        else
                            local ok, v = coerce(rv, field.schema)
                            if not ok then return false, "enum field '" .. field.name .. "': " .. v end
                            out[field.slot] = v
                        end
                    end
                end
                return true, sealFn(schema.id, out)
            end
            return false, "unsupported JSON schema kind"
        end

        local syntaxErr = false
        local parseTyped: (any, number) -> (boolean, any)
        parseTyped = function(schema: any, depth: number): (boolean, any)
            if depth > 64 then return false, "JSON nesting exceeds maximum depth" end
            skipWs()
            if pos > len then return false, "unexpected end of JSON" end
            local k = schema.k
            local b = string.byte(src, pos)
            if k == "opt" then
                if b == 110 and string.sub(src, pos, pos + 3) == "null" then
                    pos += 4
                    return true, nil
                end
                return parseTyped(schema.inner, depth)
            elseif k == "bool" then
                if b == 116 and string.sub(src, pos, pos + 3) == "true" then
                    pos += 4
                    return true, true
                elseif b == 102 and string.sub(src, pos, pos + 4) == "false" then
                    pos += 5
                    return true, false
                end
                return false, "expected boolean"
            elseif k == "int" then
                if b ~= 45 and (b < 48 or b > 57) then return false, "expected exact int" end
                local ok, n = parseNumber()
                if not ok then return false, n end
                if n % 1 ~= 0 or math.abs(n) > MAX_INT then return false, "expected exact int" end
                return true, if n == 0 then 0 else n
            elseif k == "u32" then
                if b ~= 45 and (b < 48 or b > 57) then return false, "expected u32" end
                local ok, n = parseNumber()
                if not ok then return false, n end
                if n % 1 ~= 0 or n < 0 or n > 4294967295 then return false, "expected u32" end
                return true, if n == 0 then 0 else n
            elseif k == "i32" then
                if b ~= 45 and (b < 48 or b > 57) then return false, "expected i32" end
                local ok, n = parseNumber()
                if not ok then return false, n end
                if n % 1 ~= 0 or n < -2147483648 or n > 2147483647 then return false, "expected i32" end
                return true, if n == 0 then 0 else n
            elseif k == "number" then
                if b ~= 45 and (b < 48 or b > 57) then return false, "expected finite number" end
                local ok, n = parseNumber()
                if not ok then return false, n end
                return true, if n == 0 then 0 else n
            elseif k == "refined" then
                if b ~= 45 and (b < 48 or b > 57) then return false, "expected finite number" end
                local ok, n = parseNumber()
                if not ok then return false, n end
                if n < schema.lo or n > schema.hi then return false, "number outside refinement bounds" end
                return true, if n == 0 then 0 else n
            elseif k == "string" then
                if b ~= 34 then return false, "expected string" end
                return parseString()
            elseif k == "arr" then
                if b ~= 91 then return false, "expected JSON array" end
                pos += 1
                skipWs()
                local out: {any} = {}
                if pos <= len and string.byte(src, pos) == 93 then
                    pos += 1
                    return true, table.freeze(out)
                end
                local itemSchema = schema.item
                local idx = 0
                while true do
                    local okV, v = parseTyped(itemSchema, depth + 1)
                    if not okV then return false, v end
                    idx += 1
                    out[idx] = if v == nil and presentNone ~= nil then presentNone else v
                    skipWs()
                    if pos > len then return false, "unterminated array" end
                    local sep = string.byte(src, pos)
                    if sep == 93 then
                        pos += 1
                        return true, table.freeze(out)
                    elseif sep == 44 then
                        pos += 1
                    else
                        return false, "expected ',' or ']' in array"
                    end
                end
            elseif k == "map" then
                if b ~= 123 then return false, "expected JSON object for Map" end
                local objStart = pos
                pos += 1
                skipWs()
                local out: {[string]: any} = {}
                local count = 0
                if pos <= len and string.byte(src, pos) == 125 then
                    pos += 1
                    mapSizes[out] = 0
                    return true, sealFn(schema.id, out)
                end
                local valSchema = schema.val
                while true do
                    skipWs()
                    if pos > len or string.byte(src, pos) ~= 34 then
                        return false, "expected object key string"
                    end
                    local okK, key = parseString()
                    if not okK then return false, key end
                    skipWs()
                    if pos > len or string.byte(src, pos) ~= 58 then
                        return false, "expected ':' after object key"
                    end
                    pos += 1
                    local okV, v = parseTyped(valSchema, depth + 1)
                    if not okV then
                        if syntaxErr then return false, v end
                        pos = objStart
                        local okR, rawObj = parseRaw(depth)
                        if not okR then
                            syntaxErr = true
                            return false, rawObj
                        end
                        return coerce(rawObj, schema)
                    end
                    if out[key] == nil then count += 1 end
                    out[key] = if v == nil then presentNone else v
                    skipWs()
                    if pos > len then return false, "unterminated object" end
                    local sep = string.byte(src, pos)
                    if sep == 125 then
                        pos += 1
                        mapSizes[out] = count
                        return true, sealFn(schema.id, out)
                    elseif sep == 44 then
                        pos += 1
                    else
                        return false, "expected ',' or '}' in object"
                    end
                end
            elseif k == "rec" then
                if b ~= 123 then return false, "expected JSON object for record" end
                local objStart = pos
                pos += 1
                skipWs()
                local fields = schema.fields
                local byName = schema._byName
                if byName == nil then
                    byName = {}
                    for i = 1, #fields do
                        local f = fields[i]
                        byName[f.name] = f
                    end
                    schema._byName = byName
                end
                local out: {[string]: any} = {}
                if pos <= len and string.byte(src, pos) == 125 then
                    pos += 1
                else
                    while true do
                        skipWs()
                        if pos > len or string.byte(src, pos) ~= 34 then
                            return false, "expected object key string"
                        end
                        local okK, key = parseString()
                        if not okK then return false, key end
                        skipWs()
                        if pos > len or string.byte(src, pos) ~= 58 then
                            return false, "expected ':' after object key"
                        end
                        pos += 1
                        local field = byName[key]
                        if field == nil then
                            local okS, errS = skipValue(depth + 1)
                            if not okS then return false, errS end
                        else
                            skipWs()
                            if pos <= len and string.byte(src, pos) == 110 and string.sub(src, pos, pos + 3) == "null" then
                                if depth + 1 > 64 then
                                    return false, "JSON nesting exceeds maximum depth"
                                end
                                pos += 4
                                out[field.key] = nil
                            else
                                local okV, v = parseTyped(field.schema, depth + 1)
                                if not okV then
                                    if syntaxErr then return false, "field '" .. field.name .. "': " .. v end
                                    pos = objStart
                                    local okR, rawObj = parseRaw(depth)
                                    if not okR then
                                        syntaxErr = true
                                        return false, rawObj
                                    end
                                    return coerce(rawObj, schema)
                                end
                                out[field.key] = v
                            end
                        end
                        skipWs()
                        if pos > len then return false, "unterminated object" end
                        local sep = string.byte(src, pos)
                        if sep == 125 then
                            pos += 1
                            break
                        elseif sep == 44 then
                            pos += 1
                        else
                            return false, "expected ',' or '}' in object"
                        end
                    end
                end
                for i = 1, #fields do
                    local field = fields[i]
                    if not field.opt and out[field.key] == nil then
                        return false, "missing required field '" .. field.name .. "'"
                    end
                end
                return true, sealFn(schema.id, out)
            elseif k == "enum" then
                local okR, raw = parseRaw(depth)
                if not okR then return false, raw end
                return coerce(raw, schema)
            end
            return false, "unsupported JSON schema kind"
        end

        local okV, val = parseTyped(rootSchema, 0)
        if not okV then
            return sealFn(resId, { tag = "Err", p_0 = val })
        end
        skipWs()
        if pos <= len then
            return sealFn(resId, { tag = "Err", p_0 = "trailing characters after JSON value" })
        end
        return sealFn(resId, { tag = "Ok", p_0 = val })
    end

    return { encode = encode, decode = decode }
end
