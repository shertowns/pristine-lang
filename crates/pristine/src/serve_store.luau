local function serve_store(name: string)
    local disk = game:GetService("DataStoreService"):GetDataStore(name)
    local transact = bind_roblox_store(disk)
    return function(event: any, sender: number, req: any, player: any)
        state.realm.app.spawn({
            drop = function() end,
            run = function(ctx: any)
                local result = ctx.engine(function()
                    return transact(string.format("%.0f", sender), req)
                end, function() end)
                if result.status == "Confirmed" and served_player(sender) == player then
                    event:FireClient(player, "Confirmed", result.outcome)
                end
                return true
            end,
        })
    end
end
