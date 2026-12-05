-- Copyable spatial values keep their binary64 components until an engine call.
local function spatialBindings(service: (string) -> any, rawHandle: (EngineHandle, string) -> any,
    wrap: (any) -> EngineHandle?, validHandle: (any, string) -> boolean)
    type Components = {number}
    local kinds: {[any]: string} = setmetatable({}, {__mode="k"}) :: any
    -- Native datatypes are immutable. Retain the original while its sealed import is live.
    local nativeValues: {[Components]: any} = setmetatable({}, {__mode="k"}) :: any
    local function finite(x: number): number
        assert(type(x) == "number" and math.abs(x) < math.huge, "R0001: nonfinite spatial component")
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
    local function seal(kind: string, a: Components): Components
        if kind == "NumberSequenceKeypoint" then
            assert(#a == 3, "R0001: invalid NumberSequenceKeypoint components")
            validateKeypoint(a, 1)
        elseif kind == "NumberSequence" then
            assert(#a >= 6 and #a <= 60 and #a % 3 == 0, "R0001: NumberSequence requires 2..20 keypoints")
            for i = 1, #a, 3 do validateKeypoint(a, i) end
            assert(a[1] == 0 and a[#a-2] == 1, "R0001: NumberSequence must start at 0 and end at 1")
            for i = 4, #a, 3 do
                assert(a[i] >= a[i-3], "R0001: NumberSequence times must be nondecreasing")
            end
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
        elseif kind == "Color3" then
            assert(#a == 3, "invalid Color3")
            for _, channel in a do
                assert(channel >= 0 and channel <= 255 and channel == math.floor(channel),
                    "R0001: RGB channel must be an integer in 0..255")
            end
        elseif kind == "CFrame" then
            local x,y,z = a[4],a[5],a[6]
            local u,v,w = a[7],a[8],a[9]
            local i,j,k = a[10],a[11],a[12]
            assert(math.abs(x*x+y*y+z*z-1)<=1e-4 and math.abs(u*u+v*v+w*w-1)<=1e-4
                and math.abs(i*i+j*j+k*k-1)<=1e-4
                and math.abs(x*u+y*v+z*w)<=1e-4 and math.abs(x*i+y*j+z*k)<=1e-4 and math.abs(u*i+v*j+w*k)<=1e-4
                and math.abs((y*w-z*v)*i+(z*u-x*w)*j+(x*v-y*u)*k-1)<=1e-4, "invalid CFrame rotation")
        end
        kinds[a] = kind
        return table.freeze(a)
    end
    local function nativeEnum(kind: string, code: number): any
        return assert(geometryTypes().Enum[kind]:FromValue(code), "unknown Roblox enum value")
    end
    local function vector(x: number, y: number, z: number): Components
        return seal("Vector3", {x,y,z})
    end
    local function pose(p: Components, x: number, y: number, z: number): Components
        local sx,cx,sy,cy,sz,cz = math.sin(x),math.cos(x),math.sin(y),math.cos(y),math.sin(z),math.cos(z)
        return seal("CFrame", {p[1],p[2],p[3],cy*cz,-cy*sz,sy,sx*sy*cz+cx*sz,cx*cz-sx*sy*sz,-sx*cy,sx*sz-cx*sy*cz,cx*sy*sz+sx*cz,cx*cy})
    end
    local function position(p: Components): Components
        return vector(p[1],p[2],p[3])
    end
    local function transformVector(p: Components, v: Components, inverse: boolean, point: boolean): Components
        local x,y,z = v[1],v[2],v[3]
        if inverse then
            if point then x,y,z = x-p[1],y-p[2],z-p[3] end
            return vector(p[4]*x+p[7]*y+p[10]*z,p[5]*x+p[8]*y+p[11]*z,p[6]*x+p[9]*y+p[12]*z)
        end
        local a,b,c = p[4]*x+p[5]*y+p[6]*z,p[7]*x+p[8]*y+p[9]*z,p[10]*x+p[11]*y+p[12]*z
        if point then a,b,c = a+p[1],b+p[2],c+p[3] end
        return vector(a,b,c)
    end
    local function transformPose(base: Components, frame: Components, inverse: boolean): Components
        local out = table.clone(transformVector(base,frame,inverse,true))
        for col = 4,6 do
            local axis = transformVector(base,{frame[col],frame[col+3],frame[col+6]},inverse,false)
            out[col],out[col+3],out[col+6] = axis[1],axis[2],axis[3]
        end
        return seal("CFrame",out)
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
        return vector(v.X, v.Y, v.Z)
    end
    local function importNative(kind: string, read: (any) -> Components)
        return function(value: any): Components?
            if type(value) == "table" or typeof(value) ~= kind then return nil end
            local ok, components = pcall(read, value)
            if not ok then return nil end
            nativeValues[components] = value
            return components
        end
    end
    local function exportNative(kind: string, construct: (Components) -> any)
        return function(value: any): any
            if kinds[value] ~= kind then return nil end
            -- Largest finite binary32. Check before the constructor can round or overflow.
            for _, component in value :: Components do
                if math.abs(component) > 3.4028234663852886e38 then return nil end
            end
            return construct(value)
        end
    end
    local toVector3 = exportNative("Vector3", nativeVector)
    local toCFrame = exportNative("CFrame", nativeFrame)
    local function nativePointToLocal(base: Components, point: Components): Components
        local frame = nativeValues[base] or assert(toCFrame(base), "R0001: CFrame exceeds native range")
        local world = nativeValues[point] or assert(toVector3(point), "R0001: Vector3 exceeds native range")
        local result = frame:PointToObjectSpace(world)
        local components = fromVector(result)
        nativeValues[components] = result
        return components
    end
    local function sessionRaw(root: EngineHandle): any
        return if validHandle(root,"Folder") then rawHandle(root,"Folder") else rawHandle(root,"Model")
    end
    local function find(root: EngineHandle, path: {string}, class: string): EngineHandle?
        local current = sessionRaw(root)
        if #path == 0 then return nil end
        for _, name in path do
            if name == "" or (current.ClassName ~= "Folder" and current.ClassName ~= "Model") then return nil end
            local match: any = nil
            for _, child in current:GetChildren() do
                if child.Name == name then
                    if match ~= nil then return nil end
                    match = child
                end
            end
            if not match then return nil end
            current = match
        end
        if current.ClassName ~= class then return nil end
        if class == "ObjectValue" then
            local model = current.Value
            local instanceType: string = "Instance"
            if typeof(model) ~= instanceType or model.ClassName ~= "Model" or not model:IsDescendantOf(service("Workspace")) then return nil end
            return wrap(model)
        end
        return wrap(current)
    end
    local function blockcast(p: Components, size: Components, d: Components, exclude: EngineHandle): Components?
        for _, s in size do assert(s > 0 and s <= 512, "invalid blockcast dimensions or direction") end
        local length = math.sqrt(d[1]^2+d[2]^2+d[3]^2)
        assert(length <= 1024, "invalid blockcast dimensions or direction")
        local nativeSize, nativeDirection = nativeVector(size), nativeVector(d)
        assert(nativeSize.X > 0 and nativeSize.Y > 0 and nativeSize.Z > 0,"blockcast size below engine precision")
        if nativeDirection.X == 0 and nativeDirection.Y == 0 and nativeDirection.Z == 0 then return nil end
        local types = geometryTypes()
        local params = types.RaycastParams.new()
        params.FilterType = types.Enum.RaycastFilterType.Exclude
        params.FilterDescendantsInstances = {rawHandle(exclude,"Model")}
        local hit = service("Workspace"):Blockcast(nativeFrame(p),nativeSize,nativeDirection,params)
        if hit == nil then return nil end
        assert(type(hit.Distance) == "number" and hit.Distance >= 0, "invalid blockcast distance")
        return seal("SpatialHit",{hit.Distance,finite(hit.Position.X),finite(hit.Position.Y),finite(hit.Position.Z),finite(hit.Normal.X),finite(hit.Normal.Y),finite(hit.Normal.Z)})
    end
    local function raycast(origin: Components, d: Components, exclude: EngineHandle?): Components?
        local length = math.sqrt(d[1]^2+d[2]^2+d[3]^2)
        assert(length <= 15000, "invalid raycast direction")
        local nativeOrigin, nativeDirection = nativeVector(origin), nativeVector(d)
        if nativeDirection.X == 0 and nativeDirection.Y == 0 and nativeDirection.Z == 0 then return nil end
        local hit: any
        if exclude ~= nil then
            local types = geometryTypes()
            local params = types.RaycastParams.new()
            params.FilterType = types.Enum.RaycastFilterType.Exclude
            params.FilterDescendantsInstances = {rawHandle(exclude, "Model")}
            hit = service("Workspace"):Raycast(nativeOrigin, nativeDirection, params)
        else
            hit = service("Workspace"):Raycast(nativeOrigin, nativeDirection)
        end
        if hit == nil then return nil end
        assert(type(hit.Distance) == "number" and hit.Distance >= 0, "invalid raycast distance")
        return seal("SpatialHit",{hit.Distance,finite(hit.Position.X),finite(hit.Position.Y),finite(hit.Position.Z),finite(hit.Normal.X),finite(hit.Normal.Y),finite(hit.Normal.Z)})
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
    local function crossVec(a: Components, b: Components): Components
        return vector(a[2]*b[3]-a[3]*b[2], a[3]*b[1]-a[1]*b[3], a[1]*b[2]-a[2]*b[1])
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
        return seal("CFrame", {pos[1], pos[2], pos[3], x[1], yx, zx, x[2], yy, zy, x[3], yz, zz})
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
        finite(t)
        local px, py, pz = a[1]+(b[1]-a[1])*t, a[2]+(b[2]-a[2])*t, a[3]+(b[3]-a[3])*t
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
        w, x, y, z = w/n, x/n, y/n, z/n
        local xx, yy, zz = x*x, y*y, z*z
        local xy, xz, yz = x*y, x*z, y*z
        local wx, wy, wz = w*x, w*y, w*z
        return seal("CFrame", {
            px, py, pz,
            1-2*(yy+zz), 2*(xy-wz), 2*(xz+wy),
            2*(xy+wz), 1-2*(xx+zz), 2*(yz-wx),
            2*(xz-wy), 2*(yz+wx), 1-2*(xx+yy),
        })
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
            assert(kinds[p] == "CFrame", "invalid camera pose")
            return nativeFrame(p)
        end),
        valid = function(v: any,k: string): boolean return kinds[v] == k end,
        font = function(family: string, weight: Components, style: Components): any
            assert(kinds[weight] == "FontWeight" and kinds[style] == "FontStyle", "invalid Font settings")
            local value = {family = family, weight = weight[1], style = style[1]}
            kinds[value] = "Font"
            return table.freeze(value)
        end,
        toFont = function(value: any): any
            if kinds[value] ~= "Font" then return nil end
            local fonts = assert(geometryTypes().Font, "native Font construction requires the host Font datatype")
            return fonts.new(value.family, nativeEnum("FontWeight", value.weight), nativeEnum("FontStyle", value.style))
        end,
        fromVector3 = importNative("Vector3", fromVector),
        fromCFrame = importNative("CFrame", fromFrame),
        vector2 = function(x: number, y: number) return seal("Vector2", {x,y}) end,
        udim = function(s: number, o: number) return seal("UDim", {s,o}) end,
        udim2 = function(xs: number, xo: number, ys: number, yo: number)
            return seal("UDim2", {xs,xo,ys,yo})
        end,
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
                assert(kinds[p] == "NumberSequenceKeypoint", "R0001: expected NumberSequenceKeypoint")
                table.move(p, 1, 3, #parts+1, parts)
            end
            return seal("NumberSequence", parts)
        end,
        toNumberSequenceKeypoint = exportNative("NumberSequenceKeypoint", function(p: Components)
            return geometryTypes().NumberSequenceKeypoint.new(p[1], p[2], p[3])
        end),
        toNumberSequence = exportNative("NumberSequence", function(parts: Components)
            local native = geometryTypes()
            local points = {}
            for i = 1, #parts, 3 do
                table.insert(points, native.NumberSequenceKeypoint.new(parts[i], parts[i+1], parts[i+2]))
            end
            return native.NumberSequence.new(points)
        end),
        rgb = function(r: number, g: number, b: number) return seal("Color3", {r,g,b}) end,
        toColor3 = exportNative("Color3", function(rgb: Components)
            local colors = assert(geometryTypes().Color3, "native Color3 construction requires the host Color3 datatype")
            return colors.fromRGB(rgb[1], rgb[2], rgb[3])
        end),
        toEnum = function(kind: string, value: any): any
            if kinds[value] ~= kind then return nil end
            return nativeEnum(kind, value[1])
        end,
        toVector3 = toVector3,
        toCFrame = toCFrame,
        vector = vector, pose = pose, position = position,
        literal = seal, fromFrame = fromFrame, nativeFrame = nativeFrame,
        delta = function(a: Components,b: Components) return vector(a[1]-b[1],a[2]-b[2],a[3]-b[3]) end,
        add = function(a: Components, b: Components) return vector(a[1]+b[1], a[2]+b[2], a[3]+b[3]) end,
        scale = function(v: Components, s: number) return vector(v[1]*s, v[2]*s, v[3]*s) end,
        dot = function(a: Components, b: Components) return finite(a[1]*b[1] + a[2]*b[2] + a[3]*b[3]) end,
        cross = crossVec,
        magnitude = function(v: Components) return finite(math.sqrt(v[1]*v[1] + v[2]*v[2] + v[3]*v[3])) end,
        distance = function(a: Components, b: Components)
            local dx, dy, dz = a[1]-b[1], a[2]-b[2], a[3]-b[3]
            return finite(math.sqrt(dx*dx + dy*dy + dz*dz))
        end,
        unit = unitVec,
        lerpVector = function(a: Components, b: Components, t: number)
            return vector(a[1]+(b[1]-a[1])*t, a[2]+(b[2]-a[2])*t, a[3]+(b[3]-a[3])*t)
        end,
        lookAt = lookAtPose,
        lerpPose = lerpPose,
        rightVector = function(p: Components) return vector(p[4], p[7], p[10]) end,
        upVector = function(p: Components) return vector(p[5], p[8], p[11]) end,
        lookVector = function(p: Components) return vector(-p[6], -p[9], -p[12]) end,
        x = function(v: Components) return v[1] end,
        y = function(v: Components) return v[2] end,
        z = function(v: Components) return v[3] end,
        toWorld = function(a: Components,b: Components) return transformPose(a,b,false) end,
        toLocal = function(a: Components,b: Components) return transformPose(a,b,true) end,
        pointToWorld = function(a: Components,b: Components) return transformVector(a,b,false,true) end,
        directionToWorld = function(a: Components,b: Components) return transformVector(a,b,false,false) end,
        pointToLocal = function(a: Components,b: Components) return transformVector(a,b,true,true) end,
        nativePointToLocal = nativePointToLocal,
        directionToLocal = function(a: Components,b: Components) return transformVector(a,b,true,false) end,
        pivot = function(m: EngineHandle)
            return fromFrame(rawHandle(m,"Model"):GetPivot())
        end,
        pivotTo = function(m: EngineHandle,p: Components): true
            rawHandle(m,"Model"):PivotTo(nativeFrame(p))
            return true
        end,
        blockcast = blockcast,
        raycast = raycast,
        raycastAll = function(origin: Components, d: Components) return raycast(origin, d, nil) end,
        partsInBox = partsInBox,
        partsInRadius = partsInRadius,
        hitDistance = function(h: Components) return h[1] end,
        hitPosition = function(h: Components) return vector(h[2],h[3],h[4]) end,
        hitNormal = function(h: Components) return vector(h[5],h[6],h[7]) end,
        findModel = function(root: EngineHandle,path: {string}) return find(root,path,"Model") end,
        findModelRef = function(root: EngineHandle,path: {string}) return find(root,path,"ObjectValue") end,
        hullSize = function(root: EngineHandle): Components?
            local size: any = sessionRaw(root):GetAttribute("HullSize")
            local vectorType: string = "Vector3"
            if typeof(size) ~= vectorType then return nil end
            if size.X > 0 and size.X <= 512 and size.Y > 0 and size.Y <= 512 and size.Z > 0 and size.Z <= 512 then
                return vector(size.X,size.Y,size.Z)
            end
            return nil
        end,
        findFolder = function(root: EngineHandle,path: {string}) return find(root,path,"Folder") end,
        heartbeat = function(owner: any,handler: (number) -> any) return register(owner,nil,handler) end,
        renderStep = function(owner: any,priority: number,handler: (number) -> any) return register(owner,priority,handler) end,
    })
end
