local function ok(result)
    assert(result.tag=="Ok",tostring(result.p_0))
    return result.p_0
end

local function run(ctx)
    local server, a, q = ctx.server, ctx.clients[1],ctx.queue
    local ready, state, input = "PristineReady","PristineReplica","PristineCommand"
    local function start(m)
        return ok(m.begin_game(m["$realm"].app,false))
    end
    local game = ok(server.begin_game(server["$realm"].app,false,server.ledger()))
    local function flush(dt)
        ctx:advance(dt)
        assert(server.flush(game)==0)
    end
    local player = server["$engineHandle"](ctx.players[1])
    local life = ok(server.load(game,player,0))
    local x = start(a)
    q:deliver(1,ready,1)
    flush(0)
    q:deliver(2,state,1)
    assert(a.refresh(x) and a.position(x)==0)
    assert(server.reject_huge_correction(game,player) and server.position(game,player)==0)
    assert(ok(a.press(x,1))==1 and a.pump(x))
    q:deliver(3,input,1)
    flush(0.1)
    q:deliver(4,state,1)
    assert(a.refresh(x) and a.pending(x)==0)

    -- The ACK at 0.10 retires the retry due at 0.25. A new input sent at
    -- 0.20 may retry at 0.45, even if a third input is sent at 0.30.
    ctx:advance(0.1)
    assert(ok(a.press(x,1))==2 and a.pump(x))
    q:drop(5)
    ctx:advance(0.05)
    assert(a.pump(x))
    assert(q:completion("quiet",function() end)==6,"input retried after only 50 ms")
    q:deliver(6,"quiet",nil)
    ctx:advance(0.05)
    assert(ok(a.press(x,1))==3 and a.pump(x))
    q:drop(7)
    ctx:advance(0.16)
    assert(a.pump(x))
    q:deliver(8,input,1)
    flush(0.06)
    q:deliver(9,state,1)
    assert(a.refresh(x) and a.pending(x)==1 and a.position(x)==3)
    assert(server.position(game,player)==2)
    ctx:advance(0.04)
    assert(a.pump(x))
    q:delay(10,1)

    -- The prior input is still in flight. Recovering the same tick must
    -- restore the preview, including its pending suffix, without a new tick.
    ctx:advance(0.10)
    assert(a.reconnect(x) and a.position(x)==nil and a.pending(x)==1)
    q:deliver(11,ready,1)
    flush(0.30)
    q:deliver(12,state,1)
    q:deliver(10,input,1)
    assert(server.position(game,player)==2)
    assert(a.refresh(x) and a.position(x)==3 and a.pending(x)==1,"preview lost on resync")
    assert(a.pump(x))
    q:deliver(13,input,1)
    flush(0.1)
    q:deliver(14,state,1)
    assert(a.refresh(x) and a.pending(x)==0 and a.position(x)==3)
    assert(server.position(game,player)==3)

    -- A new Player instance with the same user ID must not inherit input.
    assert(ok(a.press(x,2))==4 and a.pump(x))
    q:delay(15,1)
    local client = ctx:restart(1)
    assert(not server.alive(life))
    local nextPlayer = server["$engineHandle"](ctx.players[1])
    local nextLife = ok(server.load(game,nextPlayer,50))
    local nextView = start(client)
    q:deliver(16,ready,1)
    flush(0.3)
    q:deliver(17,state,1)
    q:deliver(15,input,1)
    assert(client.refresh(nextView) and client.position(nextView)==50)
    assert(client.pending(nextView)==0 and server.position(game,nextPlayer)==50)
    client.stop(nextView)
    assert(not client.reconnect(nextView))
    server.stop(game)
    assert(not server.alive(nextLife))
    ctx:shutdown()
    return {confirmed=3,rejoined=50}
end
return {name="prediction-timing",queued=true,virtualTime=true,playerServices=true,run=run}
