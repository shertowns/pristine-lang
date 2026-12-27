-- Two topics on one Player, with manual timing to hit the cooldown exactly.
local function expect(result)
    assert(result.tag=="Ok",tostring(result.p_0))
    return result.p_0
end
local function run(ctx)
    local server, a, q = ctx.server, ctx.clients[1], ctx.queue
    local ready, state = "PristineReady","PristineReplica"
    local p = server["$engineHandle"](ctx.players[1])
    local s = expect(server.start_sync(server["$realm"].app,false))
    local other = expect(server.listen_topic(server["$realm"].app,"gear"))
    local v = expect(a.start_sync(a["$realm"].app,false))
    local gear = expect(a.watch_topic(a["$realm"].app,"gear"))
    local id = a.identity(v)
    local function active() return server.can_drive(s,p,id) end
    local function pump(dt,expected)
        ctx:advance(dt)
        assert(server.pump(s)==(expected or 0))
    end
    assert(q:duplicate(1)==3 and q:duplicate(1)==4)
    q:delay(3,2)
    q:delay(4,4)
    q:deliver(1,ready,1)
    q:deliver(2,ready,1)
    local owner = expect(server.load(s,p,9))
    expect(server.load(other,p,52))
    assert(not active())
    pump(0)
    assert(server.pump(other)==0)
    q:delay(5,1)
    q:deliver(6,state,1)
    q:deliver(5,state,1)
    assert(active() and a.balance(v)==9 and a.balance(gear)==52)
    assert(not server.can_drive(other,p,id))

    -- Throttling a resend cannot erase a known delivery failure.
    server.oversize(owner.f_1)
    pump(0.10,1)
    q:deliver(3,ready,1)
    pump(0.05,1)
    assert(server.issue(s,p)=="snapshot capacity")
    server.award(owner.f_1,10)
    pump(0.17)
    assert(server.issue(s,p)=="")
    q:deliver(7,state,1)
    assert(a.balance(v)==10 and a.balance(gear)==52)

    -- Lifetime cleanups are LIFO. Authority ends before any observer runs.
    local closing = server.observe_close(owner.f_0,s,p,id)
    server.drop_owner(owner.f_0)
    assert(not active() and not server.flag(closing))
    pump(0.10)
    q:deliver(8,state,1)
    assert(a.balance(v)==nil)
    local nextOwner = expect(server.load(s,p,15))
    assert(not active())
    pump(0.10)
    q:deliver(9,state,1)
    assert(active() and a.balance(v)==15)

    -- A replacement before the unload, even with identical state, must
    -- first send a new snapshot on this controller.
    server.drop_owner(nextOwner.f_0)
    expect(server.load(s,p,15))
    assert(not active())
    pump(0.30)
    q:deliver(10,state,1)
    assert(active())

    -- Same Player, new controller. An old handshake cannot take it over.
    a.shutdown(v)
    local resumed = expect(a.start_sync(a["$realm"].app,true))
    q:deliver(11,ready,1)
    q:deliver(4,ready,1)
    assert(not active())
    pump(0.30)
    q:deliver(12,state,1)
    assert(not active() and server.can_drive(s,p,a.identity(resumed)))
    assert(a.balance(resumed)==15 and a.balance(gear)==52)
    local finished = server.delayed_close()
    -- This server close crosses the subscribed client's heartbeat.
    ctx:shutdown()
    assert(server.flag(finished))
    return {wallet=15,gear=52}
end
return {name="replica-sessions",queued=true,virtualTime=true,playerServices=true,run=run}
