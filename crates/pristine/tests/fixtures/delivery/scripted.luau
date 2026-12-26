-- Application policy lives in the linked modules. The host can fail a
-- proposed save or persist the bytes captured when the write was submitted.
local function start(ctx, case)
    local mode = if string.sub(case, 1, 6) == "lease_" then "lease"
        elseif case == "save_ambiguous" then "save" else case
    local server = ctx.server
    local state = server.attach(server["$realm"].app, mode)
    local views = {}
    local function listen(index, client)
        views[index] = client.listen(client["$realm"].app)
    end
    for i, client in ctx.clients do listen(i, client) end
    local durable
    local function complete(status)
        assert(status == "ready" or status == "failed" or status == "confirmed" or status == "ambiguous",
            "unknown host outcome")
        local proposed = server.propose(state)
        assert(#proposed > 0, "nothing pending")
        ctx.queue:completion(status, function()
            if status == "confirmed" or status == "ambiguous" then durable = proposed end
            -- A transport failure after a commit is indistinguishable from
            -- a failed write to the server until it reads storage again.
            server.complete(state, if status == "ambiguous" then "failed" else status, proposed)
        end)
    end
    local function observe()
        local p = server.observe(state)
        local a, b = ctx.clients[1].read(views[1]), ctx.clients[2].read(views[2])
        local job = p.f_job
        return {
            values = {a.f_value, b.f_value}, versions = {a.f_seq, b.f_seq},
            totals = {p.f_totals[1] or 0, p.f_totals[2] or 0},
            pending = p.f_pending, confirmed = p.f_confirmed,
            staged = server.propose(state), durable = durable or "",
            worker = job.f_worker, epoch = job.f_epoch, done = job.f_done, output = job.f_value,
        }
    end
    return {
        observe = observe, restart = listen,
        actions = {
            request = function(index, seq, value) ctx.clients[index].submit(seq, value) end,
            host = complete,
            reload = function() server.reload(state, assert(durable, "no durable save")) end,
            lease = function(worker, epoch) server.assign(state, worker, epoch) end,
        },
        checks = {
            expect = function(o) return o.values end,
            totals = function(o) return o.totals end,
            check = function(o) return {o.totals[1], o.pending, o.confirmed} end,
            saved = function(o) return {o.durable ~= "", o.durable == o.staged} end,
            job = function(o) return {o.done, o.output} end,
        },
    }
end

return {name = "delivery", queued = true, start = start}
