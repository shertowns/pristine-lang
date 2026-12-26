-- Delivery IDs are assigned when a command, reply or duplicate is queued.
-- The server owns admissions. Each client owns a prediction window.
local function watch(client)
    return client.watch(client["$realm"].app)
end

local function run(ctx)
    local server, q = ctx.server, ctx.queue
    local game = assert(server.open_contest())
    server.attach(server["$realm"].app, game)
    local a, b = ctx.clients[1], ctx.clients[2]
    local first, second = watch(a), watch(b)
    local function player(index)
        return assert(server["$engineHandle"](ctx.players[index]))
    end
    local old = player(1)
    assert(not a.paddle(first, 1))
    assert(server.admit(game, old) and server.admit(game, player(2)))
    assert(not server.admit(game, old))
    q:drop(1)
    q:deliver(2, "Position", 2)
    assert(b.position(second) == 0 and not a.position(first))
    assert(server.resync(game, old))
    q:deliver(3, "Position", 1)

    -- Three predictions. The middle stroke arrives first. The server sees
    -- a gap and confirms zero. There is no fresh state to discard locally.
    assert(not a.paddle(first, 999))
    assert(a.paddle(first, 2) and a.paddle(first, 2) and a.paddle(first, 1))
    assert(a.position(first) == 5 and a.pending(first) == 3)
    q:delay(4, 1)
    q:delay(6, 3)
    q:deliver(5, "Paddle", 1)
    q:deliver(7, "Position", 1)
    assert(server.position(game, 1) == 0 and a.position(first) == 5)
    q:deliver(4, "Paddle", 1)
    q:delay(8, 10)
    q:deliver(6, "Paddle", 1)
    q:deliver(9, "Position", 1)
    assert(a.pending(first) == 2 and a.position(first) == 5)
    assert(server.position(game, 1) == 2)

    -- Retry only the unconfirmed suffix. The server's current slows the
    -- second stroke. One lost intermediate acknowledgement cannot hide it.
    a.retry(first)
    q:deliver(10, "Paddle", 1)
    q:deliver(11, "Paddle", 1)
    q:drop(12)
    q:deliver(13, "Position", 1)
    local corrected = a.position(first)
    assert(corrected == 4 and a.pending(first) == 0)
    assert(server.position(game, 1) == 4 and b.position(second) == 0)
    assert(b.paddle(second, 2))
    q:deliver(14, "Paddle", 2)
    q:deliver(15, "Position", 2)
    assert(b.position(second) == 2 and server.rank(game, 2) == 2)
    q:deliver(8, "Position", 1)
    assert(a.position(first) == 4 and a.pending(first) == 0)

    -- Both a delayed duplicate command and a reply outlive this Player.
    assert(a.paddle(first, 2))
    assert(q:duplicate(16) == 17)
    q:delay(17, 10)
    q:deliver(16, "Paddle", 1)
    q:delay(18, 20)
    assert(server.position(game, 1) == 6 and server.leave(game, old))
    local nextClient = ctx:restart(1)
    local view = watch(nextClient)
    assert(server.admit(game, player(1)) and not server.leave(game, old))
    assert(not server.resync(game, old))
    q:deliver(19, "Position", 1)
    q:deliver(17, "Paddle", 1)
    q:deliver(18, "Position", 1)
    assert(server.position(game, 1) == 0 and nextClient.position(view) == 0)
    assert(a.pending(first) == 1 and nextClient.pending(view) == 0)
    assert(server.rank(game, 1) == 1 and server.rank(game, 2) == 2)

    assert(nextClient.paddle(view, 1))
    q:drop(20)
    nextClient.retry(view)
    q:deliver(21, "Paddle", 1)
    q:deliver(22, "Position", 1)
    assert(nextClient.position(view) == 1 and nextClient.pending(view) == 0)
    assert(nextClient.paddle(view, 2))
    ctx:shutdown()
    q:deliver(23, "Paddle", 1)
    assert(server.position(game, 1) == 1 and b.position(second) == 2)
    return {corrected = corrected, savedBest = server.best_cell(game, 1), afterRestart = server.position(game, 1), other = b.position(second)}
end

return {name = "reef_relay", queued = true, run = run}
