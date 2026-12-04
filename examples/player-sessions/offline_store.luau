local Policy = require("./lease")
local Mock = require("./mock")
local store, server, pump = Mock.new()
local publications, failures = {}, {}
local host = {store=store, pump=pump, publications=publications, failures=failures, afterActive=function() end, disconnected=0, shutdownReports={}}
local policy = Policy.new(server("sessions"), {ttl=10, margin=2, renewAfter=4, attempts=2})
local function acquire(user: number): {value: any, resource: any, close: () -> ()}?
    local lease = policy.acquire(tostring(user))
    if not lease then return nil end
    return {
        value = {active=lease.isActive, read=lease.readProfile, watch=lease.ownership()},
        resource = lease,
        close = function() lease.close() end,
    }
end

return {
    host = host,
    profile_changed = function(user,value) table.insert(publications,{user=user,value=value}) end,
    report_panic = function(message) table.insert(host.shutdownReports, message) end,
    report_shutdown = function(message) table.insert(host.shutdownReports, message) end,
    report_save_failure = function(user) table.insert(failures,user) end,
    acquire = acquire,
    read = function(handle)
        local value = handle.read()
        return value
    end,
    active = function(handle)
        local authorized = handle.active()
        host.afterActive()
        return authorized
    end,
    lost = function(handle, wait)
        return handle.watch.await(function(register)
            wait(function(wake)
                local disconnect = register(wake)
                return function()
                    disconnect()
                    host.disconnected += 1
                end
            end)
        end) == "Lost"
    end,
    save = function(lease, value)
        local saved = lease.saveAndRelease(value)
        return saved
    end,
}
