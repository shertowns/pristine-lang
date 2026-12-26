local client = require("./client")
local server = require("./server")
local localOnly = require("./localonly")["$remotes"].BuyItem
local c, s = client["$remotes"].BuyItem, server["$remotes"].BuyItem
assert(localOnly.sender == nil and localOnly.receiver == nil)
assert(c.receiver == nil and s.sender == nil)
local now, sender, count = 0, 41, 0
local handler
local signal = {}
function signal:Connect(callback)
    handler = callback
    return {Disconnect = function() handler = nil end}
end
local event = {OnServerEvent = signal}
s.installEvent(event)
function event:FireServer(data)
    handler({UserId=sender}, data)
end
local connection = s.receiver(event, function() return now end, function(identity, request)
    assert(identity == sender and server.id(request) == -1 and request.f_item == 7)
    count += 1
end)
assert(not pcall(client.purchase))
c.installSender(event)
local send = c.sender(event)
local request = client.request()
assert(buffer.tostring(c.encode(request)) == "\x07\0\0\0\0\0\0\0\0\0\xf0\xbf")
handler({UserId=41}, c.encode(request), 99)
handler({UserId=41}, buffer.create(13))
handler({UserId=41}, {})
assert(count == 0)
client.purchase()
now = 1
send(request)
send(request)
assert(count == 2)
sender = 42
send(request)
assert(count == 3)
sender = 41
now = 9.99
send(request)
assert(count == 3)
now = 10
send(request)
send(request)
assert(count == 4)
now = 11
send(request)
assert(count == 5)
sender = 99
handler({UserId=sender}, buffer.create(1))
send(request)
send(request)
assert(count == 6)
now = 21
send(request)
assert(count == 7)
connection:Disconnect()
assert(handler == nil)
