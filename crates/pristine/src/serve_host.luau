local function served_player(sender: number): any
    return game:GetService("Players"):GetPlayerByUserId(sender)
end

local function serve_event(name: string, receiver: any, handler: any)
    local folder = assert(game:GetService("ReplicatedStorage"):FindFirstChild("Remotes"))
    local event = assert(folder:FindFirstChild(name))
    assert(event:IsA("RemoteEvent"), "expected RemoteEvent")
    local connection = receiver(event, os.clock, function(sender: number, req: any, player: any)
        handler(event, sender, req, player)
    end)
    state.realm.app.own(function() connection:Disconnect() end)
end
