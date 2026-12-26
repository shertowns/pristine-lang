-- Execute the entire generated Studio chunk offline, including its cleanup path.
local fs, luau, process = require("@lune/fs"), require("@lune/luau"), require("@lune/process")
local function probe(path)
    local source = fs.readFile(path)
    local ok, bad = source:match('local first, second = "ok_(%x+)", "bad_(%x+)"')
    assert(ok == bad and #ok == 32)
    return source, ok
end
local source, id = probe(process.args[1])
local other, otherId = probe(process.args[2])
assert(id ~= otherId and source:gsub(id, otherId) == other)
local first, second = "ok_" .. id, "bad_" .. id
local bytecode = luau.compile(source, {optimizationLevel = 2})

local function check(fault, expected, seeds, deletes)
    local stored, meta, removed = {}, {}, {}
    local accesses, writes, removals, waits = 0, 0, 0, 0
    local store = {}
    function store:GetAsync(key, options)
        assert((key == first or key == second) and options.UseCache == false)
        if fault == "offline" then error("read denied") end
        if fault == "occupied" and key == second then return "in use" end
        return stored[key], {
            GetMetadata = function() return meta[key] or {} end,
            GetUserIds = function() return {} end,
        }
    end
    function store:SetAsync(key, value, _, options)
        assert(key == first or key == second)
        writes += 1
        stored[key] = value
        meta[key] = if options then options.metadata else nil
        if fault == "write" then error("reply lost") end
    end
    function store:UpdateAsync(key, transform)
        local new, _, metadata = transform(self:GetAsync(key, {UseCache = false}))
        if new ~= nil then
            stored[key] = new
            meta[key] = metadata
        end
        return new
    end
    function store:RemoveAsync(key)
        removals += 1
        removed[key] = true
        if fault == "transient" and removals == 1 then error("throttled") end
        if fault == "residual" and key == first then return end -- false success
        stored[key] = nil
    end
    local run = {
        IsStudio = function() return fault ~= "live" end,
        IsEdit = function() return fault ~= "play" end,
    }
    local host = {
        PlaceId = if fault == "place" then 999 else 123,
        GameId = if fault == "universe" then 999 else 456,
    }
    function host:GetService(name)
        if name == "RunService" then return run end
        accesses += 1
        assert(name == "DataStoreService")
        return { GetDataStore = function(_, db)
            assert(db == "PristineReadiness_v1")
            return store
        end }
    end
    local env = {
        game = host, _G = {},
        task = { defer = require("@lune/task").defer, wait = function() waits += 1 end },
        Instance = { new = function(name)
            if name == "DataStoreGetOptions" then return {UseCache = true} end
            assert(name == "DataStoreSetOptions")
            return { SetMetadata = function(self, data) self.metadata = data end }
        end },
    }
    local ok, result = pcall(luau.load(bytecode, {environment = env, injectGlobals = true}))
    assert(ok == (expected == nil), tostring(result))
    assert(string.find(tostring(result), expected or "both keys removed and absent", 1, true), result)
    if fault == "live" or fault == "play" or fault == "place" or fault == "universe" then
        assert(accesses == 0)
    end
    assert(writes == seeds and removals == deletes)
    assert((removed[first] == true) == (seeds >= 1))
    assert((removed[second] == true) == (seeds >= 2))
    assert(waits == deletes - seeds)
    assert((stored[first] ~= nil) == (fault == "residual") and stored[second] == nil)
end

check("live", "Studio Edit only", 0, 0)
check("play", "Studio Edit only", 0, 0)
check("place", "wrong target", 0, 0)
check("universe", "wrong target", 0, 0)
check("occupied", "already in use", 0, 0)
check("offline", "read denied", 0, 0)
check("write", "cleaned 1 keys, test failed", 1, 1)
check("none", nil, 2, 2)
check("transient", nil, 2, 3)
check("residual", "CLEANUP REQUIRED " .. first, 2, 4)
print("scoped and cleaned")
