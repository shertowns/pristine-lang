-- A synchronous transport delivers corrections before paddle returns.
-- This catches code that overwrites them with late local predictions.
local function run(ctx)
    local server, client = ctx.server, ctx.clients[1]
    local game = assert(server.open_contest())
    server.attach(server["$realm"].app, game)
    local view = client.watch(client["$realm"].app)
    local player = assert(server["$engineHandle"](ctx.players[1]))
    assert(server.admit(game, player))
    for _, want in {2,3,5,7,9,11,12,12} do
        assert(client.paddle(view, 2))
        assert(client.position(view) == want and client.pending(view) == 0)
        assert(server.position(game, 1) == want)
    end
    assert(not client.paddle(view, 1) and not server.rank(game, 2))
    assert(server.leave(game, player) and not server.position(game, 1))
    ctx:shutdown()
    return {best = server.best_cell(game, 1), rank = server.rank(game, 1)}
end

return {name = "reef_immediate", run = run}
