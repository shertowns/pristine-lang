-- Run with linked-runner.luau on the linked transaction fixture.
return {
    name = "purchase-history",
    players = {1, 2},
    traceLimit = 0,
    run = function(ctx, args)
        local prior = assert(tonumber(args[1]))
        local depth = assert(tonumber(args[2]))
        local server = ctx.server
        local shop = server.open_shop()
        for i = 1, prior do
            for id = 1, depth do
                assert(server.buy(shop, i * 100003, 11, id).tag == "Ok")
            end
        end
        local before = server.snapshot(shop)
        server.attach(server["$realm"].app, shop)
        local streams = {}
        for i, client in ctx.clients do
            streams[i] = client.track(client["$realm"].app)
        end
        -- Both players use the same request IDs. Item 11 is free.
        local started = os.clock()
        for id = 1, 32 do
            for i = 1, 2 do
                local client = ctx.clients[i]
                client.submit(11, id)
                local receipt = client.current(streams[i])
                assert(receipt.f_id == id and receipt.f_accepted and receipt.f_count == id)
            end
        end
        local elapsed = os.clock() - started
        local after = server.snapshot(shop)
        for i = 1, 2 do
            assert(before.f_inventory[i][11] == nil and after.f_inventory[i][11] == 32)
            local client = ctx.clients[i]
            client.submit(11, 32)
            assert(not client.current(streams[i]).f_accepted)
        end
        assert(server.snapshot(shop) == after)
        if prior > 0 then assert(after.f_inventory[100003][11] == depth) end
        assert(server.discarded(shop).tag == "Err" and server.snapshot(shop) == after)
        ctx:shutdown()
        return {prior = prior, depth = depth, accepted = 64, microseconds = elapsed * 1e6 / 64}
    end,
}
