-- One-use Studio integration. Restrict the linked modules to a dedicated
-- random scope, one synthetic user and no marketplace or player services.
local run = game:GetService("RunService")
assert(run:IsStudio() and run:IsEdit(), "Studio Edit only")
assert(game.PlaceId == PLACE_ID and game.GameId == UNIVERSE_ID, "wrong target")
local token = "RUN_ID"
local user = SYNTHETIC_USER
local scope, key = "p_" .. token, "User_SYNTHETIC_USER"
local name = "PristineReadiness_v1"
local db = game:GetService("DataStoreService"):GetDataStore(name, scope)
local json = game:GetService("HttpService")
local options = Instance.new("DataStoreGetOptions")
options.UseCache = false
local function read()
    return db:GetAsync(key, options)
end
local function ours(info)
    return info and info:GetMetadata().pristine_probe == token
end

local written, confirmed = 0, 0
local proposed, missing
local function confirmationRequired(revision)
    return revision == 2 or revision == 4
end
local proxy = {}
function proxy:GetAsync(k, opts)
    assert(k == key and opts.UseCache == false)
    local raw, info = db:GetAsync(k, opts)
    assert(raw == nil or ours(info), "unrelated profile")
    if missing then
        assert(raw == missing, "wrong confirmation")
        missing = nil
    end
    -- If the host lost the reply before our wrapper could drop it, this is
    -- still the first observation of the exact proposal. Count it once.
    if raw then
        local revision = json:JSONDecode(raw).revision
        if revision ~= written then
            assert(revision == written + 1 and raw == proposed, "unexpected profile change")
            if confirmationRequired(revision) then confirmed += 1 end
            written = revision
        end
    end
    return raw, info
end
function proxy:UpdateAsync(k, transform)
    assert(k == key and not missing and written < 5)
    local saved = db:UpdateAsync(k, function(old, info)
        if (old ~= nil or info ~= nil) and not ours(info) then return nil end
        local value, ids, metadata = transform(old, info)
        if value == nil then return nil end
        assert(#ids == 1 and ids[1] == user, "user association lost")
        if old == nil then
            assert(written == 0, "missing profile")
            metadata = {pristine_probe = token}
        end
        assert(metadata.pristine_probe == token, "metadata lost")
        -- Cleanup is required from the first proposal. A call may commit
        -- without returning or retry the transform with a different value.
        proposed = value
        return value, ids, metadata
    end)
    if saved ~= nil then
        local revision = json:JSONDecode(saved).revision
        assert(revision == written + 1 and saved == proposed, "unexpected saved profile")
        -- Lose the grant response, then the recovery claim response. Require
        -- each result to be confirmed through an uncached read before any write.
        if confirmationRequired(revision) then
            missing = saved
            error("simulated lost response")
        end
        written = revision
    end
    return saved
end
local data = {GetDataStore = function(_, requested, requestedScope)
    assert(requested == name and requestedScope == nil)
    return proxy
end}
local hooks = {}
local host = {
    GetService = function(_, service)
        if service == "DataStoreService" then return data end
        assert(service == "Workspace" or service == "HttpService", "unexpected service " .. service)
        return game:GetService(service)
    end,
    BindToClose = function(_, fn) table.insert(hooks, fn) end,
}
local function loadModule(game)
    -- LINKED_MODULE
end

local function verify(result, count, balance, generation)
    assert(result.tag == "Ok", "unexpected profile error: " .. tostring(result.p_0))
    assert(written == count and not missing and confirmed == generation, "unexpected write count")
    local raw, info = read()
    assert(ours(info) and #info:GetUserIds() == 1 and info:GetUserIds()[1] == user)
    local doc = json:JSONDecode(raw)
    assert(doc.user == user and doc.version == 1 and doc.revision == count and doc.payload == balance)
    assert(doc.generation.owner == "" and doc.generation.generation == generation and doc.generation.until_ms == 0)
    local sale = doc.purchases[token]
    assert(sale.product == 81 and sale.spent == 7)
end

local ok, issue = pcall(function()
    local raw, info = read()
    assert(raw == nil and info == nil, "test key is already in use")
    verify(loadModule(host).first(user, token), 3, "9", 1)
    verify(loadModule(host).restart(user, token), 5, "12", 2)
end)
local drained = true
for _, hook in hooks do
    if not pcall(hook) then drained = false end
end
if proposed then
    local removed = false
    for attempt = 1, 3 do
        removed = pcall(function()
            local value, info = read()
            if value ~= nil then
                assert(ours(info), "foreign data, refusing removal")
                db:RemoveAsync(key)
            end
            assert(read() == nil, "profile still present")
        end)
        if removed then break end
        if attempt < 3 then task.wait(attempt) end
    end
    assert(removed, "CHECK CLEANUP " .. scope .. " " .. key)
end
assert(ok, "profile recovery failed: " .. tostring(issue))
assert(#hooks == 2 and drained, "realm teardown failed")
return "passed: two realms, five commits, two confirmed lost replies, one grant, 12 credits, profile removed and absent"
