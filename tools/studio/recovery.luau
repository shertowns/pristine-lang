-- Template for prepare-recovery.py. A one-use, explicitly scoped Studio probe.
local run = game:GetService("RunService")
assert(run:IsStudio() and run:IsEdit(), "Studio Edit only")
assert(game.PlaceId == PLACE_ID and game.GameId == UNIVERSE_ID, "wrong target")
local first, second = "ok_RUN_ID", "bad_RUN_ID"
local store = game:GetService("DataStoreService"):GetDataStore("PristineReadiness_v1")
local options = Instance.new("DataStoreGetOptions")
options.UseCache = false
local function read(key)
    return store:GetAsync(key, options)
end

-- Keep BindToClose local to the probe. No scripts or instances are installed.
local hooks = {}
local dataModel = game
local host = {
    GetService = function(_, name) return dataModel:GetService(name) end,
    BindToClose = function(_, fn) table.insert(hooks, fn) end,
}
local function loadModule(game)
    -- LINKED_MODULE
end

local function expect(result, expected)
    assert(result.tag == "Ok", "unexpected service error: " .. tostring(result.p_0))
    assert(result.p_0 == expected, "unexpected service result")
end

local touched = {}
local function exercise()
    for _, key in {first, second} do
        assert(read(key) == nil, "test key is already in use")
    end
    local api = loadModule(host)
    local seed = Instance.new("DataStoreSetOptions")
    seed:SetMetadata({origin = "pristine-recovery"})
    table.insert(touched, first)
    store:SetAsync(first, '{"schema":1,"coins":0,"receipts":{}}', {}, seed)
    -- Lose the first response. A fresh realm retries against the actual store.
    api.attempt(first, "one", 9)
    local restarted = loadModule(host)
    expect(restarted.confirm(first, "one", 9), 9)
    expect(restarted.attempt(first, "one", 9), nil)
    expect(restarted.attempt(first, "one", 17), nil)
    assert(restarted.confirm(first, "one", 17).tag == "Err", "conflicting amount acknowledged")
    local nextResult = restarted.attempt(first, "two", 3)
    assert(nextResult.tag == "Ok" and type(nextResult.p_0) == "string")
    expect(api.confirm(first, "one", 9), 12)
    expect(restarted.confirm(first, "two", 3), 12)
    local raw, info = read(first)
    assert(raw == nextResult.p_0 and info:GetMetadata().origin == "pristine-recovery", "metadata lost")
    table.insert(touched, second)
    store:SetAsync(second, "damaged")
    expect(restarted.attempt(second, "one", 9), nil)
    assert(restarted.confirm(second, "one", 9).tag == "Err" and read(second) == "damaged")
end

local ok, issue = pcall(exercise)
local drained = true
for _, hook in hooks do
    if not pcall(hook) then drained = false end
end
local residual = {}
for _, key in touched do
    local removed = false
    for attempt = 1, 3 do
        removed = pcall(function()
            store:RemoveAsync(key)
            assert(read(key) == nil)
        end)
        if removed then break end
        if attempt < 3 then task.wait(attempt) end
    end
    if not removed then table.insert(residual, key) end
end
assert(#residual == 0, "CLEANUP REQUIRED " .. table.concat(residual, " "))
assert(ok, "cleaned " .. #touched .. " keys, test failed: " .. tostring(issue))
assert(#hooks == 2 and drained, "realm teardown failed")
return "passed: two realms, lost reply, duplicate, conflict, metadata, corrupt input, both keys removed and absent"
