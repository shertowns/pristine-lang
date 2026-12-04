local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local function run(scenario)
    local tree = rbx.deserializePlace(fs.readFile("output.rbxlx"))
    local queue, cache, reports = {}, {}, {}
    local native
    local function defer(step)
        table.insert(queue, coroutine.create(step))
    end
    local function step()
        local ok, err = coroutine.resume(table.remove(queue, 1))
        assert(ok, tostring(err))
    end
    local function flush()
        while #queue > 0 do step() end
    end
    local function wrap(inst)
        return {
            instance = inst,
            GetService = function(_, name) return wrap(inst:GetService(name)) end,
            WaitForChild = function(_, name) return wrap(assert(inst:FindFirstChild(name))) end,
            BindToClose = function(_, handler)
                assert(not native, "duplicate native registration")
                native = handler
            end,
        }
    end
    local env = {game = wrap(tree), task = {defer = defer}, warn = function(s) table.insert(reports, s) end}
    local function load(inst)
        return luau.load(inst.Source, {environment = env, injectGlobals = true, debugName = inst.Name})()
    end
    env.require = function(target)
        local inst = target.instance
        if not cache[inst] then cache[inst] = load(inst) end
        return cache[inst]
    end
    local boot = tree.ServerScriptService.Boot
    load(boot)
    load(boot)
    local module = assert(cache[tree.ServerStorage.App])
    local admitted = module["$realm"].app.spawn({run = function() return true end, drop = function() end})
    assert(admitted.tag == "Ok")
    local ok, err = pcall(module.wait_done, admitted.completion)
    assert(not ok and string.find(tostring(err), "BindToClose", 1, true))
    local app = module["$realm"].app
    module.own_async_token(app)
    if scenario ~= "normal" then
        local observing = coroutine.create(function()
            module.two_senders(app)
            module.observe_disposer(app)
        end)
        assert(coroutine.resume(observing))
        assert(coroutine.status(observing) == "suspended")
        flush()
        assert(coroutine.status(observing) == "dead")
    end
    if scenario == "panic" or scenario == "finish" then
        module.submit_token(app, scenario == "panic")
        flush()
    end
    local closing = coroutine.create(native)
    assert(coroutine.resume(closing))
    assert(coroutine.status(closing) == "suspended")
    if scenario == "cancel" then
        step()
        step() -- Last registered handler returns and queues native resumption.
        module.submit_token(app, true)
        step() -- Root seals and cancels its child before the child's first turn.
        assert(coroutine.status(closing) == "suspended" and #queue == 1)
        module.reject_both(app)
        assert(#queue == 1, "rejected submissions queued a task")
    end
    flush()
    assert(coroutine.status(closing) == "dead")
    local markerOffset = assert(string.find(fs.readFile("src/lib.pr"), "90 == 91", 1, true)) - 1
    assert(#reports == 1 and string.find(reports[1], "at byte " .. markerOffset, 1, true), table.concat(reports, "\n"))
    local source = fs.readFile("src/lib.pr")
    local function occurrences(expression)
        local offset = assert(string.find(source, expression, 1, true)) - 1
        local _, n = string.gsub(reports[1], "at byte " .. offset .. "%f[%D]", "")
        return n
    end
    assert(occurrences("70 == 71") == (if scenario == "normal" then 0 else 1), reports[1])
    assert(occurrences("!panic") == (if scenario == "panic" then 1 else 0), reports[1])
    module.reject_both(app)
    module.observe_disposer(app)
    module.submit_after_close(app)
    assert(#queue == 0)
    local admission = module["$realm"].app.spawn({run = function() end, drop = function() end})
    assert(admission.tag == "Err")
    assert(not pcall(module.submit_after_close, {}), "forged app passed public entry")
    assert(module.probe() == 6, "root cleanup must run after the handler")
end
for _, scenario in {"normal", "finish", "panic", "cancel"} do run(scenario) end
