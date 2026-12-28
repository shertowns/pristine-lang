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
local part = rbx.Instance.new("Part")
part.Name = "hud"
local old = client.render(run, part)
local queued = render
render(0.5)
assert(part.Name == "hud!")
assert(not pcall(render, "wrong") and not pcall(render, -1))
assert(not pcall(client.render, run, part))
client.clear(run)
local current = client.render(run, part)
old.close()
queued(-1)
assert(removals == 1 and render)
current.close()
assert(not render and removals == 2 and not pcall(current.close))
local unbind = run.UnbindFromRenderStep
local faulting = client.render(run, part)
local stale = render
function run:UnbindFromRenderStep()
    render = nil
    error("unbind failed")
end
assert(not pcall(faulting.close))
stale(-1)
run.UnbindFromRenderStep = unbind
client.render(run, part).close()
assert(removals == 3)
local simulation, animation
function run:BindToSimulation(callback)
    simulation = callback
    callback(0.5)
    assert(not pcall(callback, "wrong"))
    return connection()
end
function run:BindToAnimation(callback)
    animation = callback
    callback(0.1)
    return connection()
end
run.Heartbeat = {Connect = function(_, callback)
    callback(0.1)
    assert(not pcall(callback, -1))
    return connection()
end}
client.simulate(run).close()
client.animate(run).close()
simulation(-1)
animation(-1)
client.heartbeat(run, part).close()
assert(part.Name == "hud!!" and disconnected == 3)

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
local saved = {items = {false, 42}}
function data:UpdateAsync(key, transform)
    assert(key == "save")
    local blank = transform(nil)
    assert(blank.count == 0 and blank.first == nil)
    local traps = setmetatable({}, {__index = function() error("metamethod ran") end})
    for _, old in {false, 7, traps, {items = traps}, {items = {a = true}},
            {items = {[1] = 9, [3] = 7}}, {items = {1, extra = 9}}, {[1] = 2, items = {7}}} do
        assert(transform(old).count == 0)
    end
    local first, users, meta = transform(saved)
    assert(first.count == 2 and first.first == false and users[1] == 7 and meta.schema == 2)
    assert(saved.count == nil and saved.items[2] == 42)
    return transform({items = {"new"}})
end
local updated = server.save(data)
assert(updated.n == 3 and updated[1].first == "new" and updated[1].count == 1)
local hash = fake("MemoryStoreHashMap")
function hash:UpdateAsync(key, transform, ttl)
    assert(key == "save" and ttl == 60 and select("#", transform(saved)) == 1)
    return transform(saved)
end
assert(server.hash(hash).value.count == 2)
local sorted = fake("MemoryStoreSortedMap")
function sorted:UpdateAsync(key, transform, ttl)
    assert(key == "save" and ttl == 60)
    return transform(saved, 12)
end
local result = server.sorted(sorted)
assert(result.n == 2 and result[1].first == false and result[2] == 12)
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
assert(receipt({}) == rbx.Enum.ReceiptDecision.NotProcessedYet)
local firstProcess = server.process(market)
local queuedProcess = market.ProcessReceipt
local nextProcess = server.process(market)
firstProcess.close()
assert(queuedProcess({}) == rbx.Enum.ProductPurchaseDecision.NotProcessedYet)
local activeProcess = market.ProcessReceipt
assert(activeProcess({PlayerId = 7}) == rbx.Enum.ProductPurchaseDecision.PurchaseGranted)
nextProcess.close()
assert(market.ProcessReceipt == nil and activeProcess({}) == rbx.Enum.ProductPurchaseDecision.NotProcessedYet)
local messages = fake("MessagingService")
local deliver
function messages:SubscribeAsync(topic, callback)
    assert(topic == "news" and callback(false) == false)
    deliver = callback
    return connection()
end
local sub = server.subscribe(messages)
assert(disconnected == 4 and deliver("now") == "now")
sub.close()
assert(disconnected == 5 and not pcall(sub.close) and deliver("late") == nil)
function messages:SubscribeAsync(_, cb) deliver = cb return nil end
local ok, failure = pcall(server.subscribe, messages)
assert(not ok and string.find(tostring(failure), "expected native Roblox RBXScriptConnection", 1, true))
assert(deliver("invalid") == nil)
function messages:SubscribeAsync(_, cb) deliver = cb error("registration failed") end
ok, failure = pcall(server.subscribe, messages)
assert(not ok and string.find(tostring(failure), "registration failed", 1, true))
assert(disconnected == 5 and deliver("failed") == nil)
print("passed")
