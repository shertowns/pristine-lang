-- Only the opt-in Roblox namespace passes native objects across this boundary.
-- No class, member name or conversion is taken from a user-controlled string.
local nativeApi: any = (function()
    local function valid(v: any, kind: string): boolean
        if kind == "Variant" then return type(v) == "table" and table.isfrozen(v) end
        if kind == "Tuple" then
            return type(v) == "table" and type(v.n) == "number" and v.n >= 0
                and v.n < math.huge and v.n == math.floor(v.n)
        end
        if kind == "Dictionary" or kind == "Array" or kind == "Map" then return type(v) == "table" end
        if kind == "Function" then return type(v) == "function" end
        local objectType: string = "Object"
        if typeof(v) == nativeType then return kind == nativeType or v:IsA(kind) end
        if typeof(v) == objectType then return v:IsA(kind) end
        return typeof(v) == kind
    end

    local function variant(v: any): any return table.freeze({value = v}) end
    local function fromNative(tag: string, v: any): any
        if string.sub(tag,1,1) == "?" then
            if v == nil then return nil end
            tag = string.sub(tag,2)
        end
        local prefix = string.sub(tag,1,1)
        local kind = string.sub(tag,2)
        if prefix == "@" then
            if kind == "Variant" then return variant(v) end
            assert(valid(v, kind), "expected native Roblox " .. kind)
            return v
        elseif prefix == "#" then
            assertType(v, "EnumItem", kind)
            local family = if kind == "Enum.Font" then "Font" else kind
            assert(v.EnumType == geometryTypes().Enum[family], "expected Enum." .. family)
            return importRobloxValue(v, kind, kind, true, spatialApi)
        elseif kind == "unit" then return true
        elseif kind == "bytes" then
            assert(type(v) == "string", "expected binary string")
            return v
        elseif kind == "Instances" then
            assert(type(v) == "table", "expected instance array")
            local out = table.create(#v)
            for i = 1, #v do
                assert(valid(v[i], "Instance"), "expected Roblox instance")
                out[i] = v[i]
            end
            return table.freeze(out)
        elseif kind == "NumberSequence" then
            local points = {}
            for _, p in v.Keypoints do
                table.insert(points, spatialApi.numberKeypoint(p.Time, p.Value, p.Envelope))
            end
            return spatialApi.numberSequence(points)
        elseif kind == "NumberSequenceKeypoint" then
            return spatialApi.numberKeypoint(v.Time, v.Value, v.Envelope)
        end
        return importRobloxValue(v, kind, kind, false, spatialApi)
    end
    local function toNative(tag: string, v: any): any
        if v == nil then return nil end
        if string.sub(tag,1,1) == "?" then tag = string.sub(tag,2) end
        local prefix, kind = string.sub(tag,1,1), string.sub(tag,2)
        if prefix == "@" then
            if kind == "Variant" then return v.value end
            return v
        elseif kind == "NumberSequenceKeypoint" then
            return geometryTypes().NumberSequenceKeypoint.new(v[1],v[2],v[3])
        elseif kind == "NumberSequence" then
            local types = geometryTypes()
            local points = {}
            for i = 1, #v, 3 do
                table.insert(points,types.NumberSequenceKeypoint.new(v[i],v[i+1],v[i+2]))
            end
            return types.NumberSequence.new(points)
        end
        return exportRobloxValue(kind,kind,prefix == "#",v,spatialApi)
    end
    local function decoded(kinds: {string}, ...: any): ...any
        local input = table.pack(...)
        local args: {any} = {}
        for i, t in kinds do
            if t == "@Tuple" then
                args[i] = table.pack(table.unpack(input,i,input.n))
            else
                args[i] = fromNative(t,input[i])
            end
        end
        return table.unpack(args,1,#kinds)
    end
    local installed: {[any]: {[string]: any}} = setmetatable({}, {__mode="k"}) :: any
    local function call(raw: any, name: string, result: any, ...: any): any
        if result == ":connection" then
            local connection = raw[name](raw, ...)
            assert(valid(connection, "RBXScriptConnection"), "expected native Roblox RBXScriptConnection")
            return function() connection:Disconnect() end
        end
        if result == "@Tuple" then return table.pack(raw[name](raw,...)) end
        if type(result) == "table" then
            local output = table.pack(raw[name](raw,...))
            local t: {[string]: any} = {}
            for i, kind in result do t["f_" .. (i-1)] = fromNative(kind,output[i]) end
            return t
        end
        return fromNative(result,raw[name](raw,...))
    end
    local function subscribe(signal: any, kinds: {string}, handler: any): () -> ()
        local active = true
        local connection = signal:Connect(function(...: any)
            if active then handler(decoded(kinds,...)) end
        end)
        return function()
            active = false
            connection:Disconnect()
        end
    end
    return {
        game = function(): any return fromNative("@DataModel", nativeGame()) end,
        new = function(class: string): any
            return fromNative("@" .. class, nativeNew(class))
        end,
        getService = function(class: string): any
            return fromNative("@" .. class, nativeGame():GetService(class))
        end,
        unpack = function(t: any): ...any return table.unpack(t, 1, t.n) end,
        valid = valid, toNative = toNative, variant = variant,
        cast = function(v: any, class: string): any
            if valid(v,class) then return v end
            return nil
        end,
        unbox = function(box: any, kind: string): any
            local ok, value = pcall(fromNative,kind,box.value)
            if ok then return value end
            return nil
        end,
        read = function(raw: any, name: string, tag: string): any
            return fromNative(tag,raw[name])
        end,
        write = function(raw: any, name: string, value: any): true
            raw[name] = value
            return true
        end,
        call = call,
        yielding = function(raw: any, name: string, result: any, ...: any): any
            local args = table.pack(...)
            return task_state.engine(function()
                return call(raw, name, result, table.unpack(args, 1, args.n))
            end, function(value: any)
                -- A cancelled task never reaches task_state.connection.
                if result == ":connection" then value() end
            end)
        end,
        callback = function(handler: any): any
            return function(...: any): ...any
                local output = handler(table.pack(...))
                return table.unpack(output, 1, output.n)
            end
        end,
        signal = function(signal: any, handler: any): () -> ()
            return subscribe(signal, {"@Tuple"}, handler)
        end,
        connect = function(raw: any, name: string, kinds: {string}, handler: any): () -> ()
            return subscribe(raw[name], kinds, handler)
        end,
        install = function(raw: any, name: string, kinds: {string}, result: any, handler: any): () -> ()
            local function invoke(...: any): ...any
                local v = handler(decoded(kinds,...))
                if result == "@Tuple" then return table.unpack(v,1,v.n) end
                if result == ":unit" then return end
                if type(result) == "table" then
                    local values: {any} = {}
                    for i, t in result do values[i] = toNative(t, v["f_" .. (i-1)]) end
                    return table.unpack(values, 1, #result)
                end
                return toNative(result,v)
            end
            raw[name] = invoke
            local slots = installed[raw]
            if not slots then slots = {}; installed[raw] = slots end
            slots[name] = invoke
            return function()
                if slots[name] == invoke then
                    raw[name] = nil
                    slots[name] = nil
                end
            end
        end,
        array = function(...: any): {any}
            local values: {any} = {...}
            for i = 1,select("#", ...) do
                assert(values[i] ~= nil, "Roblox.array cannot contain nil. Use Roblox.tuple to preserve nil slots")
            end
            return values
        end,
        dictionary = function(...: any): any
            local pairs = table.pack(...)
            local out: {[string]: any} = {}
            for i = 1,pairs.n,2 do out[pairs[i]] = pairs[i+1] end
            return out
        end,
    }
end)()
