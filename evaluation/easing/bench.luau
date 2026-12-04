-- Module paths are relative to this driver. Use ordinary ModuleScript-style
-- require for both sides so timed calls stay in the same Luau environment.
local args = require("@lune/process").args
local candidate = require(args[1] or "../../target/easing")
local baseline = require("./stock")
local function measure(api, bounded)
    local lerp = if bounded then api.lerpUI else api.lerp
    local quadOut = if bounded then api.quadOutUI else api.quadOut
    local clamp01, outCubic, smoothstep = api.clamp01, api.outCubic, api.smoothstep
    local sum = 0
    local start = os.clock()
    for i = 1, 200000 do
        local t = i % 1000 / 1000
        sum += clamp01(t) + lerp(12, 150, t) + quadOut(t) + outCubic(t) + smoothstep(t)
    end
    return (os.clock() - start) * 1000, sum
end
local bounded = args[2] == "bounded"
print("stock_ms,pristine_ms")
for i = 1, 6 do
    local stock, a, compiled, b
    if i % 2 == 1 then
        stock, a = measure(baseline, false)
        compiled, b = measure(candidate, bounded)
    else
        compiled, b = measure(candidate, bounded)
        stock, a = measure(baseline, false)
    end
    assert(a == b, "different accumulated results")
    print(string.format("%.3f,%.3f", stock, compiled))
end
