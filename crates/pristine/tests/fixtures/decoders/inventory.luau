local fs = require("@lune/fs")
local luau = require("@lune/luau")
for level = 0, 2 do
    local api = luau.load(luau.compile(fs.readFile("module.luau"), {optimizationLevel = level}))()
    local a, b = "Anchor\000\255", "Anchor\000\254"
    local old = {[a] = 2, [b] = 3, n = 1}
    local captured = assert(api.decodeV1(old))
    old[a] = -1
    local v1 = assert(api.migrate_v1(captured))
    assert(table.isfrozen(v1.f_stacks) and v1.f_stacks[a.."|0"].f_count == 2)
    assert(v1.f_stacks[b.."|0"].f_asset == b and v1.f_stacks["n|0"].f_count == 1)
    assert(api.migrate_v1(assert(api.decodeV1(old))) == nil and old[a] == -1)
    local limit = 2^53 - 1
    local first = {asset = a, count = limit - 2, obsolete = true}
    local raw = {["\255"] = first, ["\000"] = {asset = a, count = 3}, [""] = {asset = b, count = 1}}
    local input = assert(api.decodeV2(raw))
    first.asset = "other"
    local plan = assert(api.migrate_v2(input))
    assert(plan.f_stacks[a.."|0"].f_count == limit and plan.f_stacks[b.."|0"].f_count == 1)
    assert(plan.f_aliases["\255"] == a.."|0" and plan.f_aliases["\000"] == a.."|0" and plan.f_aliases[""] == b.."|0")
    assert(api.migrate_v2(assert(api.decodeV2({a={asset="", count=1}}))) == nil)
    assert(api.migrate_v2(assert(api.decodeV2({a={asset=string.rep("\255",101), count=1}}))) == nil)
    assert(api.decodeV2({a={asset=a, count=0.5}}) == nil)
    local full = {}
    for i = 1, 2000 do full["\255"..i] = i end
    local all = assert(api.migrate_v1(assert(api.decodeV1(full))))
    for asset, count in full do assert(all.f_stacks[asset.."|0"].f_count == count) end
    full.overflow = 1
    assert(api.decodeV1(full) == nil)
end
