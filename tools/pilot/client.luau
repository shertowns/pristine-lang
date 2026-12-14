--!strict
local remotes = game:GetService("ReplicatedStorage")
local request = remotes:WaitForChild("Request")
local inbox: {number} = {}
remotes:WaitForChild("Reply").OnClientEvent:Connect(function(data: buffer)
    table.insert(inbox, buffer.readf64(data, 0))
end)
local function submit(n: number)
    local data = buffer.create(8)
    buffer.writef64(data, 0, n)
    request:FireServer(data)
end
return {submit = submit, inbox = inbox}
