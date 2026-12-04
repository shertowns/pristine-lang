local source = require("@lune/fs").readFile("module.luau")
local instantiate = require("@lune/luau").load(source)
local api = instantiate()
local manifest = require("@lune/serde").decode("json", require("@lune/fs").readFile("abi.json"))
for name in manifest.exports do
    assert(api[name] ~= nil, "missing Luau export " .. name)
end
for name in api do
    assert(manifest.exports[name], "undocumented Luau export " .. name)
end

local hold = api.fresh()
local rows = api.held(hold)
local row = rows[1]
assert(#rows == 1 and rawget(row, "f_asset") == "coin" and rawget(row, "asset") == nil)
assert(row.f_tier == 2 and row.f_displayName == "Coin" and row.f_rarity == "rare")
assert(table.isfrozen(row) and table.isfrozen(hold))
assert(not pcall(function() row.f_asset = "edited" end))
assert(api.flag(hold) == false and api.absent() == nil)
assert(api.CAPACITY == 2)

local writable = api.newHold()
assert(writable.flagged == false and writable.finds[1].asset == "coin")
writable.finds[1].asset = "gem"
table.insert(writable.finds, {asset = "second"})
assert(api.newHold().finds[1].asset == "coin")
local checked = assert(api.decodeFind(writable.finds[1]))
assert(table.isfrozen(checked) and api.asset(checked) == "gem")
assert(api.decodeFind({f_asset = "coin", tier = 2, displayName = "Coin", rarity = "rare"}) == nil)
assert(not pcall(api.asset, writable.finds[1]))
assert(not pcall(api.asset, table.freeze(table.clone(checked))))
assert(not pcall(api.held, instantiate().fresh()))
