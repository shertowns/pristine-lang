--!strict
type Step = () -> ()
type Panic = {cause: any, traceback: string, attached: {Panic}}
type Report = (Panic) -> ()

-- Host ABI. Work and completion are the tasks runtime's unchanged values.
-- own takes the disposer with its resource captured. Only the bootstrap has
-- the root owner. The client supplies no native shutdown registrar.
local function newRealm(runtime: any, enqueue: (Step) -> (), bindNative: ((Step) -> ())?, report: Report,
    instrument: ((submit: (any) -> any, handler: () -> number?) -> (any) -> any)?,
    registerAbort: ((Step) -> ())?)
    local root = runtime.newScope(enqueue)
    local spawner = root.spawner()
    local completions: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any
    local handling: {[thread]: number} = {}
    local function submit(work: any): any
        local admission = spawner.submit(work)
        if admission.tag == "Ok" then completions[admission.completion] = true end
        return admission
    end
    if instrument then
        submit = instrument(submit, function() return handling[coroutine.running()] end)
    end
    local handlers: {Step} = {}
    local resources: {Step} = {}
    local sealed = false
    local closed = false

    local app = table.freeze({
        spawn = submit,
        detach = submit,
        own = function(dispose: Step)
            if closed then dispose() else table.insert(resources, dispose) end
        end,
        link = function(dispose: Step): Step?
            if closed then dispose(); return nil end
            table.insert(resources,dispose)
            return function()
                local i = table.find(resources,dispose)
                if i then table.remove(resources,i) end
            end
        end,
    })

    local function bind(handler: Step): {tag: "Err", handler: Step} | {tag: "Ok"}
        if sealed or not bindNative then return {tag = "Err", handler = handler} end
        table.insert(handlers, handler)
        return {tag = "Ok"}
    end

    local function protect(action: Step): (boolean, any)
        return xpcall(function() action(); return true end, runtime.capture)
    end

    local function closeRoot()
        local ok, first = protect(root.close)
        -- A resource acquired during cleanup must be disposed immediately.
        closed = true
        while #resources > 0 do
            local dispose = assert(table.remove(resources))
            local released, fault = protect(dispose)
            if not released then
                if ok then ok, first = false, fault else table.insert(first.attached, fault) end
            end
        end
        if not ok then error(first, 0) end
    end

    local function shutdown()
        if sealed then return end
        sealed = true
        local remaining = #handlers
        if remaining > 0 then
            local native = coroutine.running()
            for index, handler in handlers do
                enqueue(function()
                    local thread = coroutine.running()
                    handling[thread] = index
                    local ok, fault = protect(handler)
                    handling[thread] = nil
                    if not ok then report(fault) end
                    remaining -= 1
                    if remaining == 0 then
                        enqueue(function()
                            local resumed, reason = coroutine.resume(native)
                            if not resumed then error(reason, 0) end
                        end)
                    end
                end)
            end
            table.clear(handlers)
            coroutine.yield()
        end
        local ok, fault = protect(closeRoot)
        if not ok then report(fault) end
    end

    if registerAbort then
        registerAbort(function()
            if sealed then return end -- ordinary shutdown already owns the drain
            sealed = true
            table.clear(handlers)
            closeRoot()
        end)
    end
    if bindNative then bindNative(shutdown) end
    return table.freeze({
        app = app,
        bindToClose = bind,
        isCompletion = function(value: any) return completions[value] == true end,
        inShutdownHandler = function() return handling[coroutine.running()] ~= nil end,
    })
end

local function formatPanic(first: Panic): string
    local lines = {}
    local seen: {[Panic]: boolean} = {}
    local function visit(panic: Panic)
        if seen[panic] then return end
        seen[panic] = true
        local ok, cause = pcall(tostring, panic.cause)
        table.insert(lines, if ok then cause else "<unprintable panic>")
        table.insert(lines, panic.traceback)
        for _, attached in panic.attached do visit(attached) end
    end
    visit(first)
    return table.concat(lines, "\n")
end

local function startBound(start: () -> any, abort: Step, runtime: any): any
    local ok, result = xpcall(start, runtime.capture)
    if ok then return result end
    local released, fault = xpcall(function() abort(); return true end, runtime.capture)
    if not released then table.insert(result.attached, fault) end
    error(formatPanic(result), 0)
end

return {new = newRealm, formatPanic = formatPanic, startBound = startBound}
