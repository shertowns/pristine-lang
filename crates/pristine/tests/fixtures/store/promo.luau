local fs = require("@lune/fs")
local luau = require("@lune/luau")
local library = require("./redeem")
local newStore = require("./offline").new
local function server(store, fault)
    local api = luau.load(fs.readFile("promo.luau"), {injectGlobals = true})()
    local calls = 0
    local update = api["$store"](function(key, transform)
        calls += 1
        if fault and fault(calls, key) then store.control.loseConfirmation = true end
        return store.update(key, transform)
    end)
    return library.open(api, update, "dive"), function(user, value)
        return update("player:" .. user, api.block(value)).status
    end
end
local function coins(store, user)
    return store.rows["player:" .. user].fields["2"]
end
local function used(store) return store.rows["campaign:dive"].fields["1"] end

-- Stop after a lost reply at each commit. Only durable campaign data survives reboot.
for cut = 1, 3 do
    local store = newStore()
    local a = server(store, function(i) return i == cut end)
    assert(a.redeem(41) == "Pending" and used(store) == 1)
    local b = server(store)
    assert(b.reconcile(nil, 1) == "Complete")
    assert(b.redeem(41) == "Granted" and used(store) == 1 and coins(store, "41") == 50)
    assert(store.control.commits == 3)
end

-- A permanent account refusal makes the reservation reusable. An uncertain reply
-- leaves it charged until the durable refusal can be observed on another server.
for cut = 2, 3 do
    local store = newStore()
    local a, block = server(store)
    assert(block(41, true) == "Confirmed")
    local broken = server(store, function(i) return i == cut end)
    assert(broken.redeem(41) == "Pending")
    assert(used(store) == (if cut == 2 then 1 else 0))
    assert(block(41, false) == "Confirmed")
    local b = server(store)
    assert(b.reconcile(nil, 3) == "Complete")
    assert(b.redeem(41) == "Refused" and coins(store, "41") == 0 and used(store) == 0)
    assert(b.redeem(53) == "Granted" and used(store) == 1)
end

-- Pause a campaign proposal. Its conflict retry must see the peer's claim to the
-- last slot; replaying the old proposal would overbook.
local store = newStore()
local a, b = server(store), server(store)
assert(a.redeem(1) == "Granted")
store.control.afterProposal = function() assert(b.redeem(2) == "Granted") end
assert(a.redeem(3) == "Full" and used(store) == 2 and store.rows["player:3"] == nil)

-- Another worker completes the same held reservation between grant proposal and
-- commit. The losing worker rereads the account receipt and preserves the grant.
store = newStore()
local broken = server(store, function(i) return i == 1 end)
assert(broken.redeem(9) == "Pending")
a, b = server(store), server(store)
store.control.afterProposal = function(key)
    assert(key == "player:9" and b.reconcile(nil, 1) == "Complete")
end
assert(a.redeem(9) == "Granted" and used(store) == 1 and coins(store, "9") == 50)
assert(store.control.commits == 3)
broken = server(store, function(i) return i == 1 end)
assert(broken.redeem(8) == "Pending")
local status, cursor = a.reconcile(nil, 1)
assert(status == "Continue" and cursor == "9")
assert(a.reconcile(cursor, 1) == "Complete" and coins(store, "8") == 50)
-- One unavailable player row must not starve older reservations in the same scan.
store = newStore()
for _, user in {10, 11} do
    broken = server(store, function(i) return i == 1 end)
    assert(broken.redeem(user) == "Pending")
end
local blocked = {schema = "promo.v1", version = 2, fields = {}}
store.seed("player:11", blocked)
a = server(store)
local finish, nextCursor, deferred = a.reconcile(nil, 2)
assert(finish == "Retry" and nextCursor == nil and #deferred == 1)
assert(deferred[1].user == "11" and deferred[1].reason == "NewerSchema")
assert(store.rows["player:11"] == blocked and coins(store, "10") == 50 and used(store) == 2)
print("promo reservations converge after contention, lost replies and fresh-server scans")
