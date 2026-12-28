local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local tree = rbx.deserializePlace(fs.readFile("output.rbxlx"))
local queue, cache, writes = {}, {}, {}
local shutdown, held, deliver
local paused, shutdownReturned = false, false
local drops, calls = 0, 0
local args = require("@lune/process").args
local registering, failure = args[1] == "subscribe", args[2]
local reports = {}
local disconnected = 0
local service = {ClassName = "MessagingService"}
local connections = {}
local raw = setmetatable({ClassName = "Folder"}, {
    __newindex = function(_, key, value)
        assert(key == "Name")
        table.insert(writes, value)
    end,
})
local function rawWait(_, name, timeout)
    assert(name == "late" and timeout == 1)
    calls += 1
    if paused then
        held = coroutine.running()
        coroutine.yield()
    end
    return raw
end
rawset(raw, "WaitForChild", rawWait)
function service:IsA(kind) return kind == self.ClassName end
function service:SubscribeAsync(topic, callback)
    assert(topic == "news" and type(callback) == "function")
    deliver = callback
    assert(deliver("active") == "active")
    rawWait(self, "late", 1)
    if paused and failure == "error" then error("subscription failed", 0) end
    if paused and failure == "invalid" then return nil end
    local link = {}
    connections[link] = true
    function link:Disconnect()
        assert(connections[self], "double disconnect")
        connections[self] = nil
        disconnected += 1
    end
    return link
end
local function wrap(inst)
    return {
        instance = inst,
        GetService = function(_, n)
            if registering and n == "MessagingService" then return service end
            return wrap(inst:GetService(n))
        end,
        WaitForChild = function(_, n) return wrap(assert(inst:FindFirstChild(n))) end,
        BindToClose = function(_, f) shutdown = f end,
    }
end
local function defer(f) table.insert(queue, coroutine.create(f)) end
local function flush()
    while #queue > 0 do assert(coroutine.resume(table.remove(queue, 1))) end
end
local env = {
    game = wrap(tree),
    warn = function(message) table.insert(reports, message) end,
    task = {defer = defer},
    typeof = function(v)
        if v == raw or v == service then return "Instance" end
        if connections[v] then return "RBXScriptConnection" end
        return typeof(v)
    end,
}
local function load(inst)
    return luau.load(inst.Source, {environment = env, injectGlobals = true, debugName = inst.Name})()
end
env.require = function(target)
    local inst = target.instance
    if not cache[inst] then cache[inst] = load(inst) end
    return cache[inst]
end
load(tree.ServerScriptService.Boot)
local api = assert(cache[tree.ServerStorage.App])
local handle = assert(api["$engineHandle"](raw))
api.direct(handle)
assert(calls == 1 and table.concat(writes, ",") == "continued")
assert(disconnected == (if registering then 1 else 0))
if registering then assert(deliver("closed") == nil) end
table.clear(writes)
paused = true
local admitted = api["$realm"].app.spawn({
    run = function() api.run(handle) end,
    drop = function() drops += 1 end,
})
flush()
assert(admitted.tag == "Ok" and held and calls == 2 and drops == 0 and #writes == 0)
defer(function() shutdown() shutdownReturned = true end)
flush()
assert(coroutine.status(held) == "suspended" and not shutdownReturned and drops == 0 and #writes == 0)
assert(coroutine.resume(held))
flush()
local result = admitted.completion.await()
assert(shutdownReturned and drops == 1)
if failure then
    local reason = if failure == "error" then "subscription failed" else "expected native Roblox RBXScriptConnection"
    assert(result.tag == "Panicked", result.tag)
    assert(string.find(tostring(result.panic.cause), reason, 1, true))
    assert(#reports == 1 and string.find(reports[1], reason, 1, true))
    assert(disconnected == 1)
else
    assert(result.tag == "Cancelled" and #reports == 0)
    assert(disconnected == (if registering then 2 else 0))
end
assert(table.concat(writes, ",") == "cleanup", table.concat(writes, ","))
assert(next(connections) == nil)
if registering then assert(deliver("late") == nil) end
print("engine task finished")
