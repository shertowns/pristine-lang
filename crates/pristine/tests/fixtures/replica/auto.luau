-- Run the installed automatic loops with synchronous packet delivery.
local function expect(result)
    assert(result.tag=="Ok",tostring(result.p_0))
    return result.p_0
end
local function run(ctx)
    local server, a, b = ctx.server, ctx.clients[1], ctx.clients[2]
    local first, second = server["$engineHandle"](ctx.players[1]), server["$engineHandle"](ctx.players[2])
    local function start(m)
        return expect(m.start_sync(m["$realm"].app,true))
    end
    -- The first readiness packet is sent before the listener exists.
    local view = start(a)
    local service = start(server)
    ctx:presence(2,"Joining")
    local one = expect(server.load(service,first,10))
    local two = expect(server.load(service,second,20))
    assert(server.load(service,first,111).tag=="Err")
    a.spam()
    local other = start(b)
    ctx:advance(0.65)
    assert(a.balance(view)==nil and b.balance(other)==nil)
    ctx:presence(2,"Connected")
    ctx:advance(0.2)
    assert(a.balance(view)==nil and b.balance(other)==20)
    ctx:advance(0.4)
    assert(a.balance(view)==10 and b.balance(other)==20)
    for i=1,10 do server.award(one.f_1,10+i) end
    assert(a.balance(view)==10)
    ctx:advance(0.15)
    assert(a.balance(view)==20)
    server.oversize(one.f_1)
    server.award(two.f_1,90)
    ctx:advance(0.25)
    assert(server.issue(service,first)=="snapshot capacity")
    assert(a.balance(view)==20 and b.balance(other)==90)
    server.award(one.f_1,71)
    ctx:advance(0.15)
    assert(server.issue(service,first)=="" and a.balance(view)==71)
    server.drop_owner(one.f_0)
    ctx:advance(0.15)
    assert(a.balance(view)==nil)
    local replacement = expect(server.load(service,first,6))
    server.award(one.f_1,500)
    ctx:advance(0.3)
    assert(a.balance(view)==6 and b.balance(other)==90)
    a.shutdown(view)
    assert(not a.reload(view) and a.balance(view)==nil)
    ctx:leave(1)
    assert(not server.alive(replacement.f_0) and server.load(service,first,5).tag=="Err")
    b.shutdown(other)
    ctx:advance(0.6)
    -- BindToClose must cancel the detached server owner even mid-sleep.
    ctx:shutdown()
    assert(not server.alive(two.f_0))
    assert(ctx.services.Players.PlayerRemoving:empty())
    return {reloaded=6, other=90}
end
return {name="replica-auto",virtualTime=true,playerServices=true,run=run}
