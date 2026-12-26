local fs = require("@lune/fs")
local luau = require("@lune/luau")
local process = require("@lune/process")
local source = fs.readFile(process.args[1])
local raw = luau.load(luau.compile(source, {optimizationLevel = 2}))()
local needle = "local nextChild = immutable_snapshot(child)"
local at = assert(string.find(source, needle, 1, true))
local counted = source:sub(1, at - 1) .. "visit(value); " .. source:sub(at)
local root
local entries, edges
local traced = luau.load(luau.compile(counted, {optimizationLevel = 2}), {environment = {
    visit = function(t)
        edges += 1
        if t == root then entries += 1 end
    end
}})()
for _, n in {0, 100, 2000} do
    entries, edges = 0, 0
    local h = traced.setup(n)
    local old = traced.read(h)
    root = old.f_inventory
    entries, edges = 0, 0
    traced.bump(h)
    local saved = traced.read(h)
    assert(saved.f_balance == 1 and old.f_balance == 0 and saved.f_inventory == root)
    local a = raw.setup(n)
    local initial = raw.read(a)
    local times = {}
    local count = 64
    for sample=0,21 do
        local start = os.clock()
        for i=1,count do raw.bump(a) end
        local elapsed = (os.clock() - start) * 1e6 / count
        if sample > 0 then table.insert(times,elapsed) end
    end
    assert(initial.f_balance == 0 and raw.read(a).f_balance == 22 * count and raw.read(a).f_inventory == initial.f_inventory)
    table.sort(times)
    print(string.format("%s n=%d entries=%d edges=%d median_us=%.3f",process.args[1],n,entries,edges,times[11]))
end
