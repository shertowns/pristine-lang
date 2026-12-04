-- ProfileStore owns persistence. The lease holds the exact object it returned.
local function acquire(store: any, key: string, sourceCancelled: () -> boolean, taskCancelled: () -> boolean): {value: any, resource: any, close: () -> ()}?
    local stopped = false
    local function cancelled(): boolean
        -- ProfileStore calls this while it owns a load job. A failed predicate
        -- must let the library finish its cancellation bookkeeping.
        if not stopped then
            if taskCancelled() then
                stopped = true
            else
                local ok, value = pcall(sourceCancelled)
                stopped = not ok or value == true
            end
        end
        return stopped
    end
    local ok, profile = pcall(function()
        return store:StartSessionAsync(key, {Cancel = cancelled})
    end)
    if not ok or profile == nil then return nil end

    local terminal = false
    local connection: any
    local waiting: { [() -> ()]: boolean } = {}
    local function finish()
        if terminal then return end
        terminal = true
        if connection then connection:Disconnect() end
        for wake in waiting do wake() end
        table.clear(waiting)
    end
    local function active(): boolean
        if terminal then return false end
        if profile:IsActive() then return true end
        finish()
        return false
    end
    local function close()
        local owned = active()
        finish()
        if owned then profile:EndSession() end
    end
    local ready, accepted = pcall(function()
        connection = profile.OnSessionEnd:Connect(finish)
        if terminal then connection:Disconnect(); return false end
        return not cancelled() and active()
    end)
    if not ready or not accepted then close(); return nil end

    local watch = {
        read = function(): boolean?
            if not active() then return nil end
            local completed = profile.Data.tutorialCompleted
            if type(completed) == "boolean" then return completed end
            return nil
        end,
        await = function(wait)
            if active() then
                wait(function(wake)
                    if active() then waiting[wake] = true else wake() end
                    return function() waiting[wake] = nil end
                end)
            end
            return terminal
        end,
    }
    return {
        value = watch,
        resource = {profile = profile, active = active},
        close = close,
    }
end

return {
    acquire = acquire,
    tutorial_status = function(_, watch) return watch.read() end,
    ended = function(_, watch, wait) return watch.await(wait) end,
    complete = function(_, lease)
        if not lease.active() then return false end
        local data = lease.profile.Data
        if type(data.tutorialCompleted) ~= "boolean" then return false end
        data.tutorialCompleted = true
        return true
    end,
}
