local function newJsonCodec(sealFn: any, mapSizes: any, presentNone: any)
    local JSON_NULL: any = newproxy(false)
    local MAX_INT = 9007199254740991

    local escapes: {[string]: string} = {
        ['"'] = '\\"',
        ['\\'] = '\\\\',
        ['\b'] = '\\b',
        ['\f'] = '\\f',
        ['\n'] = '\\n',
        ['\r'] = '\\r',
        ['\t'] = '\\t',
    }

    local function escapeString(s: string): string
        local out: {string} = {'"'}
        local i = 1
        local n = #s
        while i <= n do
            local b = string.byte(s, i)
            local ch = string.sub(s, i, i)
            local esc = escapes[ch]
            if esc ~= nil then
                table.insert(out, esc)
            elseif b < 0x20 then
                table.insert(out, string.format("\\u%04x", b))
            else
                table.insert(out, ch)
            end
            i += 1
        end
        table.insert(out, '"')
        return table.concat(out)
    end

    local function encode(val: any, schema: any): string
        local k = schema.k
        if k == "opt" then
            if val == nil then return "null" end
            return encode(val, schema.inner)
        elseif k == "bool" then
            return if val then "true" else "false"
        elseif k == "int" or k == "u32" or k == "i32" then
            if val == 0 then return "0" end
            return string.format("%.0f", val)
        elseif k == "number" or k == "refined" then
            if val == 0 then return "0" end
            return string.format("%.17g", val)
        elseif k == "string" then
            return escapeString(val)
        elseif k == "arr" then
            local parts: {string} = {}
            for i = 1, #val do
                local v = val[i]
                if presentNone ~= nil and v == presentNone then v = nil end
                parts[i] = encode(v, schema.item)
            end
            return "[" .. table.concat(parts, ",") .. "]"
        elseif k == "map" then
            local keys: {string} = {}
            for key in val do
                table.insert(keys, key)
            end
            table.sort(keys)
            local parts: {string} = {}
            for i, key in keys do
                local v = val[key]
                if v == presentNone then v = nil end
                parts[i] = escapeString(key) .. ":" .. encode(v, schema.val)
            end
            return "{" .. table.concat(parts, ",") .. "}"
        elseif k == "rec" then
            local parts: {string} = {}
            for i, field in schema.fields do
                parts[i] = escapeString(field.name) .. ":" .. encode(val[field.key], field.schema)
            end
            return "{" .. table.concat(parts, ",") .. "}"
        elseif k == "enum" then
            local tag = val.tag
            local variant = schema.variants[tag]
            if #variant == 0 then
                return '{"tag":' .. escapeString(tag) .. '}'
            end
            local parts: {string} = {}
            for i, field in variant do
                parts[i] = escapeString(field.name) .. ":" .. encode(val[field.slot], field.schema)
            end
            return '{"tag":' .. escapeString(tag) .. ',"fields":{' .. table.concat(parts, ",") .. '}}'
        end
        error("unsupported JSON schema kind", 0)
    end

    local function parseJson(src: string): (boolean, any)
        if type(src) ~= "string" or utf8.len(src) == nil then
            return false, "invalid UTF-8 string"
        end
        local len = #src
        local pos = 1

        local function skipWs()
            while pos <= len do
                local b = string.byte(src, pos)
                if b == 32 or b == 9 or b == 10 or b == 13 then
                    pos += 1
                else
                    break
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
            pos += 1 -- skip opening quote
            local out: {string} = {}
            while pos <= len do
                local b = string.byte(src, pos)
                if b == 34 then -- '"'
                    pos += 1
                    return true, table.concat(out)
                elseif b == 92 then -- '\'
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
                elseif b < 0x20 then
                    return false, "unescaped control character in string"
                else
                    local startPos = pos
                    pos += 1
                    while pos <= len do
                        local nb = string.byte(src, pos)
                        if nb == 34 or nb == 92 or nb < 0x20 then break end
                        pos += 1
                    end
                    table.insert(out, string.sub(src, startPos, pos - 1))
                end
            end
            return false, "unterminated string"
        end

        local function parseNumber(): (boolean, any)
            local startPos = pos
            if string.byte(src, pos) == 45 then pos += 1 end -- '-'
            if pos > len then return false, "invalid number" end
            local d = string.byte(src, pos)
            if d == 48 then -- '0'
                pos += 1
            elseif d >= 49 and d <= 57 then
                pos += 1
                while pos <= len do
                    local c = string.byte(src, pos)
                    if c >= 48 and c <= 57 then pos += 1 else break end
                end
            else
                return false, "invalid number"
            end
            if pos <= len and string.byte(src, pos) == 46 then -- '.'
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
                if e == 101 or e == 69 then -- 'e' or 'E'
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
            local n = tonumber(string.sub(src, startPos, pos - 1))
            if n == nil or math.abs(n) == math.huge or n ~= n then
                return false, "non-finite number"
            end
            return true, n
        end

        local parseValue: (number) -> (boolean, any)
        parseValue = function(depth: number): (boolean, any)
            if depth > 64 then return false, "JSON nesting exceeds maximum depth" end
            skipWs()
            if pos > len then return false, "unexpected end of JSON" end
            local b = string.byte(src, pos)
            if b == 34 then -- '"'
                return parseString()
            elseif b == 123 then -- '{'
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
                    local okV, val = parseValue(depth + 1)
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
            elseif b == 91 then -- '['
                pos += 1
                skipWs()
                local items: {any} = {}
                if pos <= len and string.byte(src, pos) == 93 then
                    pos += 1
                    return true, { __json_arr = true, items = items }
                end
                while true do
                    local okV, val = parseValue(depth + 1)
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

        local ok, root = parseValue(0)
        if not ok then return false, root end
        skipWs()
        if pos <= len then return false, "trailing characters after JSON value" end
        return true, root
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
                out[key] = if v == nil then presentNone else v
                count += 1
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

    local function decode(src: string, schema: any, resId: number): any
        local ok, parsed = parseJson(src)
        if not ok then
            return sealFn(resId, { tag = "Err", p_0 = parsed })
        end
        local okV, val = coerce(parsed, schema)
        if not okV then
            return sealFn(resId, { tag = "Err", p_0 = val })
        end
        return sealFn(resId, { tag = "Ok", p_0 = val })
    end

    return { encode = encode, decode = decode }
end
