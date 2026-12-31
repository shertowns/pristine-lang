-- Headless programs have no engine-owned wakeups. Use the same FIFO batches
-- and relative deadlines as the interpreter. No native timer thread survives
-- cancellation, and test speed cannot change which deadline wins.
local task_state, task_entry = (function()
    type Step = () -> ()
    type Timer = {remaining: number, wake: Step?}
    local ready: {Step} = {}
    local timers: {Timer} = {}
    local function enqueue(action: Step)
        table.insert(ready,action)
    end
    local function schedule(seconds: number, wake: Step): Step
        local timer: Timer = {remaining=seconds, wake=wake}
        table.insert(timers,timer)
        return function() timer.wake=nil end
    end
    local model: {timeout: Step?} = {timeout=nil}
    local host = task_runtime.host(enqueue,nil,schedule,model)
    local state = host :: typeof(host) & {
        engineTimeout: Step?,
        virtualTime: number,
        orderBatch: (({Step}) -> ())?,
    }
    state.engineTimeout = model.timeout
    state.virtualTime = 0
    local function advance()
        if #timers == 0 then return end
        local elapsed = 0
        if #ready == 0 then
            elapsed = math.huge
            for _, timer in timers do
                if timer.wake then elapsed = math.min(elapsed,timer.remaining) end
            end
        end
        -- If only cancelled timers remain, elapsed is still the sentinel.
        if elapsed < math.huge then state.virtualTime += elapsed end
        local pending: {Timer} = {}
        for _, timer in timers do
            local wake = timer.wake
            if wake then
                timer.remaining -= elapsed
                if timer.remaining <= 0 then
                    timer.wake = nil
                    wake()
                else
                    table.insert(pending,timer)
                end
            end
        end
        timers = pending
    end
    local function run(body: Step)
        local root = coroutine.create(function() task_runtime.entry(body) end)
        local ok, reason = coroutine.resume(root)
        if not ok then error(reason,0) end
        while coroutine.status(root) ~= "dead" do
            advance()
            -- A blocked root must also suspend the enclosing script. The CLI
            -- diagnoses the missing completion marker as R0007 and can name
            -- the next unreported test without treating it as a runner crash.
            if #ready == 0 then coroutine.yield() end
            local batch = ready
            ready = {}
            local orderBatch = state.orderBatch
            if orderBatch then orderBatch(batch) end
            for _, step in batch do step() end
        end
    end
    return state, run
end)()
