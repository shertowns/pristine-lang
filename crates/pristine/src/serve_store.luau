local function serve_store(name: string)
    local disk = game:GetService("DataStoreService"):GetDataStore(name)
    local transact = bind_roblox_store(disk)
    return function(event: any, sender: number, req: any)
        local player = served_player(sender)
        state.realm.app.spawn({
            drop = function() end,
            run = function()
                local result = transact(string.format("%.0f", sender), req)
                if result.status == "Confirmed" and player and served_player(sender) == player then
                    event:FireClient(player, "Confirmed", result.outcome)
                end
                return true
            end,
        })
    end
end
