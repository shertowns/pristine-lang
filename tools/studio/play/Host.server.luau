--!strict
if not game:GetService("RunService"):IsStudio() or game.GameId ~= 0 or game.PlaceId ~= 0 then return end
local players = game:GetService("Players")
local shop = require(game:GetService("ServerScriptService"):WaitForChild("Shop"))
local account = shop.open_shop()
shop.attach(shop["$realm"].app, account)
local function admit(player: any)
    if player:GetAttribute("PristineReady") then return end
    shop.admit(account, player.UserId)
    player:SetAttribute("PristineReady", true)
    task.spawn(function()
        local deadline = os.clock() + 30
        repeat
            if shop.settled(account, player.UserId) then
                player:SetAttribute("PristineSettled", true)
                return
            end
            task.wait(0.1)
        until os.clock() >= deadline or not player.Parent
        assert(not player.Parent, "[PRISTINE_TRANSPORT] server state did not settle")
    end)
end
players.PlayerAdded:Connect(admit)
for _, player in players:GetPlayers() do admit(player) end
