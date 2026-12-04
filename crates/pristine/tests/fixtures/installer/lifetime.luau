local api = require("./api")
local tasks = require("./tasks")
for _, deferred in {false, true} do
    for _, fault in {false, true} do
        for _, panicBody in {false, true} do
            local releases = 0
            local state
            local host = tasks.host(function() error("unexpected wait") end, function(_, phase)
                if phase == "released" then
                    assert(api.read(state) == 11)
                    releases += 1
                end
            end)
            api["$setTaskHost"](host)
            state = api.state()
            local queued, calls = {}, 0
            local subscribe = host.subscribe
            local native
            host.subscribe = function(register, callback, lifetime)
                return subscribe(function(invoke)
                    native = invoke
                    return register(invoke)
                end, callback, lifetime)
            end
            local a = (if fault then api.install_fault else api.install_a)(state, panicBody)
            local first = native
            local b = api.install_b()
            -- B crosses the host boundary to consume the public Connection.
            host.subscribe = function(register, callback, lifetime)
                return subscribe(register, function(n)
                    callback(n)
                    calls += 1
                    api.stop(a)
                    assert(api.read(state) == 1)
                end, lifetime)
            end
            local hook = api.install_bridge()
            table.insert(queued, function() first(7) end)
            local ok, err
            if deferred then
                table.insert(queued, function() first(7) end)
                ok, err = pcall(table.remove(queued, 1))
            else
                ok, err = pcall(api.fire)
            end
            assert(ok == not (panicBody or fault))
            if panicBody and fault then assert(#err.attached == 1) end
            for _, pending in queued do pending() end
            api.fire()
            assert(calls == 1 and api.read(state) == 11 and releases == 1)
            assert(not pcall(api.stop, a))
            api.stop(b)
            api.stop(hook)
        end
    end
end
