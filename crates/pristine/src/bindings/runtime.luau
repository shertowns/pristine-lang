-- Only the opt-in Roblox namespace passes native objects across this boundary.
-- No class, member name or conversion is taken from a user-controlled string.
local nativeApi: any = (function()
    local function live(raw: any): any
        assert(not disposed[raw], "native Roblox instance was destroyed")
        return raw
    end
    local function valid(v: any, kind: string): boolean
        if kind == "Variant" then return type(v) == "table" and getmetatable(v) == nil and table.isfrozen(v) end
        if kind == "Tuple" then
            return type(v) == "table" and getmetatable(v) == nil and type(v.n) == "number" and v.n >= 0
                and v.n < math.huge and v.n == math.floor(v.n)
        end
        if kind == "Dictionary" or kind == "Array" or kind == "Map" then
            return type(v) == "table" and getmetatable(v) == nil
        end
        if kind == "Function" then return type(v) == "function" end
        local objectType: string = "Object"
        if typeof(v) == nativeType then return not disposed[v] and (kind == nativeType or v:IsA(kind)) end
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
            return live(v)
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
                local point = spatialApi.numberKeypoint(p.Time, p.Value, p.Envelope)
                table.insert(points, point)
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
                local point = types.NumberSequenceKeypoint.new(v[i],v[i+1],v[i+2])
                table.insert(points, point)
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
    local function typedCallback(kinds: {string}, result: any, handler: any): any
        return function(...: any): ...any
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
    end
    local renderSteps: {[string]: any} = {}
    local function unbindRender(raw: any, name: string): true
        -- Revoke queued calls even if the host reports a cleanup error.
        renderSteps[name] = nil
        live(raw):UnbindFromRenderStep(name)
        return true
    end
    local installed: {[any]: {[string]: any}} = setmetatable({}, {__mode="k"}) :: any
    local function register(raw: any, name: string, ...: any): () -> ()
        local active = true
        local args = table.pack(...)
        for i = 1, args.n do
            local arg = args[i]
            if type(arg) == "function" then
                local callback = arg :: (...any) -> ...any
                args[i] = function(...: any): ...any
                    if active then return callback(...) end
                    -- A queued purchase must be retried by a live handler.
                    if name == "BindReceiptHandler" then
                        return geometryTypes().Enum.ReceiptDecision.NotProcessedYet
                    end
                    return
                end
            end
        end
        local ok, connection = pcall(raw[name], raw, table.unpack(args, 1, args.n))
        if not ok or not valid(connection, "RBXScriptConnection") then
            active = false
            if not ok then error(connection, 0) end
            error("expected native Roblox RBXScriptConnection", 0)
        end
        return function()
            active = false
            connection:Disconnect()
        end
    end
    local function call(raw: any, name: string, result: any, ...: any): any
        live(raw)
        -- @native-movement
        if result == ":connection" then return register(raw, name, ...) end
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
        local ok, connection = pcall(signal.Connect, signal, function(...: any)
            if active then handler(decoded(kinds,...)) end
        end)
        if not ok then active = false; error(connection, 0) end
        return function()
            active = false
            connection:Disconnect()
        end
    end
    local function ownInstance(owner: any, raw: any): any
        if raw == nil then return nil end
        local released = false
        local function release()
            if released then return end
            released = true
            destroyTracked(raw)
        end
        -- An ended Lifetime runs an attached cleanup immediately. Never hand
        -- the caller an instance that was destroyed during registration.
        local ok, fault = pcall(function() owner.own(release); return true end)
        if not ok then release(); error(fault, 0) end
        assert(not released, "scoped creation requires a live owner")
        return raw
    end
    local function copyInstance(raw: any, scoped: boolean): any
        live(raw)
        if bridged[raw] then
            local row = grants[raw.ClassName]
            assert(row and row.callClone, "protected Engine handle")
            assert(scoped, "use Roblox.cloneIn or Engine.clone for a borrowed handle")
        end
        local copy = raw:Clone()
        if copy == nil then return nil end
        assert(copy ~= raw and copy.ClassName == raw.ClassName, "invalid clone")
        return fromNative("@Instance", copy)
    end
    return {
        game = function(): any return fromNative("@DataModel", nativeGame()) end,
        physicalProperties = function(...: any): any
            return fromNative("@PhysicalProperties", geometryTypes().PhysicalProperties.new(...))
        end,
        new = function(class: string): any
            return fromNative("@" .. class, nativeNew(class))
        end,
        newIn = function(owner: any, class: string): any
            return ownInstance(owner, fromNative("@" .. class, nativeNew(class)))
        end,
        cloneIn = function(owner: any, raw: any): any
            return ownInstance(owner, copyInstance(raw, true))
        end,
        clone = function(raw: any): any return copyInstance(raw, false) end,
        borrow = function(raw: any): any
            bridged[raw] = true
            return raw
        end,
        destroy = function(raw: any, childrenOnly: boolean?): true
            if childrenOnly then live(raw) end
            return destroyTracked(raw, childrenOnly)
        end,
        getService = function(class: string): any
            return fromNative("@" .. class, nativeGame():GetService(class))
        end,
        unpack = function(t: any): ...any return table.unpack(t, 1, t.n) end,
        valid = valid, toNative = toNative, variant = variant,
        castModel = function(raw: any): any
            -- Workspace also passes IsA("Model"). Only an exact Model can be a cast filter.
            assert(typeof(raw) == nativeType and not disposed[raw] and raw.ClassName == "Model", "invalid Roblox.Model exclusion")
            return raw
        end,
        cast = function(v: any, class: string): any
            if valid(v,class) then return v end
            return nil
        end,
        unbox = function(box: any, kind: string): any
            if kind == "@Dictionary" or kind == "@Array" then
                local value = box.value
                if type(value) ~= "table" or getmetatable(value) ~= nil then return nil end
                -- DataStore values are plain tables. Avoid invoking user code
                -- and reject sparse or mixed keys without relying on #value.
                local count, last = 0, 0
                for key in next, value do
                    if kind == "@Dictionary" then
                        if type(key) ~= "string" then return nil end
                    else
                        if type(key) ~= "number" or key < 1 or key ~= math.floor(key) then return nil end
                        count += 1
                        last = math.max(last, key)
                    end
                end
                if count == last then return value end
                return nil
            end
            local ok, value = pcall(fromNative,kind,box.value)
            if ok then return value end
            return nil
        end,
        read = function(raw: any, name: string, tag: string): any
            -- @native-direction
            return fromNative(tag,live(raw)[name])
        end,
        write = function(raw: any, name: string, value: any): true
            live(raw)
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
        typedCallback = typedCallback,
        unbindRender = unbindRender,
        render = function(raw: any, name: string, priority: number, handler: any): () -> ()
            assert(not renderSteps[name], "render step already registered")
            local token = {}
            live(raw):BindToRenderStep(name, priority, function(dt: number)
                if renderSteps[name] == token then handler(dt) end
            end)
            renderSteps[name] = token
            return function()
                -- A manual unbind followed by a rebind creates a new owner.
                if renderSteps[name] == token then unbindRender(raw, name) end
            end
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
            -- @native-connect
        end,
        install = function(raw: any, name: string, kinds: {string}, result: any, handler: any): () -> ()
            live(raw)
            local invoke = typedCallback(kinds, result, handler)
            local slots = installed[raw]
            if not slots then slots = {}; installed[raw] = slots end
            local token = {}
            raw[name] = function(...: any): ...any
                if slots[name] == token then return invoke(...) end
                if name == "ProcessReceipt" then
                    return geometryTypes().Enum.ProductPurchaseDecision.NotProcessedYet
                end
                return
            end
            slots[name] = token
            return function()
                if slots[name] == token then
                    slots[name] = nil
                    raw[name] = nil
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
