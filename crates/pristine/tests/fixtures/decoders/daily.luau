local fs = require("@lune/fs")
local luau = require("@lune/luau")
for level = 0, 2 do
    local api = luau.load(luau.compile(fs.readFile("module.luau"), {optimizationLevel=level}))()
    local raw = {claimedCount=1, lastClaimDay=20000, old=true}
    local result = assert(api.decodeDaily(raw))
    raw.claimedCount = 8
    assert(api.count(result) == 1 and api.valid(result) and table.isfrozen(result))
    assert(not api.valid(assert(api.decodeDaily(raw))))
    assert(api.valid(assert(api.decodeDaily({claimedCount=0,lastClaimDay=-1}))))
    assert(api.decodeDaily(nil) == nil)
    assert(api.decodeDaily(false) == nil)
    assert(api.decodeDaily({claimedCount=0}) == nil)
    for _, count in {"0", 0.5, 0/0, math.huge, -math.huge, 2^53, -(2^53)} do
        assert(api.decodeDaily({claimedCount=count,lastClaimDay=-1}) == nil)
    end
    for _, count in {2^53-1, -(2^53-1)} do
        assert(api.count(assert(api.decodeDaily({claimedCount=count,lastClaimDay=-1}))) == count)
    end
    local meta = setmetatable({}, {__index=function() error("metamethod invoked") end})
    assert(api.decodeDaily(meta) == nil and api.decodeNames(meta) == nil)
    assert(api.decodeFlag(false) == false and api.decodeFlag(0) == nil)
    local names = {"Gem","Pearl"}
    local items = assert(api.decodeNames(names))
    names[1] = "changed"
    assert(items[1] == "Gem" and items[2] == "Pearl" and table.isfrozen(items))
    assert(api.decodeNames({[1]="Gem",[3]="Pearl"}) == nil)
    assert(api.decodeNames({[1]="Gem",admin=true}) == nil)
    assert(api.decodeNames({[2^40]="Gem"}) == nil)
    assert(api.decodeNames({true}) == nil)
    local nested = assert(api.decodeHistory({raw}))
    raw.claimedCount = 6
    assert(api.count(nested[1]) == 8)
    assert(not pcall(api.count, raw))
end
