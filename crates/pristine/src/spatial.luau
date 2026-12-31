-- Copyable spatial values keep their binary64 components until an engine call.
local function spatialBindings(service: (string) -> any, rawHandle: (EngineHandle, string) -> any,
    wrap: (any) -> EngineHandle?, _validHandle: (any, string) -> boolean)
    type Components = {number}
    -- Per-module frozen metatables identify spatial kinds with O(1) pointer checks
    -- and zero weak-table GC pressure while preserving cross-module isolation.
    local mtByKind = spatialKinds
    local kindByMt: {[any]: string} = {}
    local function kindMt(kind: string): any
        local mt = mtByKind[kind]
        if mt == nil then
            mt = table.freeze({})
            mtByKind[kind] = mt
        end
        kindByMt[mt] = kind
        return mt
    end
    local MT_VEC3 = kindMt("Vector3")
    local MT_CFRAME = kindMt("CFrame")
    local MT_VEC2 = kindMt("Vector2")
    local MT_COLOR3 = kindMt("Color3")
    local MT_UDIM = kindMt("UDim")
    local MT_UDIM2 = kindMt("UDim2")
    local MT_FONT = kindMt("Font")
    local MT_HIT = kindMt("SpatialHit")
    local MT_NSKP = kindMt("NumberSequenceKeypoint")
    local MT_NS = kindMt("NumberSequence")
    local function kindOf(v: any): string?
        if type(v) ~= "table" then return nil end
        local mt = getmetatable(v)
        return if mt ~= nil then kindByMt[mt] else nil
    end
    -- Native datatypes are immutable. Retain the original while its sealed import is live.
    local nativeValues: {[Components]: any} = setmetatable({}, {__mode="k"}) :: any
    local hitInstances: {[Components]: EngineHandle} = setmetatable({}, {__mode="k"}) :: any
    local function finite(x: number): number
        assert(type(x) == "number" and x - x == 0, "R0001: nonfinite spatial component")
        return x
    end
    local roundingBuffer = buffer.create(4)
    local function validateKeypoint(a: Components, i: number)
        for j = i, i+2 do
            buffer.writef32(roundingBuffer, 0, a[j])
            a[j] = buffer.readf32(roundingBuffer, 0)
        end
        local time, value, envelope = a[i], a[i+1], a[i+2]
        assert(time >= 0 and time <= 1 and math.abs(value) < math.huge
            and envelope >= 0 and envelope < math.huge, "R0001: invalid NumberSequenceKeypoint components")
    end
    local function checkRigid(
        r00: number, r01: number, r02: number,
        r10: number, r11: number, r12: number,
        r20: number, r21: number, r22: number
    )
        if not (
            math.abs(r00*r00 + r01*r01 + r02*r02 - 1) <= 1e-4
            and math.abs(r10*r10 + r11*r11 + r12*r12 - 1) <= 1e-4
            and math.abs(r20*r20 + r21*r21 + r22*r22 - 1) <= 1e-4
            and math.abs(r00*r10 + r01*r11 + r02*r12) <= 1e-4
            and math.abs(r00*r20 + r01*r21 + r02*r22) <= 1e-4
            and math.abs(r10*r20 + r11*r21 + r12*r22) <= 1e-4
            and math.abs((r01*r12 - r02*r11)*r20 + (r02*r10 - r00*r12)*r21 + (r00*r11 - r01*r10)*r22 - 1) <= 1e-4
        ) then
            error("R0001: invalid CFrame rotation", 0)
        end
    end
    local function seal(kind: string, a: Components): Components
        if kind == "NumberSequenceKeypoint" then
            assert(#a == 3, "R0001: invalid NumberSequenceKeypoint components")
            validateKeypoint(a, 1)
            return table.freeze(setmetatable(a, MT_NSKP) :: any)
        elseif kind == "NumberSequence" then
            assert(#a >= 6 and #a <= 60 and #a % 3 == 0, "R0001: NumberSequence requires 2..20 keypoints")
            for i = 1, #a, 3 do validateKeypoint(a, i) end
            assert(a[1] == 0 and a[#a-2] == 1, "R0001: NumberSequence must start at 0 and end at 1")
            for i = 4, #a, 3 do
                assert(a[i] >= a[i-3], "R0001: NumberSequence times must be nondecreasing")
            end
            return table.freeze(setmetatable(a, MT_NS) :: any)
        else
            for _, x in a do finite(x) end
        end
        if kind == "Vector2" or kind == "UDim" or kind == "UDim2" then
            assert(#a == (if kind == "UDim2" then 4 else 2), "invalid layout components")
            for i, component in a do
                if kind ~= "Vector2" and i % 2 == 0 then
                    assert(component == math.floor(component) and component >= -2147483648
                        and component <= 2147483647, "R0001: UDim offset exceeds signed 32-bit range")
                else
                    assert(math.abs(component) <= 3.4028234663852886e38, "R0001: layout component exceeds native range")
                end
            end
            local mt = if kind == "Vector2" then MT_VEC2 elseif kind == "UDim" then MT_UDIM else MT_UDIM2
            return table.freeze(setmetatable(a, mt) :: any)
        elseif kind == "Color3" then
            assert(#a == 3, "invalid Color3")
            for _, channel in a do
                assert(channel >= 0 and channel <= 255 and channel == math.floor(channel),
                    "R0001: RGB channel must be an integer in 0..255")
            end
            return table.freeze(setmetatable(a, MT_COLOR3) :: any)
        elseif kind == "CFrame" then
            checkRigid(a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12])
            return table.freeze(setmetatable(a, MT_CFRAME) :: any)
        elseif kind == "Vector3" then
            return table.freeze(setmetatable(a, MT_VEC3) :: any)
        elseif kind == "SpatialHit" then
            return table.freeze(setmetatable(a, MT_HIT) :: any)
        end
        return table.freeze(setmetatable(a, kindMt(kind)) :: any)
    end
    local function freezeOne(v: any): any
        if type(v) == "table" and not table.isfrozen(v) then
            table.freeze(v)
        end
        return v
    end
    local function freezeDeepImpl(v: any, visited: {[any]: boolean}): any
        if type(v) ~= "table" or visited[v] then return v end
        visited[v] = true
        local mt = getmetatable(v)
        if mt == MT_VEC3 or mt == MT_CFRAME then
            if not table.isfrozen(v) then table.freeze(v) end
            return v
        end
        for _, child in v do
            if type(child) == "table" then
                freezeDeepImpl(child, visited)
            end
        end
        return v
    end
    local function freezeDeep(v: any): any
        if type(v) ~= "table" then return v end
        local mt = getmetatable(v)
        if mt == MT_VEC3 or mt == MT_CFRAME then
            if not table.isfrozen(v) then table.freeze(v) end
            return v
        end
        return freezeDeepImpl(v, {})
    end
    local function nativeEnum(kind: string, code: number): any
        local family = if string.sub(kind, 1, 5) == "Enum." then string.sub(kind, 6) else kind
        return assert(geometryTypes().Enum[family]:FromValue(code), "unknown Roblox enum value")
    end
    local function vector(x: number, y: number, z: number): Components
        if x - x ~= 0 or y - y ~= 0 or z - z ~= 0 then
            error("R0001: nonfinite spatial component", 0)
        end
        return setmetatable({x, y, z}, MT_VEC3) :: any
    end
    local function pose(p: Components, x: number, y: number, z: number): Components
        if x - x ~= 0 or y - y ~= 0 or z - z ~= 0 then
            error("R0001: nonfinite spatial component", 0)
        end
        local sx,cx,sy,cy,sz,cz = math.sin(x),math.cos(x),math.sin(y),math.cos(y),math.sin(z),math.cos(z)
        return setmetatable({p[1],p[2],p[3],cy*cz,-cy*sz,sy,sx*sy*cz+cx*sz,cx*cz-sx*sy*sz,-sx*cy,sx*sz-cx*sy*cz,cx*sy*sz+sx*cz,cx*cy}, MT_CFRAME) :: any
    end
    local function transformPose(base: Components, frame: Components, inverse: boolean): Components
        local b00, b01, b02 = base[4], base[5], base[6]
        local b10, b11, b12 = base[7], base[8], base[9]
        local b20, b21, b22 = base[10], base[11], base[12]
        local fx, fy, fz = frame[1], frame[2], frame[3]
        local px, py, pz
        if inverse then
            b01, b10, b02, b20, b12, b21 = b10, b01, b20, b02, b21, b12
            fx, fy, fz = fx - base[1], fy - base[2], fz - base[3]
            px = b00*fx + b01*fy + b02*fz
            py = b10*fx + b11*fy + b12*fz
            pz = b20*fx + b21*fy + b22*fz
        else
            px = b00*fx + b01*fy + b02*fz + base[1]
            py = b10*fx + b11*fy + b12*fz + base[2]
            pz = b20*fx + b21*fy + b22*fz + base[3]
        end
        if px - px ~= 0 or py - py ~= 0 or pz - pz ~= 0 then
            error("R0001: nonfinite spatial component", 0)
        end
        local f00, f01, f02 = frame[4], frame[5], frame[6]
        local f10, f11, f12 = frame[7], frame[8], frame[9]
        local f20, f21, f22 = frame[10], frame[11], frame[12]
        local r00, r01, r02 = b00*f00 + b01*f10 + b02*f20, b00*f01 + b01*f11 + b02*f21, b00*f02 + b01*f12 + b02*f22
        local r10, r11, r12 = b10*f00 + b11*f10 + b12*f20, b10*f01 + b11*f11 + b12*f21, b10*f02 + b11*f12 + b12*f22
        local r20, r21, r22 = b20*f00 + b21*f10 + b22*f20, b20*f01 + b21*f11 + b22*f21, b20*f02 + b21*f12 + b22*f22
        checkRigid(r00, r01, r02, r10, r11, r12, r20, r21, r22)
        return setmetatable({px, py, pz, r00, r01, r02, r10, r11, r12, r20, r21, r22}, MT_CFRAME) :: any
    end
    -- Delayed lookup keeps loading a module independent of Roblox services and engine datatypes.
    local function nativeFrame(p: Components): any
        local frames = assert(geometryTypes().CFrame, "native CFrame construction requires the host CFrame datatype")
        local frame = frames.new(table.unpack(p))
        finite(frame.Position.X)
        finite(frame.Position.Y)
        finite(frame.Position.Z)
        return frame
    end
    local function fromFrame(frame: any): Components
        local parts: Components = {frame:GetComponents()}
        assert(#parts == 12, "invalid CFrame")
        return seal("CFrame", parts)
    end
    local function nativeVector(v: Components): any
        local vectors = assert(geometryTypes().Vector3, "native Vector3 construction requires the host Vector3 datatype")
        return vectors.new(v[1],v[2],v[3])
    end
    local function fromVector(v: any): Components
        return seal("Vector3", {v.X, v.Y, v.Z})
    end
    local function importNative(kind: string, read: (any) -> Components, propagateErrors: boolean?)
        return function(value: any): Components?
            if type(value) == "table" or typeof(value) ~= kind then return nil end
            local ok, components = pcall(read, value)
            if not ok then
                if propagateErrors then error(components, 0) end
                return nil
            end
            nativeValues[components] = value
            return components
        end
    end
    local function exportNative(kind: string, construct: (Components) -> any)
        return function(value: any): any
            if kindOf(value) ~= kind then return nil end
            -- Largest finite binary32. Check before the constructor can round or overflow.
            for _, component in value :: Components do
                if component ~= component or math.abs(component) > 3.4028234663852886e38 then return nil end
            end
            return construct(value)
        end
    end
    local toVector3 = exportNative("Vector3", nativeVector)
    local toCFrame = exportNative("CFrame", nativeFrame)
    type NativeModel = (any) -> any
    local function makeExcludeParams(exclude: any, nativeModel: NativeModel?): any
        local model = if nativeModel then nativeModel(exclude) else rawHandle(exclude, "Model")
        -- The simulated workspace needs no filter and Lune has no RaycastParams.
        if not linkedRuntime then return nil end
        local types = geometryTypes()
        local params = types.RaycastParams.new()
        params.FilterType = types.Enum.RaycastFilterType.Exclude
        params.FilterDescendantsInstances = {model}
        return params
    end
    local function wrapHit(hit: any, label: string): Components?
        if hit == nil then return nil end
        assert(type(hit.Distance) == "number" and hit.Distance >= 0, "invalid " .. label .. " distance")
        local out = seal("SpatialHit", {hit.Distance, finite(hit.Position.X), finite(hit.Position.Y), finite(hit.Position.Z), finite(hit.Normal.X), finite(hit.Normal.Y), finite(hit.Normal.Z)})
        if hit.Instance ~= nil then
            local wrapped = wrap(hit.Instance)
            if wrapped ~= nil then hitInstances[out] = wrapped end
        end
        return out
    end
    local function blockcast(p: Components, size: Components, d: Components, exclude: any, nativeModel: NativeModel?): Components?
        for _, s in size do assert(s > 0 and s <= 512, "invalid blockcast dimensions or direction") end
        local length = math.sqrt(d[1]^2+d[2]^2+d[3]^2)
        assert(length <= 1024, "invalid blockcast dimensions or direction")
        local nativeSize, nativeDirection = nativeVector(size), nativeVector(d)
        assert(nativeSize.X > 0 and nativeSize.Y > 0 and nativeSize.Z > 0,"blockcast size below engine precision")
        if nativeDirection.X == 0 and nativeDirection.Y == 0 and nativeDirection.Z == 0 then return nil end
        local hit = service("Workspace"):Blockcast(nativeFrame(p), nativeSize, nativeDirection, makeExcludeParams(exclude, nativeModel))
        return wrapHit(hit, "blockcast")
    end
    local function raycast(origin: Components, d: Components, exclude: any, nativeModel: NativeModel?): Components?
        local length = math.sqrt(d[1]^2+d[2]^2+d[3]^2)
        assert(length <= 15000, "invalid raycast direction")
        local nativeOrigin, nativeDirection = nativeVector(origin), nativeVector(d)
        if nativeDirection.X == 0 and nativeDirection.Y == 0 and nativeDirection.Z == 0 then return nil end
        local hit = if exclude ~= nil or nativeModel ~= nil
            then service("Workspace"):Raycast(nativeOrigin, nativeDirection, makeExcludeParams(exclude, nativeModel))
            else service("Workspace"):Raycast(nativeOrigin, nativeDirection)
        return wrapHit(hit, "raycast")
    end
    local function wrapList(rawList: {any}): {EngineHandle}
        local out: {EngineHandle} = {}
        for _, raw in rawList do
            local h = wrap(raw)
            if h ~= nil then table.insert(out, h) end
        end
        return table.freeze(out)
    end
    local function partsInBox(p: Components, size: Components): {EngineHandle}
        for _, s in size do assert(s > 0 and s <= 512, "invalid overlap box dimensions") end
        return wrapList(service("Workspace"):GetPartBoundsInBox(nativeFrame(p), nativeVector(size)))
    end
    local function partsInRadius(center: Components, radius: number): {EngineHandle}
        assert(finite(radius) > 0 and radius <= 512, "invalid overlap radius")
        return wrapList(service("Workspace"):GetPartBoundsInRadius(nativeVector(center), radius))
    end
    local function unitVec(v: Components): Components?
        local m = math.sqrt(v[1]*v[1] + v[2]*v[2] + v[3]*v[3])
        if not (m > 0 and m < math.huge) then return nil end
        return vector(v[1]/m, v[2]/m, v[3]/m)
    end
    local function lookAtPose(pos: Components, target: Components): Components?
        local fx, fy, fz = target[1]-pos[1], target[2]-pos[2], target[3]-pos[3]
        local m = math.sqrt(fx*fx + fy*fy + fz*fz)
        if not (m > 0 and m < math.huge) then return nil end
        local zx, zy, zz = -fx/m, -fy/m, -fz/m
        local ux, uy, uz = 0, 1, 0
        if math.abs(zy) > 0.9999 then ux, uy, uz = 0, 0, -1 end
        local x = unitVec({uy*zz - uz*zy, uz*zx - ux*zz, ux*zy - uy*zx})
        if x == nil then return nil end
        local yx, yy, yz = zy*x[3] - zz*x[2], zz*x[1] - zx*x[3], zx*x[2] - zy*x[1]
        return setmetatable({pos[1], pos[2], pos[3], x[1], yx, zx, x[2], yy, zy, x[3], yz, zz}, MT_CFRAME) :: any
    end
    local function matToQuat(p: Components): (number, number, number, number)
        local m00, m01, m02 = p[4], p[5], p[6]
        local m10, m11, m12 = p[7], p[8], p[9]
        local m20, m21, m22 = p[10], p[11], p[12]
        local trace = m00 + m11 + m22
        local w, x, y, z
        if trace > 0 then
            local s = math.sqrt(trace + 1) * 2
            w, x, y, z = 0.25 * s, (m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s
        elseif m00 > m11 and m00 > m22 then
            local s = math.sqrt(1 + m00 - m11 - m22) * 2
            w, x, y, z = (m21 - m12) / s, 0.25 * s, (m01 + m10) / s, (m02 + m20) / s
        elseif m11 > m22 then
            local s = math.sqrt(1 + m11 - m00 - m22) * 2
            w, x, y, z = (m02 - m20) / s, (m01 + m10) / s, 0.25 * s, (m12 + m21) / s
        else
            local s = math.sqrt(1 + m22 - m00 - m11) * 2
            w, x, y, z = (m10 - m01) / s, (m02 + m20) / s, (m12 + m21) / s, 0.25 * s
        end
        local n = math.sqrt(w*w + x*x + y*y + z*z)
        return w/n, x/n, y/n, z/n
    end
    local function lerpPose(a: Components, b: Components, t: number): Components
        if t - t ~= 0 then error("R0001: nonfinite spatial component", 0) end
        local px, py, pz = a[1]+(b[1]-a[1])*t, a[2]+(b[2]-a[2])*t, a[3]+(b[3]-a[3])*t
        if px - px ~= 0 or py - py ~= 0 or pz - pz ~= 0 then
            error("R0001: nonfinite spatial component", 0)
        end
        local w1, x1, y1, z1 = matToQuat(a)
        local w2, x2, y2, z2 = matToQuat(b)
        local d = w1*w2 + x1*x2 + y1*y2 + z1*z2
        if d < 0 then w2, x2, y2, z2, d = -w2, -x2, -y2, -z2, -d end
        local w, x, y, z
        if d > 0.9995 then
            w, x, y, z = w1+(w2-w1)*t, x1+(x2-x1)*t, y1+(y2-y1)*t, z1+(z2-z1)*t
        else
            local theta = math.acos(math.clamp(d, -1, 1))
            local sinT = math.sin(theta)
            local s1, s2 = math.sin((1 - t) * theta) / sinT, math.sin(t * theta) / sinT
            w, x, y, z = s1*w1+s2*w2, s1*x1+s2*x2, s1*y1+s2*y2, s1*z1+s2*z2
        end
        local n = math.sqrt(w*w + x*x + y*y + z*z)
        if not (n > 0 and n < math.huge) then
            error("R0001: nonfinite spatial component", 0)
        end
        w, x, y, z = w/n, x/n, y/n, z/n
        local xx, yy, zz = x*x, y*y, z*z
        local xy, xz, yz = x*y, x*z, y*z
        local wx, wy, wz = w*x, w*y, w*z
        local r00, r01, r02 = 1-2*(yy+zz), 2*(xy-wz), 2*(xz+wy)
        local r10, r11, r12 = 2*(xy+wz), 1-2*(xx+zz), 2*(yz-wx)
        local r20, r21, r22 = 2*(xz-wy), 2*(yz+wx), 1-2*(xx+yy)
        checkRigid(r00, r01, r02, r10, r11, r12, r20, r21, r22)
        return setmetatable({px, py, pz, r00, r01, r02, r10, r11, r12, r20, r21, r22}, MT_CFRAME) :: any
    end
    local function register(owner: any, priority: number?, handler: (number) -> any): true
        local run = service("RunService")
        local disconnect = task_state.subscribe(function(invoke: any)
            if priority == nil then
                local c = run.Heartbeat:Connect(invoke)
                return function() c:Disconnect() end
            end
            assert(priority == math.floor(priority) and priority >= -2147483648 and priority <= 2147483647,"invalid render priority")
            local token = newproxy(false)
            local key = "PristineRender/" .. tostring(token)
            run:BindToRenderStep(key,priority,invoke)
            return function()
                -- Keep the unique key's backing object alive until unbind.
                run:UnbindFromRenderStep("PristineRender/" .. tostring(token))
            end
        end,function(dt: number)
            finite(dt)
            assert(dt >= 0,"negative frame duration")
            handler(dt)
        end,nil)
        owner.own(disconnect)
        return true
    end
    return table.freeze({
        cameraOverride = cameraOverrides(service, register, function(p: any)
            assert(kindOf(p) == "CFrame", "invalid camera pose")
            return nativeFrame(p)
        end),
        mtVec3 = MT_VEC3,
        freeze = freezeOne,
        freezeDeep = freezeDeep,
        valid = function(v: any, k: string): boolean return kindOf(v) == k end,
        font = function(family: string, weight: Components, style: Components): any
            assert(kindOf(weight) == "FontWeight" and kindOf(style) == "FontStyle", "invalid Font settings")
            return table.freeze(setmetatable({family = family, weight = weight[1], style = style[1]}, MT_FONT) :: any)
        end,
        toFont = function(value: any): any
            if kindOf(value) ~= "Font" then return nil end
            local fonts = assert(geometryTypes().Font, "native Font construction requires the host Font datatype")
            return fonts.new(value.family, nativeEnum("FontWeight", value.weight), nativeEnum("FontStyle", value.style))
        end,
        fromVector3 = importNative("Vector3", fromVector),
        fromCFrame = importNative("CFrame", fromFrame),
        readCFrame = importNative("CFrame", fromFrame, true),
        vector2 = function(x: number, y: number) return seal("Vector2", {x,y}) end,
        center = function() return seal("Vector2", {0.5,0.5}) end,
        udim = function(s: number, o: number) return seal("UDim", {s,o}) end,
        radius = function(o: number) return seal("UDim", {0,o}) end,
        udim2 = function(xs: number, xo: number, ys: number, yo: number)
            return seal("UDim2", {xs,xo,ys,yo})
        end,
        px = function(w: number, h: number) return seal("UDim2", {0,w,0,h}) end,
        fill = function() return seal("UDim2", {1,0,1,0}) end,
        toVector2 = exportNative("Vector2", function(v: Components)
            return geometryTypes().Vector2.new(v[1], v[2])
        end),
        toUDim = exportNative("UDim", function(v: Components)
            return geometryTypes().UDim.new(v[1], v[2])
        end),
        toUDim2 = exportNative("UDim2", function(v: Components)
            return geometryTypes().UDim2.new(v[1], v[2], v[3], v[4])
        end),
        numberKeypoint = function(time: number, value: number, envelope: number)
            return seal("NumberSequenceKeypoint", {time, value, envelope})
        end,
        numberSequence = function(points: {Components})
            assert(#points >= 2 and #points <= 20, "R0001: NumberSequence requires 2..20 keypoints")
            local parts: Components = {}
            for i = 1, #points do
                local p = points[i]
                assert(kindOf(p) == "NumberSequenceKeypoint", "R0001: expected NumberSequenceKeypoint")
                table.move(p, 1, 3, #parts+1, parts)
            end
            return seal("NumberSequence", parts)
        end,
        rgb = function(r: number, g: number, b: number) return seal("Color3", {r,g,b}) end,
        toColor3 = exportNative("Color3", function(rgb: Components)
            local colors = assert(geometryTypes().Color3, "native Color3 construction requires the host Color3 datatype")
            return colors.fromRGB(rgb[1], rgb[2], rgb[3])
        end),
        toEnum = function(kind: string, value: any): any
            if kindOf(value) ~= kind then return nil end
            return nativeEnum(kind, value[1])
        end,
        toVector3 = toVector3,
        toCFrame = toCFrame,
        vector = vector, pose = pose, literal = seal,
        unit = unitVec, lookAt = lookAtPose, lerpPose = lerpPose,
        toWorld = function(a: Components, b: Components) return transformPose(a, b, false) end,
        toLocal = function(a: Components, b: Components) return transformPose(a, b, true) end,
        pivot = function(m: EngineHandle)
            return fromFrame(rawHandle(m,"Model"):GetPivot())
        end,
        pivotTo = function(m: EngineHandle, p: Components): true
            rawHandle(m,"Model"):PivotTo(nativeFrame(p))
            return true
        end,
        blockcast = blockcast,
        raycast = raycast,
        raycastAll = function(origin: Components, d: Components) return raycast(origin, d, nil) end,
        partsInBox = partsInBox,
        partsInRadius = partsInRadius,
        hitDistance = function(h: Components) return h[1] end,
        hitPosition = function(h: Components) return setmetatable({h[2], h[3], h[4]}, MT_VEC3) :: any end,
        hitNormal = function(h: Components) return setmetatable({h[5], h[6], h[7]}, MT_VEC3) :: any end,
        hitInstance = function(h: Components): EngineHandle? return hitInstances[h] end,
        heartbeat = function(owner: any, handler: (number) -> any) return register(owner, nil, handler) end,
        renderStep = function(owner: any, priority: number, handler: (number) -> any) return register(owner, priority, handler) end,
    })
end
