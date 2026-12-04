--!strict
local gameModule = require("./purchase")
local host = require("./offline").new()
local control = host.control
local function server()
    local update = gameModule["$store"](host.update)
    return function(sender: number, id: string, item: string)
        return update(tostring(sender), gameModule.request(id, item))
    end
end
local buy = server()
local function old(coins: number): any
    return {schema="game.account",version=1,fields={["10"]=coins,["99"]={flag=true}},extra=83}
end
host.seed("1", old(20))
control.loseConfirmation = true
assert(buy(1, "same", "potion").status == "Pending")
assert(control.commits == 1)
local raw = host.rows["1"]
assert(raw.version == 2 and raw.fields["10"] == 16 and raw.fields["20"].potion == 1)
assert(raw.fields["99"].flag and raw.extra == 83)
local receipt = raw.fields["30"].same
assert(receipt["1"] == "potion" and receipt["2"].variant == "42")
assert(receipt["2"]["8"] == 16 and receipt["2"]["3"] == 1)

local freshServer = server()
local function granted(reply: any, balance: number, count: number)
    assert(reply.status == "Confirmed" and reply.outcome.tag == "Granted")
    assert(reply.outcome.p_0 == balance and reply.outcome.p_1 == count)
end
-- This payload was saved by a build whose declarations used another order.
host.seed("21", {schema="game.account",version=2,fields={
    ["10"]=70, ["20"]={potion=4}, ["30"]={saved={
        ["2"]={variant="42", ["3"]=2, ["8"]=80}, ["1"]="potion",
    }},
}})
granted(freshServer(21, "saved", "potion"), 80, 2)
granted(freshServer(1, "same", "potion"), 16, 1)
local conflict = freshServer(1, "same", "other")
assert(conflict.status == "Confirmed" and conflict.outcome.tag == "Conflict")
assert(control.commits == 1 and host.rows["1"] == raw)
granted(freshServer(2, "same", "potion"), 16, 1)
-- A later balance and count cannot change an earlier receipt's reply.
receipt["79"] = "untouched"
receipt["2"]["77"] = 110
granted(freshServer(1, "second", "potion"), 12, 2)
granted(freshServer(1, "same", "potion"), 16, 1)
assert(host.rows["1"].fields["30"].same["79"] == "untouched")
assert(host.rows["1"].fields["30"].same["2"]["77"] == 110)

local future = {schema="game.account", version=3, fields=false}
control.afterProposal = function(key) host.seed(key, future) end
local writes, attempts = control.commits, control.attempts
assert(freshServer(7, "id", "potion").status == "NewerSchema")
assert(control.attempts == attempts + 2 and control.commits == writes and host.rows["7"] == future)

local failedMigration = old(-1)
host.seed("4", failedMigration)
assert(freshServer(4, "id", "potion").status == "Invalid")
assert(host.rows["4"] == failedMigration and control.commits == writes)
local invalid = old(10)
invalid.fields["10"] = "ten"
host.seed("4", invalid)
assert(freshServer(4, "id", "potion").status == "Invalid" and host.rows["4"] == invalid)
local overflow = {schema="game.account", version=2, fields={["10"]=20,["20"]={potion=9007199254740991},["30"]={}}}
host.seed("4", overflow)
assert(freshServer(4, "id", "potion").status == "Invalid")
assert(host.rows["4"].fields["10"] == 20 and control.commits == writes)

local events = 0
local function call(sender: number, id: string, emit: () -> ())
    local reply = freshServer(sender, id, "potion")
    if reply.status == "Confirmed" then pcall(emit) end
    return reply
end
attempts = control.attempts
control.afterProposal = function(key) host.seed(key, old(9)) end
granted(call(8, "one", function() events += 1 end), 5, 1)
assert(events == 1 and control.attempts == attempts + 2)
granted(call(8, "two", function() error("delivery failed") end), 1, 2)
assert(host.rows["8"].fields["10"] == 1)

-- Exercise the engine method boundary with a script-local KeyInfo stand-in.
local userIds, metadata = {17}, {source="grant"}
local keyInfo = {
    GetUserIds = function() return userIds end,
    GetMetadata = function() return metadata end,
}
local dataStore = {UpdateAsync = function(_: any, key: string, transform: any)
    assert(key == "17")
    local firstIds, firstMeta = {3}, {source="old"}
    local _, discardedIds, discardedMeta = transform(old(15), {
        GetUserIds = function() return firstIds end,
        GetMetadata = function() return firstMeta end,
    })
    assert(discardedIds == firstIds and discardedMeta == firstMeta)
    local value, ids, meta = transform(old(12), keyInfo)
    assert(ids == userIds and meta == metadata)
    return value
end}
granted(gameModule["$robloxStore"](dataStore)("17", gameModule.request("id", "potion")), 8, 1)
