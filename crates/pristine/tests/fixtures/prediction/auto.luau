local function ok(result)
    assert(result.tag=="Ok",tostring(result.p_0))
    return result.p_0
end
local function run(ctx)
    local server, a, b = ctx.server, ctx.clients[1], ctx.clients[2]
    local first, second = server["$engineHandle"](ctx.players[1]), server["$engineHandle"](ctx.players[2])
    local function start(m)
        return ok(m.begin_game(m["$realm"].app,true))
    end
    local count = server.ledger()
    local game = ok(server.begin_game(server["$realm"].app,true,count))
    local one = ok(server.load(game,first,0))
    local two = ok(server.load(game,second,30))
    local x, y = start(a),start(b)
    assert(a.press(x,3).tag=="Err")
    ctx:advance(0.19)
    assert(a.position(x)==0 and b.position(y)==30)
    assert(a.oversized(x).p_0=="command capacity" and a.pending(x)==0)
    for i=1,3 do assert(ok(a.press(x,3))==i) end
    assert(a.press(x,1).p_0=="input window full")
    assert(ok(b.press(y,3))==1)
    -- Both clients predict three tiles. The first is swimming upstream.
    assert(a.position(x)==9 and b.position(y)==33)
    assert(server.position(game,first)==0 and server.position(game,second)==30)
    ctx:advance(0.45)
    assert(a.position(x)==6 and a.pending(x)==0)
    assert(server.position(game,first)==6 and server.position(game,second)==33)
    assert(b.position(y)==33 and b.pending(y)==0)

    -- The update will not fit, so command 4 is consumed without granting it.
    assert(ok(a.press(x,77))==4)
    ctx:advance(0.25)
    assert(server.issue(game,first)=="correction capacity")
    assert(server.visits(count)==4, "oversized result triggered an observer")
    assert(a.pending(x)==0 and a.position(x)==6)
    assert(ok(a.press(x,2))==5 and a.position(x)==8)
    ctx:advance(0.25)
    assert(server.issue(game,first)=="" and a.pending(x)==0 and server.position(game,first)==8)
    assert(server.collision(game,first,3))
    ctx:advance(0.25)
    assert(a.position(x)==3)
    assert(server.visits(count)==5, "a correction was observed as input")
    a.stop(x)
    assert(a.position(x)==nil and a.press(x,1).tag=="Err")
    local nextView=start(a)
    ctx:advance(0.4)
    assert(a.position(nextView)==3 and ok(a.press(nextView,3))==6)
    ctx:advance(0.35)
    assert(a.position(nextView)==5 and server.position(game,first)==5 and a.pending(nextView)==0)
    ctx:leave(1)
    assert(not server.alive(one) and server.position(game,first)==nil)
    b.stop(y)
    a.stop(nextView)
    ctx:shutdown()
    assert(not server.alive(two))
    return {corrected=5,other=33}
end
return {name="prediction-auto",virtualTime=true,playerServices=true,run=run}
