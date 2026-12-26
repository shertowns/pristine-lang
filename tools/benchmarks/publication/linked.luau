-- Time the complete simulated round trip. Assert state, sequence and target
-- on every delivery, including the absence of a second client notification.
return {
    name = "scalar-publication", traceLimit = 0,
    run = function(ctx, args)
        local n, count = tonumber(args[1]), tonumber(args[2])
        local server = ctx.server
        local h = server.setup(n)
        local initial = server.read(h)
        server.attach(server["$realm"].app, h)
        local views, last = {}, {}
        for i, client in ctx.clients do
            views[i] = client.listen(client["$realm"].app)
            last[i] = client.read(views[i])
        end
        local function update(i)
            local target = if i % 2 == 1 then 1 else 2
            local other = 3 - target
            local client = ctx.clients[target]
            client.submit(i, 1)
            local answer = client.read(views[target])
            assert(answer.f_seq == i and answer.f_value == i)
            last[target] = answer
            assert(ctx.clients[other].read(views[other]) == last[other])
            local current = server.read(h)
            assert(current.f_balance == i and current.f_inventory == initial.f_inventory)
        end
        for i=1,16 do update(i) end
        local started = os.clock()
        for i=17,count+16 do update(i) end
        local elapsed = os.clock() - started
        assert(initial.f_balance == 0 and initial.f_inventory[tostring(n-1)].f_total == n-1)
        ctx:shutdown()
        return {size=n, requests=count+16, microseconds=elapsed*1e6/count}
    end,
}
