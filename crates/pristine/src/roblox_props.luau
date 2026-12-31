--@helper importRobloxValue
local function finiteRobloxProp(value: any, label: string): number
    assert(type(value) == "number" and value > -math.huge and value < math.huge, "nonfinite " .. label)
    return value
end
local function assertType(value: any, expected: string, name: string)
    assert(typeof(value) == expected, "expected " .. expected .. " " .. name)
end
local function importRobloxValue(value: any, name: string, kind: string, isEnum: boolean, spatial: any): any
    if kind == "bool" then
        assert(type(value) == "boolean", "expected boolean " .. name)
        return value
    elseif kind == "number" then
        return finiteRobloxProp(value, name)
    elseif kind == "int" then
        local n = finiteRobloxProp(value, name)
        assert(n == math.floor(n) and math.abs(n) <= 9007199254740991, "out-of-range integer " .. name)
        return n
    elseif kind == "string" then
        assert(type(value) == "string" and utf8.len(value) ~= nil, "invalid UTF-8 " .. name)
        return value
    elseif isEnum then
        assertType(value, "EnumItem", name)
        assert(type(value.Value) == "number", "expected EnumItem " .. name)
        return spatial.literal(kind, {value.Value})
    elseif kind == "Color3" then
        assertType(value, "Color3", name)
        return spatial.rgb(
            math.clamp(math.round(value.R * 255), 0, 255),
            math.clamp(math.round(value.G * 255), 0, 255),
            math.clamp(math.round(value.B * 255), 0, 255)
        )
    elseif kind == "Vector2" then
        assertType(value, "Vector2", name)
        return spatial.vector2(value.X, value.Y)
    elseif kind == "Vector3" then
        return assert(spatial.fromVector3(value), "expected Vector3 " .. name)
    elseif kind == "CFrame" then
        local frame = spatial.readCFrame(value)
        if frame == nil then
            local field = if name == kind then "" else " for " .. name
            error("expected CFrame" .. field .. ", got " .. typeof(value), 0)
        end
        return frame
    elseif kind == "UDim" then
        assertType(value, "UDim", name)
        return spatial.udim(value.Scale, math.round(value.Offset))
    elseif kind == "UDim2" then
        assertType(value, "UDim2", name)
        return spatial.udim2(value.X.Scale, math.round(value.X.Offset), value.Y.Scale, math.round(value.Y.Offset))
    elseif kind == "Font" then
        assertType(value, "Font", name)
        assert(type(value.Family) == "string" and utf8.len(value.Family) ~= nil, "expected Font " .. name)
        return spatial.font(
            value.Family,
            spatial.literal("FontWeight", {value.Weight.Value}),
            spatial.literal("FontStyle", {value.Style.Value})
        )
    end
    error("unsupported property type " .. kind, 0)
end
--@helper readRobloxProp importRobloxValue
local function readRobloxProp(raw: any, name: string, kind: string, isEnum: boolean, spatial: any): any
    return importRobloxValue(raw[name], name, kind, isEnum, spatial)
end
--@helper exportRobloxValue
local function exportRobloxValue(name: string, kind: string, isEnum: boolean, value: any, spatial: any): any
    local out: any = value
    if kind == "string" then
        assert(type(value) == "string" and utf8.len(value) ~= nil, "invalid UTF-8 " .. name)
    elseif isEnum then
        out = assert(spatial.toEnum(kind, value), "invalid EnumItem for " .. name)
    elseif spatial ~= nil then
        local conv = spatial["to" .. kind]
        if conv ~= nil then
            out = assert(conv(value), "invalid " .. kind .. " for " .. name)
        end
    end
    return out
end
--@helper writeRobloxProp exportRobloxValue
local function writeRobloxProp(raw: any, name: string, kind: string, isEnum: boolean, value: any, spatial: any): true
    raw[name] = exportRobloxValue(name, kind, isEnum, value, spatial)
    return true
end
