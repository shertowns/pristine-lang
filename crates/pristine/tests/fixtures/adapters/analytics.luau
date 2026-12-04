local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local tree = rbx.deserializePlace(fs.readFile("place.rbxlx"))
local store = require("./offline").new()
local player = {ClassName="Player", UserId=7}
local events, attempts, fail = {}, 0, false
local analytics = {
    LogCustomEvent = function(_, recipient, name, value, fields)
        assert(recipient == player and fields == nil)
        attempts += 1
        if fail then error("injected delivery failure") end
        table.insert(events, {name=name, value=value})
    end,
}
local function wrap(inst)
    return {
        instance=inst,
        GetService=function(_, name)
            if name == "AnalyticsService" then return analytics end
            return wrap(inst:GetService(name))
        end,
        WaitForChild=function(_, name) return wrap(assert(inst:FindFirstChild(name))) end,
        BindToClose=function() end,
    }
end
local env = {
    game=wrap(tree), task=require("@lune/task"),
    typeof=function(v) return if v == player then "Instance" else typeof(v) end,
}
env.require = function(target)
    return luau.load(target.instance.Source, {environment=env, injectGlobals=true})()
end
local api = env.require(wrap(tree.ServerStorage.Purchase))
local buyer = assert(api["$engineHandle"](player))
local update = api["$store"](store.update)
local function buy(id)
    local reply = update("7", api.request(id, "potion", buyer))
    if reply.status == "Confirmed" then api.confirmed(buyer, reply.outcome) end
    return reply
end
store.control.afterProposal = function(key) store.seed(key, nil) end
local first = buy("first")
assert(store.control.attempts == 2 and store.control.commits == 1)
assert(first.status == "Confirmed" and first.outcome.tag == "Granted" and first.outcome.p_0 == 16)
assert(attempts == 1 and #events == 1 and events[1].name == "PurchaseConfirmed" and events[1].value == 1)
fail = true
local second = buy("second")
assert(attempts == 2 and #events == 1)
assert(second.status == "Confirmed" and second.outcome.tag == "Granted" and second.outcome.p_0 == 12)
assert(store.rows["7"].fields["10"] == 12 and store.rows["7"].fields["20"].potion == 2)
store.control.loseConfirmation = true
assert(buy("third").status == "Pending" and attempts == 2)
