local rbx = require("@lune/roblox")
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local mock = require("./offline").new()
local place = rbx.deserializePlace(fs.readFile("receipts.rbxlx"))
local queue = {}
local online = { [41] = {}, [53] = {} }
local decisions = {NotProcessedYet = {}, PurchaseGranted = {}}
local clock = {defer = function(fn) table.insert(queue, fn) end}
local function pump()
    while #queue > 0 do table.remove(queue, 1)() end
end
local function start(fn)
    local answer = {}
    local co = coroutine.create(function() answer.value = fn(); answer.done = true end)
    assert(coroutine.resume(co))
    pump()
    return answer
end
local hold, held
local writes = function() return mock.control.commits end
local function boot()
    local market = {}
    local shut
    local game = {
        BindToClose = function(_, h) shut = h end,
        GetService = function(_, name)
            if name == "ServerStorage" then return {WaitForChild = function(_, child) return assert(place.ServerStorage:FindFirstChild(child)) end} end
            if name == "MarketplaceService" then return market end
            if name == "Players" then return {GetPlayerByUserId = function(_, id) return online[id] end} end
            assert(name == "DataStoreService")
            return {GetDataStore = function(_, target)
                assert(target == "wallets")
                return {UpdateAsync = function(_, key, transform)
                    local saved = mock.update(key, transform)
                    if hold then
                        hold, held = false, coroutine.running()
                        coroutine.yield()
                    end
                    return saved
                end}
            end}
        end,
    }
    local env = {game=game, task=clock, warn=error, Enum={ProductPurchaseDecision=decisions}}
    env.require = function(inst)
        assert(inst == place.ServerStorage.Purchase)
        return luau.load(inst.Source, {environment=env, injectGlobals=true})()
    end
    luau.load(place.ServerScriptService.Bootstrap.Source, {environment=env, injectGlobals=true})()
    return {receipt=assert(market.ProcessReceipt), close=assert(shut)}
end
local a, b = boot(), boot()
local function send(host, purchase, player, product)
    return start(function() return host.receipt({PurchaseId=purchase, PlayerId=player, ProductId=product}) end)
end
local grant, pending = decisions.PurchaseGranted, decisions.NotProcessedYet
assert(send(a, "offline", 17, 123).value == pending)
assert(send(a, "invalid", 0/0, 123).value == pending)
assert(send(a, "", 41, 123).value == pending)
assert(send(a, "unknown", 41, 12).value == pending)
assert(writes() == 0)
mock.control.loseConfirmation = true
assert(send(a, "once", 41, 123).value == pending)
assert(mock.rows["41"].fields["1"] == 50 and writes() == 1)
assert(send(b, "once", 41, 123).value == grant and writes() == 1)
assert(send(b, "once", 41, 12).value == pending and writes() == 1)
assert(send(b, "once", 53, 123).value == grant and mock.rows["53"].fields["1"] == 50)
local first
mock.control.afterProposal = function() first = coroutine.running(); coroutine.yield() end
local slow = send(a, "compete", 41, 123)
assert(first and not slow.done)
assert(send(b, "compete", 41, 123).value == grant)
assert(coroutine.resume(first)); pump()
assert(slow.value == grant and mock.rows["41"].fields["1"] == 100 and writes() == 3)
hold = true
local delayed = send(a, "closing", 41, 123)
local shutdown = start(a.close)
assert(held and not delayed.done and not shutdown.done and writes() == 4)
assert(coroutine.resume(held)); pump()
assert(shutdown.done and delayed.value == pending)
assert(send(a, "closed", 41, 123).value == pending and writes() == 4)
assert(send(b, "closing", 41, 123).value == grant and mock.rows["41"].fields["1"] == 150)
local old = table.clone(mock.rows["41"])
old.version = 2
mock.seed("41", old)
assert(send(b, "future", 41, 123).value == pending and mock.rows["41"] == old)
print("receipts stay pending until one durable grant is confirmed")
