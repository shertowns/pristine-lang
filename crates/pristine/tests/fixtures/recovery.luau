-- Real linked service adapter, deterministic contention and transport faults.
local fs, luau, process = require("@lune/fs"), require("@lune/luau"), require("@lune/process")
local code = fs.readFile(process.args[1])
local level = tonumber(process.args[2])
local shutdown = {}
local current, cancel, busy, lost, offline = nil, false, false, true, false
local lastUsers, lastMetadata
local store = {}

function store:GetAsync(key, options)
    assert(key == "synthetic")
    if offline then error("read unavailable", 0) end
    if options == nil or options.UseCache ~= false then return nil end -- stale cache
    return current
end
local function info(id)
    return {
        GetUserIds = function() return {id} end,
        GetMetadata = function() return {version = id} end,
    }
end
function store:UpdateAsync(key, fn)
    assert(key == "synthetic")
    if busy then
        local first, ids, metadata = fn(current, info(1))
        assert(first and ids[1] == 1 and metadata.version == 1)
        -- Discard the first proposal. A separate worker commits three coins.
        current = '{"coins":12,"receipts":{"other":3,"x":9},"schema":1}'
        busy = false
    end
    local nextValue, ids, metadata = fn(current, if current then info(2) else nil)
    if nextValue == nil then
        cancel = true
        assert(ids == nil and metadata == nil)
        return nil
    end
    current, lastUsers, lastMetadata = nextValue, ids, metadata
    if lost then
        lost = false
        error("result lost after commit", 0)
    end
    return current
end
local service = {}
function service:GetDataStore(name)
    assert(name == "PristineReadiness_v1")
    return store
end
local host = {}
function host:BindToClose(fn) table.insert(shutdown, fn) end
function host:GetService(name)
    assert(name == "DataStoreService")
    return service
end
local env = {
    game = host, _G = {}, task = require("@lune/task"),
    warn = function(x) error(x, 0) end,
    Instance = {new = function(name)
        assert(name == "DataStoreGetOptions")
        return {UseCache = true}
    end},
}
local function load()
    return luau.load(luau.compile(code, {optimizationLevel = level}), {environment = env, injectGlobals = true})()
end
local function check(r, tag, value)
    assert(r.tag == tag and r.p_0 == value, tostring(r.tag) .. ": " .. tostring(r.p_0))
end
local initial = load()
check(initial.attempt("synthetic", "x", 9), "Err", "result lost after commit")
assert(lastUsers == nil and lastMetadata == nil)
local second = load()
offline = true
check(second.confirm("synthetic", "x", 9), "Err", "read unavailable")
offline = false
check(second.confirm("synthetic", "x", 9), "Ok", 9)
local saved = current
check(second.attempt("synthetic", "x", 9), "Ok", nil)
assert(cancel and current == saved)
busy = true
local accepted = second.attempt("synthetic", "y", 4)
check(accepted, "Ok", current)
assert(not busy and lastUsers[1] == 2 and lastMetadata.version == 2)
for id, amount in {x = 9, other = 3, y = 4} do
    check(initial.confirm("synthetic", id, amount), "Ok", 16)
end
check(initial.confirm("synthetic", "x", 90), "Err", "unconfirmed")
for _, invalid in {false, 0, {}, string.char(255)} do
    current = invalid
    assert(second.attempt("synthetic", "x", 9).tag == "Err")
    assert(current == invalid and second.confirm("synthetic", "x", 9).tag == "Err")
end
assert(#shutdown == 2)
for _, close in shutdown do close() end
print("recovered")
