local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local fs = require("@lune/fs")
local C, V = rbx.CFrame, rbx.Vector3
local source = fs.readFile("api.luau")

local function check(api, nativePose, nativePoint, pose, point)
    local expected = nativePose:PointToObjectSpace(nativePoint)
    local actual = api.native(pose, point)
    assert(api.x(actual) == expected.X and api.y(actual) == expected.Y and api.z(actual) == expected.Z,
        string.format("expected (%s, %s, %s), got (%s, %s, %s)",
            expected.X, expected.Y, expected.Z, api.x(actual), api.y(actual), api.z(actual)))
    return actual
end

for level = 0, 2 do
    local bytecode = luau.compile(source, {optimizationLevel = level})
    for _, env in {{}, {CFrame = C, Vector3 = V}} do
        local api = luau.load(bytecode, {environment = env, injectGlobals = true})()
        local function imported(frame, offset)
            local world = frame:PointToWorldSpace(offset)
            local pose = assert(api["$fromCFrame"](frame))
            local point = assert(api["$fromVector3"](world))
            return check(api, frame, world, pose, point), pose, point
        end

        local seam = C.new(4, -3, -7) * C.Angles(0, 1 / 129, 0)
        local at, pose, point = imported(seam, V.new(100, 0, 20))
        assert(api.x(at) == 100 and api.z(at) == 20 and api.ring(at) == 1)
        assert(api.ring(api.portable(pose, point)) == 0)
        check(api, seam, V.new(100, 0, 20), pose, at)
        for _, sign in {-1, 1} do
            local inside = imported(seam, V.new(sign * 99.99, 0, 20))
            local outside = imported(seam, V.new(sign * 100.01, 0, 20))
            assert(api.ring(inside) == 0 and api.ring(outside) == 1)
        end

        for _, base in {100, 100000, 1e7} do
            local frame = C.new(base + 4, -base, base - 7) * C.Angles(-0.74, 1.12, 0.38)
            imported(frame, V.new(-100, 83.123, 19.875))
            imported(frame, V.new(17.25, -46.5, 300))
        end

        if env.CFrame then
            local frame = api.pose(api.vector(100000.123, -20000.456, 90.75), -0.74, 1.12, 0.38)
            local world = api.vector(100063.25, -19957.625, 41.3125)
            check(api, assert(api["$toCFrame"](frame)), assert(api["$toVector3"](world)), frame, world)
            local max = 3.4028234663852886e38
            local hugePoint = api.vector(max * 2, 0, 0)
            local ok, err = pcall(api.native, frame, hugePoint)
            assert(not ok and string.find(tostring(err), "R0001: Vector3 exceeds native range", 1, true))
            local extreme = api.pose(api.vector(-max, 0, 0), 0, 0, 0)
            ok, err = pcall(api.native, extreme, api.vector(max, 0, 0))
            assert(not ok and string.find(tostring(err), "R0001: nonfinite spatial component", 1, true))
        end
    end
end
