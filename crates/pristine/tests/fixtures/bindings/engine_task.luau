local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local tree = rbx.deserializePlace(fs.readFile("output.rbxlx"))
local queue, cache, writes = {}, {}, {}
local shutdown, held
local paused, shutdownReturned = false, false
local drops, calls = 0, 0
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
local function wrap(inst)
    return {
        instance = inst,
        GetService = function(_, n) return wrap(inst:GetService(n)) end,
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
    task = {defer = defer},
    typeof = function(v) return if v == raw then "Instance" else typeof(v) end,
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
assert(admitted.completion.await().tag == "Cancelled" and shutdownReturned and drops == 1)
assert(table.concat(writes, ",") == "cleanup", table.concat(writes, ","))
