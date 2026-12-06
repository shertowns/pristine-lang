local function finiteRobloxProp(value: any, label: string): number
    assert(type(value) == "number" and value > -math.huge and value < math.huge, "nonfinite " .. label)
    return value
end
local function readRobloxProp(raw: any, name: string, kind: string, isEnum: boolean, spatial: any): any
    local value: any = raw[name]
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
        local enumType: string = "EnumItem"
        assert(typeof(value) == enumType and type(value.Value) == "number", "expected EnumItem " .. name)
        return spatial.literal(kind, {value.Value})
    elseif kind == "Color3" then
        local colorType: string = "Color3"
        assert(typeof(value) == colorType, "expected Color3 " .. name)
        return spatial.rgb(
            math.clamp(math.round(value.R * 255), 0, 255),
            math.clamp(math.round(value.G * 255), 0, 255),
            math.clamp(math.round(value.B * 255), 0, 255)
        )
    elseif kind == "Vector2" then
        local v2Type: string = "Vector2"
        assert(typeof(value) == v2Type, "expected Vector2 " .. name)
        return spatial.vector2(value.X, value.Y)
    elseif kind == "Vector3" then
        return assert(spatial.fromVector3(value), "expected Vector3 " .. name)
    elseif kind == "CFrame" then
        return assert(spatial.fromCFrame(value), "expected CFrame " .. name)
    elseif kind == "UDim" then
        local uType: string = "UDim"
        assert(typeof(value) == uType, "expected UDim " .. name)
        return spatial.udim(value.Scale, math.round(value.Offset))
    elseif kind == "UDim2" then
        local u2Type: string = "UDim2"
        assert(typeof(value) == u2Type, "expected UDim2 " .. name)
        return spatial.udim2(value.X.Scale, math.round(value.X.Offset), value.Y.Scale, math.round(value.Y.Offset))
    elseif kind == "Font" then
        local fType: string = "Font"
        assert(typeof(value) == fType and type(value.Family) == "string" and utf8.len(value.Family) ~= nil, "expected Font " .. name)
        return spatial.font(
            value.Family,
            spatial.literal("FontWeight", {value.Weight.Value}),
            spatial.literal("FontStyle", {value.Style.Value})
        )
    end
    error("unsupported property type " .. kind, 0)
end
local function writeRobloxProp(raw: any, name: string, kind: string, isEnum: boolean, value: any, spatial: any): true
    local out: any = value
    if kind == "string" then
        assert(type(value) == "string" and utf8.len(value) ~= nil, "invalid UTF-8 " .. name)
    elseif isEnum then
        out = assert(spatial.toEnum(kind, value), "invalid EnumItem for " .. name)
    elseif kind == "Color3" then
        out = assert(spatial.toColor3(value), "invalid Color3 for " .. name)
    elseif kind == "Vector2" then
        out = assert(spatial.toVector2(value), "invalid Vector2 for " .. name)
    elseif kind == "Vector3" then
        out = assert(spatial.toVector3(value), "invalid Vector3 for " .. name)
    elseif kind == "CFrame" then
        out = assert(spatial.toCFrame(value), "invalid CFrame for " .. name)
    elseif kind == "UDim" then
        out = assert(spatial.toUDim(value), "invalid UDim for " .. name)
    elseif kind == "UDim2" then
        out = assert(spatial.toUDim2(value), "invalid UDim2 for " .. name)
    elseif kind == "Font" then
        out = assert(spatial.toFont(value), "invalid Font for " .. name)
    end
    raw[name] = out
    return true
end
