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
    local inventory = {["雪\0"] = 0, [""] = 3}
    local snapshot = assert(api.decodeSmall(table.freeze(inventory)))
    assert(table.isfrozen(snapshot) and api.quantity(snapshot, "雪\0") == 0 and api.quantity(snapshot, "") == 3)
    assert(api.decodeSmall({a=0, b=1, c=2}) == nil)
    local updated = api.restock(snapshot, "Pearl", 2)
    assert(api.quantity(updated, "Pearl") == 2 and api.quantity(snapshot, "Pearl") == -1)
    assert(api.decodeInventory(snapshot) == nil and api.decodeInventory(meta) == nil)
    assert(api.decodeEmpty({}) and api.decodeEmpty({a=0}) == nil)
    for _, bad in {{[1]=0}, {x=1, [false]=2}, {[string.char(255)]=1}, {a="1"}, {x=2^53}} do
        assert(api.decodeInventory(bad) == nil)
    end
    local many = {}
    for i = 1, 2000 do many[tostring(i)] = i end
    assert(api.decodeSmall(many) == nil and api.quantity(assert(api.decodeInventory(many)), "2000") == 2000)
    many.more = 0
    assert(api.decodeInventory(many) == nil)
    local legacy = {key=raw}
    local data = assert(api.decodeLegacy(legacy))
    legacy.key = nil
    raw.claimedCount = 3
    assert(api.count(data.key) == 6 and table.isfrozen(data.key))
    assert(api.decodeLegacy({key={}}) == nil)
    local tooManyFlags = {}
    for key in many do tooManyFlags[key] = true end
    assert(api.decodeFlags({tooManyFlags}) == nil)
    local flags = assert(api.decodeFlags({{disabled=false}}))
    assert(flags[1].disabled == false and table.isfrozen(flags[1]))
    local key = string.char(0, 255)
    local value = string.char(192, 128)
    local bytes = assert(api.decodeBinary({[key]=value}))
    assert(api.lookupBinary(bytes, key) == value and api.lookupBinary(bytes, "") == "")
    assert(api.decodeBinary({[1]=value}) == nil and api.decodeBinary({[key]=false}) == nil)
end
