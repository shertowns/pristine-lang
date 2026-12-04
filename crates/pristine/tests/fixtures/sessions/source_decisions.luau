local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local process = require("@lune/process")
local place = rbx.deserializePlace(fs.readFile(assert(process.args[1])))

local function resume(thread, ...)
    local ok, err = coroutine.resume(thread, ...)
    if not ok then error(if type(err) == "table" then tostring(err.cause).."\n"..err.traceback else tostring(err)) end
end

local function signal()
    local callbacks = {}
    return {
        Connect = function(_, f)
            callbacks[f] = true
            return {Disconnect = function() assert(callbacks[f]); callbacks[f] = nil end}
        end,
        fire = function(p) for f in table.clone(callbacks) do f(p) end end,
    }
end

local function world(roster)
    local queue, cache, warnings, holds = {}, {}, {}, {}
    local players = {ClassName="Players", PlayerAdded=signal(), PlayerRemoving=signal()}
    local instances = {[players]=true}
    local shutdown
    local function player(user)
        local p = {ClassName="Player", UserId=user, Parent=players, kicks={}}
        function p:IsDescendantOf(root) return self.Parent == root end
        function p:Kick(message) table.insert(self.kicks, message) end
        instances[p] = true
        return p
    end
    local initial = player(42)
    function players:GetPlayers()
        if roster then self.PlayerAdded.fire(initial); return {initial} end
        return {}
    end
    local function wrap(inst)
        return {
            instance = inst,
            GetService = function(_, name) return if name == "Players" then players else wrap(inst:GetService(name)) end,
            WaitForChild = function(_, name) return wrap(assert(inst:FindFirstChild(name))) end,
            BindToClose = function(_, handler) shutdown = handler end,
        }
    end
    local env = {
        game=wrap(place), task={defer=function(f) table.insert(queue,f) end},
        warn=function(msg) table.insert(warnings,msg) end,
        typeof=function(v) return if instances[v] then "Instance" else typeof(v) end,
    }
    local function load(inst)
        return luau.load(inst.Source,{environment=env, injectGlobals=true, debugName=inst.Name})()
    end
    env.require = function(target)
        local inst = target.instance
        if not cache[inst] then cache[inst]=load(inst) end
        return cache[inst]
    end
    load(place.ServerScriptService.Bootstrap)
    local api = assert(cache[place.ServerStorage.Sessions])
    local host = assert(api["$nativeHost"])
    local store = host.store
    local function one()
        resume(coroutine.create(assert(table.remove(queue,1), "empty scheduler queue")))
    end
    local function flush(expectedWarnings)
        local count = 0
        while #queue > 0 do count += 1; assert(count < 3000); one() end
        assert(#warnings == (expectedWarnings or 0), table.concat(warnings, "\n"))
    end
    local function hold(operation, phase)
        local gate = {}
        table.insert(holds, {operation=operation, phase=phase, gate=gate})
        return function()
            resume(assert(gate.thread, operation.." never entered "..phase))
            gate.thread=nil
        end
    end
    store.hook=function(_, operation, phase)
        for i, wait in holds do
            if wait.operation == operation and wait.phase == phase then
                table.remove(holds, i)
                wait.gate.thread=coroutine.running()
                coroutine.yield()
                break
            end
        end
    end
    local function stop()
        local thread=coroutine.create(shutdown)
        resume(thread)
        return thread
    end
    local function finish()
        local thread=stop()
        flush()
        assert(coroutine.status(thread)=="dead","shutdown suspended")
    end
    local function calls(op) return store.calls["sessions."..op] or 0 end
    return {player=player, initial=initial, players=players, store=store, host=host, flush=flush, one=one,
        warnings=warnings, hold=hold, stop=stop, finish=finish, calls=calls, api=api, queue=queue}
end

for _, schedule in {"before_left","after_left","unparented","pruned","cancelled_read","cancelled_acquire"} do
    local w=world(true)
    local p=w.initial
    local gate=if schedule=="cancelled_acquire" then w.hold("acquire","committed") else w.hold("read","before")
    w.flush()
    if schedule=="unparented" then
        p.Parent=nil
        gate()
        w.players.PlayerRemoving.fire(p)
    else
        w.players.PlayerRemoving.fire(p)
        if schedule=="pruned" then p.Parent=nil end
        if schedule=="after_left" or schedule=="pruned" then w.one() end
        if schedule=="cancelled_read" or schedule=="cancelled_acquire" then w.flush() end
        gate()
    end
    w.flush()
    assert(#w.host.publications==0 and w.calls("save")==0, schedule)
    assert(w.calls("acquire")==1 and w.calls("release")==1 and w.store.inspect("42").token==nil,schedule)
    assert(#p.kicks==0,schedule)
    local replacement=w.player(42)
    w.players.PlayerAdded.fire(replacement)
    w.flush()
    assert(#w.host.publications==1 and w.host.publications[1].value==0,schedule)
    w.finish()
    assert(w.calls("save")==1 and w.calls("release")==2,schedule)
end

do
    local w=world(true)
    w.store.write("42",{profile=17,expiry=0})
    w.flush()
    assert(#w.host.publications==1 and w.host.publications[1].value==17)
    assert(w.calls("acquire")==1,"snapshot and callback overlap created a second loader")
    local release=w.hold("release","before")
    local thread=w.stop()
    -- The saver has entered close(tasks) and interrupted the ownership wait.
    -- Its loader has yet to resume, so the saver still holds its inner close.
    while w.host.disconnected==0 do w.one() end
    assert(coroutine.status(thread)=="suspended" and w.calls("save")==0)
    w.flush()
    assert(coroutine.status(thread)=="suspended" and w.store.inspect("42").token)
    release()
    w.flush()
    assert(coroutine.status(thread)=="dead" and w.store.inspect("42").token==nil)
end

for _, retry in {true,false} do
    local w=world(true)
    w.store.write("42",{profile=83,expiry=0})
    local game = w.api.observe_game and w.api.observe_game()
    w.flush()
    if game then w.api.stop_game(game) end
    for now=4,12,4 do w.store.time=now; w.host.pump(); w.flush() end
    local saved=w.hold("save","before")
    w.players.PlayerRemoving.fire(w.initial)
    w.initial.Parent=nil
    w.flush()
    local nextPlayer=w.player(42)
    local lastAttempt=if retry then w.hold("backoff","wait") else nil
    w.store.cache["42"]=19
    w.players.PlayerAdded.fire(nextPlayer)
    w.flush()
    assert(#w.host.publications==1)
    if not retry then assert(#nextPlayer.kicks==1) end
    saved()
    w.flush()
    if retry then
        lastAttempt()
        w.flush()
        assert(#nextPlayer.kicks==0 and #w.host.publications==2 and w.host.publications[2].value==(if game then 84 else 83))
    end
    w.finish()
end

do
    local w=world(true)
    w.flush()
    w.store.time=8
    w.host.pump()
    w.flush()
    assert(#w.host.publications==2 and w.host.publications[2].value==nil and #w.initial.kicks==1)
    w.finish()
    assert(w.calls("save")==0 and w.calls("release")==0)
end

do
    local w=world(true)
    w.store.faults["sessions.acquire"]=2
    w.flush()
    assert(w.calls("acquire")==2 and #w.host.publications==0)
    assert(#w.initial.kicks==1 and w.initial.kicks[1]=="Could not load your data. Please rejoin.")
    w.finish()
    assert(w.calls("save")==0 and w.calls("release")==0)
end

do
    local w=world(true)
    w.store.faults.read=2
    local release=w.hold("release","before")
    w.flush()
    assert(#w.initial.kicks==0 and #w.host.publications==0 and w.store.inspect("42").token)
    release()
    w.flush()
    assert(#w.initial.kicks==1 and w.store.inspect("42").token==nil)
    w.finish()
end

do
    local w=world(true)
    local other=w.player(7)
    w.players.PlayerAdded.fire(other)
    w.flush()
    w.players.PlayerRemoving.fire(other)
    other.Parent=nil
    w.flush()
    assert(w.store.inspect("7").token==nil and w.store.inspect("42").token~=nil)
    w.finish()
    assert(w.calls("save")==2 and w.calls("release")==2)
end

do
    local w=world(true)
    w.flush()
    w.store.faults["sessions.release"]=2
    w.players.PlayerRemoving.fire(w.initial)
    w.initial.Parent=nil
    w.flush()
    assert(#w.host.failures==1 and w.store.inspect("42").token~=nil)
    w.store.time=12
    local successor=w.player(42)
    w.players.PlayerAdded.fire(successor)
    w.flush()
    assert(#successor.kicks==0 and #w.host.publications==2)
    w.finish()
    assert(w.store.inspect("42").token==nil)
end

do
    local w=world(true)
    w.flush()
    local old=w.hold("save","proposed")
    w.players.PlayerRemoving.fire(w.initial)
    w.initial.Parent=nil
    w.flush()
    w.store.time=12
    w.players.PlayerAdded.fire(w.player(42))
    w.flush()
    local token=w.store.inspect("42").token
    assert(token and #w.host.publications==2)
    old()
    w.flush()
    assert(#w.host.failures==1 and w.store.inspect("42").token==token)
    w.finish()
end

-- Read completes at the strict holder deadline and before timer dispatch.
do
    local w=world(true)
    local read=w.hold("read","before")
    w.flush()
    w.store.time=8
    read()
    w.flush()
    assert(#w.host.publications==0 and #w.initial.kicks==1,"published at holder deadline before timer dispatch")
    w.finish()
    assert(w.calls("save")==0 and w.calls("release")==0)
end

-- Advance the clock after the synchronous lease check but before publication.
-- The loader publishes its sampled result, then observes loss on timer dispatch.
do
    local w=world(true)
    local crossed=false
    function w.initial:IsDescendantOf(root)
        if w.store.calls.read==1 and not crossed then
            crossed=true
            w.store.time=8
        end
        return self.Parent==root
    end
    w.flush()
    assert(crossed and #w.host.publications==1 and w.host.publications[1].value==0)
    w.host.pump()
    w.flush()
    assert(#w.host.publications==2 and w.host.publications[2].value==nil and #w.initial.kicks==1)
    w.finish()
    assert(w.calls("save")==0 and w.calls("release")==0)
end

do
    local w=world(true)
    local read=w.hold("read","before")
    w.flush()
    w.store.time=7
    w.host.afterActive=function()
        w.host.afterActive=function() end
        w.store.time=8
        w.host.pump()
    end
    read()
    w.flush()
    assert(#w.host.publications==2 and w.host.publications[1].value==0 and w.host.publications[2].value==nil)
    assert(#w.initial.kicks==1)
    w.finish()
    assert(w.calls("save")==0)
end

if process.args[2]=="supervised" then
    local registered=world(true)
    registered.flush()
    local release=registered.hold("release","before")
    local shutdown=registered.stop()
    registered.flush()
    assert(coroutine.status(shutdown)=="suspended" and registered.calls("save")==1)
    registered.players.PlayerAdded.fire(registered.player(9001))
    registered.flush()
    assert(#registered.host.shutdownReports==0 and coroutine.status(shutdown)=="suspended")
    release()
    registered.flush(1)
    assert(coroutine.status(shutdown)=="dead" and registered.store.inspect("42").token==nil)
    assert(#registered.host.shutdownReports==1)
    assert(registered.host.shutdownReports[1]=="Player sessions were cancelled before shutdown.")

    local idle=world(false)
    assert(idle.api.release_then_observe(123)==false)
    idle.finish()
    for _, shutdown in {false,true} do
        local w=world(false)
        w.flush()
        local thread=coroutine.create(w.api.supervised)
        resume(thread, w.api["$engineHandle"](w.initial), shutdown)
        w.flush()
        assert(#w.host.publications==1)
        local save=if shutdown then w.hold("save","before") else nil
        w.players.PlayerRemoving.fire(w.initial)
        w.flush()
        w.players.PlayerRemoving.fire(w.initial)
        w.flush()
        if save then
            assert(coroutine.status(thread)=="suspended" and w.store.inspect("42").token)
            save()
            w.flush()
        end
        assert(coroutine.status(thread)=="dead" and w.store.inspect("42").token==nil)
        assert(w.calls("save")== (if shutdown then 1 else 0))
        w.finish()
    end
end

-- A parented, departing player cannot re-enter. An unrelated later Left
-- prunes the identity once ancestry changes; reparenting tests that observation.
do
    local w=world(true)
    w.flush()
    w.players.PlayerRemoving.fire(w.initial)
    w.players.PlayerAdded.fire(w.initial)
    w.flush()
    assert(w.calls("acquire")==1)
    w.initial.Parent=nil
    w.players.PlayerRemoving.fire(w.player(7))
    w.flush()
    w.initial.Parent=w.players
    w.players.PlayerAdded.fire(w.initial)
    w.flush()
    assert(w.calls("acquire")==2)
    w.finish()
end

local function throwingSaverFrame()
    error("SAVER_PANIC",0)
end

-- A failed departure stays owned until shutdown. Both a later Left and a
-- final roster drain must still save another player's updated profile.
for _, laterLeft in {false,true} do
    local w=world(true)
    local other=w.player(7)
    w.store.write("7",{profile=41,expiry=0})
    local game=w.api.observe_game and w.api.observe_game()
    w.players.PlayerAdded.fire(other)
    w.flush()
    local original=w.store.hook
    w.store.hook=function(name,op,phase,n)
        if op=="save" and phase=="before" then
            w.store.hook=original
            throwingSaverFrame()
        end
        original(name,op,phase,n)
    end
    w.players.PlayerRemoving.fire(w.initial)
    w.flush()
    assert(w.calls("save")==1 and w.store.inspect("42").token==nil and w.store.inspect("7").token)
    local release=w.hold("release","before")
    if laterLeft then
        w.players.PlayerRemoving.fire(other)
        w.flush()
        assert(w.calls("save")==2)
    end
    local shutdown=w.stop()
    w.flush()
    assert(w.calls("save")==2 and #w.host.shutdownReports==0 and coroutine.status(shutdown)=="suspended")
    release()
    w.flush(1)
    assert(coroutine.status(shutdown)=="dead" and w.store.inspect("7").token==nil)
    if game then w.api.stop_game(game) end
    assert(w.store.inspect("7").profile==(if game then 42 else 41))
    local report=w.host.shutdownReports[1]
    assert(#w.host.shutdownReports==1 and report==w.warnings[1])
    assert(string.split(report,"\n")[1]=="SAVER_PANIC" and string.find(report,"function throwingSaverFrame",1,true))
end

-- Joining the first failed save must retain a later failure from unwinding
-- the other saver scope. Both observations include each original frame.
do
    local w=world(true)
    local other=w.player(7)
    w.players.PlayerAdded.fire(other)
    w.flush()
    local release=w.hold("save","before")
    local original=w.store.hook
    local started=0
    local function laterSaverFrame() error("LATER_SAVER_PANIC",0) end
    w.store.hook=function(name,op,phase,n)
        if op=="save" and phase=="before" then
            started+=1
            if started==1 then
                original(name,op,phase,n)
                laterSaverFrame()
            end
            throwingSaverFrame()
        end
        original(name,op,phase,n)
    end
    w.players.PlayerRemoving.fire(w.initial)
    w.flush()
    w.players.PlayerRemoving.fire(other)
    w.flush()
    local thread=w.stop()
    w.flush()
    assert(coroutine.status(thread)=="suspended" and #w.host.shutdownReports==0)
    release()
    w.flush(1)
    assert(coroutine.status(thread)=="dead" and w.calls("release")==2)
    local report=w.host.shutdownReports[1]
    assert(#w.host.shutdownReports==1 and report==w.warnings[1])
    local later=assert(string.find(report,"\nLATER_SAVER_PANIC\n",1,true))
    assert(string.split(report,"\n")[1]=="SAVER_PANIC")
    assert(string.find(string.sub(report,1,later),"function throwingSaverFrame",1,true))
    assert(string.find(string.sub(report,later),"function laterSaverFrame",1,true))
end

for _, panic in {false,true} do
    local w=world(true)
    w.players.PlayerAdded.fire(w.player(7))
    w.flush()
    local paused=w.hold("save","before")
    local original=w.store.hook
    local count=0
    w.store.hook=function(...)
        local _,op,phase=...
        if op=="save" and phase=="before" then
            count+=1
            if count==2 then
                if panic then throwingSaverFrame() end
                w.store.lostAck["sessions.save"]=1
            end
        end
        original(...)
    end
    local shutdown=w.stop()
    w.flush()
    assert(coroutine.status(shutdown)=="suspended" and #w.host.shutdownReports==0)
    paused()
    w.flush(if panic then 1 else 0)
    assert(coroutine.status(shutdown)=="dead")
    if panic then
        local report=w.host.shutdownReports[1]
        assert(#w.host.shutdownReports==1 and string.split(report,"\n")[1]=="SAVER_PANIC")
        assert(string.find(report,"function throwingSaverFrame",1,true),report)
        assert(report==w.warnings[1], "handler and root must report the original traceback")
        assert(w.store.inspect("7").token==nil and w.store.inspect("42").token==nil)
    else
        assert(#w.host.failures==1 and w.calls("save")==2 and #w.host.shutdownReports==0)
    end
end
print("all generated player session schedules passed")
