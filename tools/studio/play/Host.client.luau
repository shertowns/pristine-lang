--!strict
if not game:GetService("RunService"):IsStudio() or game.GameId ~= 0 or game.PlaceId ~= 0 then return end
local player = game:GetService("Players").LocalPlayer
local shop = require(game:GetService("ReplicatedFirst"):WaitForChild("Shop"))
local inbox = shop.track(shop["$realm"].app)
local function await(fn: () -> any): any
    local deadline = os.clock() + 15
    repeat
        local v = fn()
        if v then return v end
        task.wait()
    until os.clock() >= deadline
    error("[PRISTINE_TRANSPORT] timeout")
end
await(function() return player:GetAttribute("PristineReady") end)
local function request(item: number, id: number, accepted: boolean, coins: number, count: number)
    local old = shop.current(inbox)
    shop.submit(item, id)
    local reply = await(function()
        local nextReply = shop.current(inbox)
        return nextReply ~= old and nextReply
    end)
    assert(reply.f_id == id and reply.f_accepted == accepted, "bad receipt status")
    assert(reply.f_coins == coins and reply.f_count == count, "unexpected account or item count")
end
request(10, 501, true, 6, 1)
request(10, 501, false, 6, 1)
request(10, 502, true, 2, 2)
request(10, 501, false, 2, 2)
request(10, 503, false, 2, 2)
request(99, 504, false, 2, 0)
await(function() return player:GetAttribute("PristineSettled") end)
print("[PRISTINE_TRANSPORT] 6 receipts passed, 2 coins, 2 purchases")
