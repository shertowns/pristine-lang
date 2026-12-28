local fs, luau, process = require("@lune/fs"), require("@lune/luau"), require("@lune/process")
local rbx = require("@lune/roblox")
local kinds, disconnected = {}, 0
local env = {game = rbx.Instance.new("DataModel")}
for k, v in rbx do env[k] = v end
env.typeof = function(v) return kinds[v] or typeof(v) end
local function load(name)
    local path = process.args[1] .. "/" .. name .. ".luau"
    local bytecode = luau.compile(fs.readFile(path), {optimizationLevel = tonumber(process.args[2])})
    return luau.load(bytecode, {environment = env, injectGlobals = true})()
end
local function fake(class)
    local obj = {ClassName = class}
    function obj:IsA(kind) return class == kind or kind == "Instance" end
    kinds[obj] = "Instance"
    return obj
end
local function connection()
    local link = {}
    kinds[link] = "RBXScriptConnection"
    function link:Disconnect()
        assert(kinds[self] == "RBXScriptConnection")
        kinds[self] = nil
        disconnected += 1
    end
    return link
end

local client = load("client")
local run, render, removals = fake("RunService"), nil, 0
function run:BindToRenderStep(name, priority, callback)
    assert(name == "hud" and priority == 10 and render == nil)
    render = callback
end
function run:UnbindFromRenderStep(name)
    assert(name == "hud" and render)
    render = nil
    removals += 1
end
local old = client.render(run)
local queued = render
render(0.5)
assert(not pcall(render, "wrong") and not pcall(render, -1))
assert(not pcall(client.render, run))
client.clear(run)
local current = client.render(run)
old.close()
queued(-1)
assert(removals == 1 and render)
current.close()
assert(not render and removals == 2 and not pcall(current.close))
function run:BindToSimulation(callback)
    callback(0.5)
    assert(not pcall(callback, "wrong"))
    return connection()
end
run.Heartbeat = {Connect = function(_, callback)
    callback(0.1)
    assert(not pcall(callback, -1))
    return connection()
end}
client.simulate(run).close()
client.heartbeat(run).close()
assert(disconnected == 2)

local server = load("server")
local data = fake("GlobalDataStore")
function data:UpdateAsync(key, transform)
    assert(key == "balance")
    local empty = table.pack(transform(nil, nil))
    assert(empty.n == 4 and empty[1] == 1 and empty[2] == nil and empty[3] == false)
    return transform(41, "newer")
end
local changed = server.update(data)
assert(changed.n == 4 and changed[1] == 42 and changed[2] == "newer" and changed[3] == false and changed[4] == nil)
local market, receipt = fake("MarketplaceService"), nil
function market:BindReceiptHandler(transaction, callback)
    assert(transaction == rbx.Enum.ReceiptType.DeveloperProduct)
    assert(not pcall(callback, 7))
    receipt = callback
    return connection()
end
function data:UpdateAsync(key, transform)
    assert(key == "received")
    coroutine.yield("waiting for store")
    return transform(false)
end
local handler = server.receive(market, data)
local purchase = coroutine.create(receipt)
local started, waiting = coroutine.resume(purchase, {PlayerId = 7})
assert(started and waiting == "waiting for store", tostring(waiting))
local done, decision = coroutine.resume(purchase)
assert(done and decision == rbx.Enum.ReceiptDecision.Processed, tostring(decision))
handler.close()
local messages = fake("MessagingService")
function messages:SubscribeAsync(topic, callback)
    assert(topic == "news" and callback(false) == false)
    return connection()
end
local sub = server.subscribe(messages)
assert(disconnected == 3)
sub.close()
assert(disconnected == 4 and not pcall(sub.close))
function messages:SubscribeAsync() return nil end
local ok, failure = pcall(server.subscribe, messages)
assert(not ok and string.find(tostring(failure), "expected native Roblox RBXScriptConnection", 1, true))
function messages:SubscribeAsync() error("registration failed") end
ok, failure = pcall(server.subscribe, messages)
assert(not ok and string.find(tostring(failure), "registration failed", 1, true))
assert(disconnected == 4)
print("passed")
