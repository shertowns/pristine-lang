local fs, luau = require("@lune/fs"), require("@lune/luau")
local tasks = require("./tasks")
local alice,bob = {ClassName="Player",UserId=7}, {ClassName="Player",UserId=80}
local env = {typeof=function(x) return if x==alice or x==bob then "Instance" else typeof(x) end}
local function load(name)
    local api = luau.load(fs.readFile(name .. ".luau"),{environment=env,injectGlobals=true})()
    api["$setTaskHost"](tasks.host(function() error("unexpected yield") end))
    return api
end
local function signal()
    local s={}
    function s:Connect(cb) self.cb=cb; return {Disconnect=function() self.cb=nil end} end
    return s
end
local server=load("server")
local restart=signal()
local snapshots={}
server['$remotes'].RequestSnapshot.installEvent({OnServerEvent=restart})
server['$remotes'].Feed.installEvent({FireClient=function(_,p,bytes) table.insert(snapshots[p],bytes) end})
local listener=server.start_stream()
local function start(player)
    local api=load("client")
    local feed=signal()
    local state=api.state()
    snapshots[player]={}
    api['$remotes'].Feed.installEvent({OnClientEvent=feed})
    api['$remotes'].RequestSnapshot.installEvent({FireServer=function(_,bytes)
        assert(feed.cb, "refresh requested before subscription")
        restart.cb(player,bytes)
    end})
    local conn=api.start_stream(state)
    return {read=function() return api.read(state) end, accept=function(bytes) feed.cb(bytes) end,
        stop=function() api.stop(conn); assert(feed.cb==nil) end}
end
local a,b=start(alice),start(bob)
local frame,other=snapshots[alice],snapshots[bob]
assert(#frame==3 and #other==3)
a.accept(frame[1]); b.accept(other[1])
assert(a.read()==7 and b.read()==80)
a.accept(frame[3]) -- revision 1 was absent. The listener requests generation 2.
assert(#frame==6 and a.read()==7)
a.accept(frame[2]) -- generation 1 arriving after restart
assert(a.read()==7)
a.accept(frame[4]); a.accept(frame[5]); a.accept(frame[6])
b.accept(other[2]); a.accept(frame[5])
assert(a.read()==9 and b.read()==81)
a.stop(); b.stop(); server.stop(listener)
