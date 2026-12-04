-- Included only in development server roots.
local function blockedWaitDiagnostic(seconds: number, delay: (number, () -> ()) -> thread,
    cancel: (thread) -> (), report: (string) -> ())
    return function(submit: (any) -> any, handler: () -> number?)
        local nextId = 0
        return function(work: any): any
            local worker: {thread} = setmetatable({}, {__mode = "v"}) :: any
            local admission = submit({
                run = function(ctx: any)
                    worker[1] = coroutine.running()
                    return work.run(ctx)
                end,
                drop = work.drop,
            })
            if admission.tag == "Err" then return {tag = "Err", work = work} end
            nextId += 1
            local id = nextId
            local completion = admission.completion
            local await = completion.await
            completion.await = function()
                local index = handler()
                if not index then return await() end
                local owner = coroutine.running()
                local pending = true
                local timer = delay(seconds, function()
                    if not pending then return end
                    pending = false
                    local taskThread = worker[1]
                    local stack = if taskThread then debug.traceback(taskThread) else "task has no live stack"
                    report(string.format("BindToClose handler #%d blocked awaiting app task #%d for %.3fs; root close waits for this handler. Check the task's wake source.\nHandler:\n%s\nApp task:\n%s",
                        index, id, seconds, debug.traceback(owner), stack))
                end)
                local outcome = await()
                if pending then
                    pending = false
                    cancel(timer)
                end
                return outcome
            end
            return admission
        end
    end
end
