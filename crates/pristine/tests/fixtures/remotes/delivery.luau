local fs, luau = require("@lune/fs"), require("@lune/luau")
local tasks = require("./tasks")
local alice, bob = {ClassName="Player",UserId=7}, {ClassName="Player",UserId=7}
local env = {typeof=function(x) return if x==alice or x==bob then "Instance" else typeof(x) end}
local function load(name)
    local api = luau.load(fs.readFile(name .. ".luau"),{environment=env,injectGlobals=true})()
    api["$setTaskHost"](tasks.host(function() error("unexpected yield") end))
    return api
end

local function signal()
    local s = {subscribers={}}
    function s:Connect(cb)
        self.subscribers[cb]=true
        return {Disconnect=function() self.subscribers[cb]=nil end}
    end
    function s:fire(...)
        for cb in self.subscribers do cb(...) end
    end
    return s
end

local server, first, second = load("server"),load("client"),load("client")
local incoming, clients = signal(), {[alice]=signal(),[bob]=signal()}
local event={OnServerEvent=incoming}
function event:FireClient(player, bytes) clients[player]:fire(bytes) end
server["$remotes"].BuyItem.installEvent(event)
local s=server.install()
local function listen(api,p)
    local e={OnClientEvent=clients[p]}
    api["$remotes"].BuyItem.installEvent(e)
    local count=api.counter()
    return count, api.listen(count)
end
local a,ca=listen(first,alice)
local b,cb=listen(second,bob)
local bytes=first["$remotes"].BuyItem.encode(first.request())
clients[bob]:fire(buffer.create(2))
clients[bob]:fire(bytes,bytes)
incoming:fire(alice,bytes)
assert(first.count(a)==1 and second.count(b)==0)
incoming:fire(bob,bytes)
assert(first.count(a)==1 and second.count(b)==1)
local delayed=next(clients[alice].subscribers)
first.stop(ca)
assert(next(clients[alice].subscribers)==nil)
delayed(bytes)
assert(first.count(a)==1)
second.stop(cb)
server.stop(s)
assert(next(incoming.subscribers)==nil and next(clients[bob].subscribers)==nil)
