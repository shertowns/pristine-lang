--!strict
-- The same trusted transport hosts either emitted Pristine or strict Luau.
local remotes = game:GetService("ReplicatedStorage")
local reply = remotes:WaitForChild("Reply")
local request = remotes:WaitForChild("Request")
local policy = require(game:GetService("ServerScriptService"):WaitForChild("Policy"))
local connections = {} :: {any}
local function connect(handler: (any, number) -> ())
    local connection = request.OnServerEvent:Connect(function(player: any, data: buffer)
        handler(player, buffer.readf64(data, 0))
    end)
    table.insert(connections, connection)
end
local function disconnect()
    for _, connection in connections do connection:Disconnect() end
    table.clear(connections)
end
local function send(player: any, n: number)
    local data = buffer.create(8)
    buffer.writef64(data, 0, n)
    reply:FireClient(player, data)
end
game:BindToClose(disconnect)
return {decide = policy.decide, connect = connect, disconnect = disconnect, send = send}
