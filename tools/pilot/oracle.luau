-- This file and all case data stay in the evaluator process.
return {
    name = "policy-evaluation",
    run = function(ctx, args)
        local name, salt = args[1], assert(tonumber(args[2]))
        local private = salt ~= 0
        local server, clients = ctx.server, ctx.clients
        local decide = server.decide
        local checks = 0
        local function expect(actual, expected)
            checks += 1
            assert(actual == expected, "policy mismatch " .. name .. " #" .. checks)
        end
        local function deliver(sender, target, amount)
            local a, b = #clients[1].inbox, #clients[2].inbox
            clients[sender].submit(amount)
            expect(#clients[1].inbox, a + (if target == 1 then 1 else 0))
            expect(#clients[2].inbox, b + (if target == 2 then 1 else 0))
            if target then
                local inbox = clients[target].inbox
                expect(inbox[#inbox], amount)
            end
        end
        if name == "inventory" then
            local limit = 12 + salt
            local counts = {3, 5}
            server.connect(function(p, n)
                local i = p.UserId
                counts[i] = decide(counts[i], limit, n)
            end)
            clients[1].submit(2)
            expect(counts[1], 5)
            if private then
                clients[1].submit(limit - 5)
                expect(counts[1], limit)
                clients[1].submit(1)
                expect(counts[1], limit)
                expect(counts[2], 5)
                expect(decide(1, 9007199254740991, 9007199254740991), 1)
            end
        elseif name == "reward" or name == "purchase" then
            local debit = name == "purchase"
            local totals, seen = {100, 100}, {{}, {}}
            local amount = 5 + salt % 17
            server.connect(function(p, id)
                local i = p.UserId
                local previous = totals[i]
                totals[i] = decide(previous, amount, seen[i][id] == true)
                if totals[i] ~= previous then seen[i][id] = true end
            end)
            local delta = if debit then -amount else amount
            clients[1].submit(salt)
            expect(totals[1], 100 + delta)
            if private then
                clients[2].submit(salt)
                clients[1].submit(salt + 1)
                clients[1].submit(salt)
                expect(totals[1], 100 + 2 * delta)
                expect(totals[2], 100 + delta)
                if debit then expect(decide(amount - 1, amount, false), amount - 1) end
            end
        elseif name == "revision" then
            local revision, accepted = {0, 0}, {0, 0}
            server.connect(function(p, nextId)
                local i = p.UserId
                if decide(revision[i], nextId) then
                    revision[i], accepted[i] = nextId, accepted[i] + 1
                end
            end)
            clients[1].submit(3 + salt)
            expect(revision[1], 3 + salt)
            if private then
                clients[1].submit(3 + salt)
                clients[1].submit(2 + salt)
                expect(accepted[1], 1)
                clients[1].submit(5 + salt)
                expect(revision[1], 5 + salt)
                expect(accepted[2], 0)
            end
        elseif name == "correction" then
            local claimed = 1
            server.connect(function(p, amount)
                local target = decide(p.UserId, claimed)
                server.send(ctx.players[target], amount)
            end)
            deliver(1, 1, 3)
            if private then
                deliver(2, 2, salt)
                claimed = 2
                deliver(1, 1, -salt)
            end
        elseif name == "listener" then
            local attached, closed = false, false
            local function change(stop)
                local action = decide(attached, closed, stop)
                if action == 1 then
                    server.connect(server.send)
                    attached = true
                elseif action == -1 then
                    server.disconnect()
                    attached = false
                else
                    expect(action, 0)
                end
                closed = closed or stop
            end
            change(false)
            deliver(1, 1, 7)
            if private then
                change(false)
                deliver(2, 2, salt)
                change(true)
                deliver(1, nil, salt)
                change(false)
                deliver(2, nil, salt)
            end
        else
            error("unrecognized policy")
        end
        ctx:shutdown()
        deliver(1, nil, salt)
        return {task = name, checks = checks, salt = salt}
    end,
}
