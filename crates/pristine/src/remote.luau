-- Check UTF-8 directly in the engine buffer. readstring would allocate before preflight.
local function wire_utf8(data: buffer, pos: number, stop: number)
    while pos < stop do
        local first = buffer.readu8(data, pos)
        pos += 1
        if first >= 128 then
            assert(first >= 194 and first <= 244, "utf8")
            local extra = if first < 224 then 1 elseif first < 240 then 2 else 3
            assert(pos + extra <= stop, "utf8")
            local second = buffer.readu8(data, pos)
            assert((first ~= 224 or second >= 160) and (first ~= 237 or second < 160)
                and (first ~= 240 or second >= 144) and (first ~= 244 or second < 144), "utf8")
            for _ = 1, extra do
                local b = buffer.readu8(data, pos)
                assert(b >= 128 and b < 192, "utf8")
                pos += 1
            end
        end
    end
end

local function wire_codec(schema: any, bytes: number, depth: number, elements: number)
    -- Same traversal measures, writes, validates or constructs. Only the final
    -- decode pass may create a request value, after checking the whole frame.
    local function walk(data: buffer?, input: any, reading: boolean, build: boolean): (number, any)
        local pos, left = 0, elements
        local stop = if data then buffer.len(data) else bytes
        local function reserve(n: number): number
            local start = pos
            pos += n
            assert(pos <= stop, "bytes")
            return start
        end
        local function charge(n: number)
            assert(n <= left, "elements")
            left -= n
        end
        local function length(n: number): number
            local at = reserve(4)
            if reading then return buffer.readu32(data :: buffer, at) end
            assert(n <= 4294967295, "length")
            if data then buffer.writeu32(data, at, n) end
            return n
        end
        local function byte(n: number): number
            local at = reserve(1)
            if reading then return buffer.readu8(data :: buffer, at) end
            if data then buffer.writeu8(data, at, n) end
            return n
        end
        local function before(a: any, b: any): boolean
            if type(a) == "boolean" then return not a and b end
            return a < b
        end
        -- Compare UTF-8 bytes directly on preflight, without constructing keys.
        local function textBefore(a: number, b: number): boolean
            local buf = data :: buffer
            local n, m = buffer.readu32(buf,a), buffer.readu32(buf,b)
            for i = 1, math.min(n,m) do
                local x,y = buffer.readu8(buf,a+3+i), buffer.readu8(buf,b+3+i)
                if x ~= y then return x < y end
            end
            return n < m
        end
        local function visit(s: any, v: any, level: number): any
            local k = s.kind
            if k == "unit" then
                assert(byte(0) == 0, "unit")
                if not reading then assert(v == true, "unit") end
                return true
            elseif k == "option" then
                assert(level <= depth, "depth")
                local present = byte(if v == nil then 0 else 1)
                assert(present <= 1, "option")
                if present == 0 then return nil end
                charge(1)
                if not reading and s.boxed then
                    assert(type(v) == "table" and getmetatable(v) == nil,"boxed option")
                    v = rawget(v,"p_0")
                end
                local inner = visit(s.item, v, level+1)
                if build and s.boxed then return seal(s.id,{p_0=inner}) end
                return inner
            elseif k == "map" then
                assert(level <= depth, "depth")
                if reading then
                    local n = length(0)
                    charge(2*n)
                    local result: any = if build then {} else nil
                    local prev: any = nil
                    local prevStart = 0
                    for i = 1, n do
                        local start = pos
                        local key = visit(s.key,nil,level+1)
                        if i > 1 then
                            if s.key.kind == "string" or s.key.kind == "bytes" then assert(textBefore(prevStart,start),"map key order")
                            else assert(before(prev,key),"map key order") end
                        end
                        prev,prevStart = key,start
                        local item = visit(s.item,nil,level+1)
                        if build then result[key] = if item == nil then s.none else item end
                    end
                    if build then return s.finish(result,n) end
                else
                    assert(type(v) == "table" and getmetatable(v) == nil,"map")
                    local keys: {any} = {}
                    for key in next,v do
                        charge(2)
                        table.insert(keys,key)
                    end
                    table.sort(keys,before)
                    length(#keys)
                    for _,key in keys do
                        visit(s.key,key,level+1)
                        local item = rawget(v,key)
                        visit(s.item,if item == s.none then nil else item,level+1)
                    end
                end
                return nil
            elseif k == "enum" or k == "result" then
                assert(level <= depth,"depth")
                local index = 0
                if not reading then
                    assert(type(v) == "table" and getmetatable(v) == nil,"variant")
                    for i, arm in s.variants do
                        if arm.tag == rawget(v,"tag") then index=i; break end
                    end
                    assert(index > 0,"variant")
                end
                index = 1 + (if k == "enum" then length(index-1) else byte(index-1))
                local arm = assert(s.variants[index],"variant")
                charge(#arm.fields)
                local result: any = if build then {tag=arm.tag} else nil
                for _,field in arm.fields do
                    local child = visit(field.schema,if reading then nil else rawget(v,field.key),level+1)
                    if build then result[field.key]=child end
                end
                if build then return seal(s.id,result) end
                return nil
            elseif k == "record" or k == "array" then
                assert(level <= depth, "depth")
                if not reading then assert(type(v) == "table" and getmetatable(v) == nil, "table") end
                if k == "record" then
                    charge(#s.fields)
                    local result: any = if build then {} else nil
                    for _, field in s.fields do
                        local child = visit(field.schema, if reading then nil else rawget(v, field.key), level+1)
                        if build then result[field.key] = child end
                    end
                    if build then return seal(s.id, result) end
                else
                    local n = length(if reading then 0 else rawlen(v))
                    charge(n)
                    if not reading then
                        local count = 0
                        for key in next, v do
                            count += 1
                            assert(count <= n and type(key) == "number" and key%1 == 0 and key >= 1 and key <= n, "array")
                        end
                        assert(count == n, "array")
                    end
                    local result: any = if build then table.create(n) else nil
                    for i = 1, n do
                        local elem = if reading then nil else rawget(v, i)
                        if not reading and s.none ~= nil and elem == s.none then elem = nil end
                        local child = visit(s.item, elem, level+1)
                        if build then result[i] = if child == nil and s.none ~= nil then s.none else child end
                    end
                    if build then return table.freeze(result) end
                end
                return nil
            elseif k == "string" then
                if not reading then assert(type(v) == "string", "string") end
                local n = length(if reading then 0 else #v)
                local at = reserve(n)
                if reading then
                    if build then return buffer.readstring(data :: buffer, at, n) end
                    wire_utf8(data :: buffer, at, at+n)
                else
                    assert(utf8.len(v) ~= nil, "utf8")
                    if data then buffer.writestring(data, at, v) end
                end
                return nil
            elseif k == "bytes" then
                if not reading then assert(type(v) == "string", "bytes") end
                local n = length(if reading then 0 else #v)
                local at = reserve(n)
                if reading then
                    if build then return buffer.readstring(data :: buffer, at, n) end
                elseif data then
                    buffer.writestring(data, at, v)
                end
                return nil
            elseif k == "vector3" then
                local at = reserve(24)
                if reading then
                    local buf = data :: buffer
                    local x, y, z = buffer.readf64(buf, at), buffer.readf64(buf, at + 8), buffer.readf64(buf, at + 16)
                    assert(math.abs(x) < math.huge and math.abs(y) < math.huge and math.abs(z) < math.huge, "vector3")
                    if build then return wire_spatial.freeze(wire_spatial.vector(x, y, z)) end
                else
                    assert(wire_spatial.valid(v, "Vector3"), "vector3")
                    if data then
                        buffer.writef64(data, at, v[1])
                        buffer.writef64(data, at + 8, v[2])
                        buffer.writef64(data, at + 16, v[3])
                    end
                end
                return nil
            elseif k == "cframe" then
                local at = reserve(96)
                if reading then
                    local buf = data :: buffer
                    local c1, c2, c3 = buffer.readf64(buf, at), buffer.readf64(buf, at + 8), buffer.readf64(buf, at + 16)
                    local x, y, z = buffer.readf64(buf, at + 24), buffer.readf64(buf, at + 32), buffer.readf64(buf, at + 40)
                    local u, v2, w = buffer.readf64(buf, at + 48), buffer.readf64(buf, at + 56), buffer.readf64(buf, at + 64)
                    local i, j, k2 = buffer.readf64(buf, at + 72), buffer.readf64(buf, at + 80), buffer.readf64(buf, at + 88)
                    assert(math.abs(c1) < math.huge and math.abs(c2) < math.huge and math.abs(c3) < math.huge
                        and math.abs(x) < math.huge and math.abs(y) < math.huge and math.abs(z) < math.huge
                        and math.abs(u) < math.huge and math.abs(v2) < math.huge and math.abs(w) < math.huge
                        and math.abs(i) < math.huge and math.abs(j) < math.huge and math.abs(k2) < math.huge, "cframe")
                    assert(math.abs(x*x+y*y+z*z-1)<=1e-4 and math.abs(u*u+v2*v2+w*w-1)<=1e-4
                        and math.abs(i*i+j*j+k2*k2-1)<=1e-4
                        and math.abs(x*u+y*v2+z*w)<=1e-4 and math.abs(x*i+y*j+z*k2)<=1e-4 and math.abs(u*i+v2*j+w*k2)<=1e-4
                        and math.abs((y*w-z*v2)*i+(z*u-x*w)*j+(x*v2-y*u)*k2-1)<=1e-4, "cframe")
                    if build then return wire_spatial.literal("CFrame", {c1, c2, c3, x, y, z, u, v2, w, i, j, k2}) end
                else
                    assert(wire_spatial.valid(v, "CFrame"), "cframe")
                    if data then
                        for idx = 1, 12 do
                            buffer.writef64(data, at + (idx - 1) * 8, v[idx])
                        end
                    end
                end
                return nil
            elseif k == "color3" then
                local at = reserve(3)
                if reading then
                    local buf = data :: buffer
                    local r, g, b = buffer.readu8(buf, at), buffer.readu8(buf, at + 1), buffer.readu8(buf, at + 2)
                    if build then return wire_spatial.rgb(r, g, b) end
                else
                    assert(wire_spatial.valid(v, "Color3"), "color3")
                    if data then
                        buffer.writeu8(data, at, v[1])
                        buffer.writeu8(data, at + 1, v[2])
                        buffer.writeu8(data, at + 2, v[3])
                    end
                end
                return nil
            elseif k == "vector2" then
                local at = reserve(16)
                if reading then
                    local buf = data :: buffer
                    local x, y = buffer.readf64(buf, at), buffer.readf64(buf, at + 8)
                    assert(math.abs(x) <= 3.4028234663852886e38 and math.abs(y) <= 3.4028234663852886e38, "vector2")
                    if build then return wire_spatial.vector2(x, y) end
                else
                    assert(wire_spatial.valid(v, "Vector2"), "vector2")
                    if data then
                        buffer.writef64(data, at, v[1])
                        buffer.writef64(data, at + 8, v[2])
                    end
                end
                return nil
            elseif k == "udim" then
                local at = reserve(12)
                if reading then
                    local buf = data :: buffer
                    local sc, off = buffer.readf64(buf, at), buffer.readi32(buf, at + 8)
                    assert(math.abs(sc) <= 3.4028234663852886e38, "udim")
                    if build then return wire_spatial.udim(sc, off) end
                else
                    assert(wire_spatial.valid(v, "UDim"), "udim")
                    if data then
                        buffer.writef64(data, at, v[1])
                        buffer.writei32(data, at + 8, v[2])
                    end
                end
                return nil
            elseif k == "udim2" then
                local at = reserve(24)
                if reading then
                    local buf = data :: buffer
                    local xs, xo = buffer.readf64(buf, at), buffer.readi32(buf, at + 8)
                    local ys, yo = buffer.readf64(buf, at + 12), buffer.readi32(buf, at + 20)
                    assert(math.abs(xs) <= 3.4028234663852886e38 and math.abs(ys) <= 3.4028234663852886e38, "udim2")
                    if build then return wire_spatial.udim2(xs, xo, ys, yo) end
                else
                    assert(wire_spatial.valid(v, "UDim2"), "udim2")
                    if data then
                        buffer.writef64(data, at, v[1])
                        buffer.writei32(data, at + 8, v[2])
                        buffer.writef64(data, at + 12, v[3])
                        buffer.writei32(data, at + 20, v[4])
                    end
                end
                return nil
            elseif k == "roblox_enum" then
                local at = reserve(4)
                if reading then
                    local code = buffer.readi32(data :: buffer, at)
                    assert(s.valid[code] == true, "enum")
                    if build then return wire_spatial.literal(s.family, {code}) end
                else
                    assert(wire_spatial.valid(v, s.family), "enum")
                    local code = v[1]
                    assert(s.valid[code] == true, "enum")
                    if data then buffer.writei32(data, at, code) end
                end
                return nil
            elseif k == "bool" then
                local at = reserve(1)
                if reading then
                    local b = buffer.readu8(data :: buffer, at)
                    assert(b <= 1, "bool")
                    return b == 1
                end
                assert(type(v) == "boolean", "bool")
                if data then buffer.writeu8(data, at, if v then 1 else 0) end
                return nil
            end
            local wide = k == "number" or k == "int"
            local at = reserve(if wide then 8 else 4)
            if reading then
                if wide then v = buffer.readf64(data :: buffer, at)
                elseif k == "i32" then v = buffer.readi32(data :: buffer, at)
                else v = buffer.readu32(data :: buffer, at) end
            end
            assert(type(v) == "number" and math.abs(v) < math.huge, "number")
            if k == "number" then
                assert(s.lo == nil or (v >= s.lo and v <= s.hi), "refinement")
            else
                local lo, hi = -9007199254740991, 9007199254740991
                if k == "i32" then lo, hi = -2147483648, 2147483647
                elseif k == "u32" then lo, hi = 0, 4294967295 end
                assert(v % 1 == 0 and v >= lo and v <= hi, "integer")
            end
            if k == "int" and v == 0 then
                assert(not reading or 1/v > 0, "integer")
                v = 0
            end
            if data and not reading then
                if wide then buffer.writef64(data, at, v)
                elseif k == "i32" then buffer.writei32(data, at, v)
                else buffer.writeu32(data, at, v) end
            end
            return v
        end
        local result = visit(schema, input, 1)
        if reading then assert(pos == stop, "trailing bytes") end
        return pos, result
    end
    return {
        encode = function(value: any): buffer
            local size = walk(nil, value, false, false)
            local data = buffer.create(size)
            walk(data, value, false, false)
            return data
        end,
        decode = function(data: buffer): any
            assert(typeof(data) == "buffer" and buffer.len(data) <= bytes, "bytes")
            walk(data, nil, true, false)
            local _, result = walk(data, nil, true, true)
            return result
        end,
    }
end
