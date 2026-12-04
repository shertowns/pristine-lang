local fs = require("@lune/fs")
local luau = require("@lune/luau")
local source = fs.readFile("api.luau")
local function rejects(fn, x)
    local ok, err = pcall(fn, x)
    assert(not ok and string.find(tostring(err), "E0301", 1, true), tostring(err))
end
for level = 0, 2 do
    local api = luau.load(luau.compile(source, {optimizationLevel = level}))()
    for _, fn in {api.bounded, api.handler().invoke, api.verified_handler().invoke} do
        assert(1/fn(-0.0) == -math.huge)
        assert(fn(1000) == 1000)
        for _, x in {-5e-324, 1000.0000000000001, math.huge, 0/0, "1"} do rejects(fn, x) end
    end
    local ok, err = pcall(api.velocity, 1.7976931348623157e308, 0.5)
    assert(not ok and string.find(tostring(err), "R0001", 1, true), tostring(err))
    assert(api.cast(-5e-324) == 1000)
    assert(1/api.cast(-0.0) == -math.huge)
    assert(not api.positive(-0.0) and not api.positive(0) and api.positive(5e-324))
end
