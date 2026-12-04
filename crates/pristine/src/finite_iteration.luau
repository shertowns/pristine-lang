local stop_iteration, next_iteration = table.freeze({}), table.freeze({})
local function finite_exit(stop: boolean): never
    error(profile_guards().controlExit(if stop then stop_iteration else next_iteration), 0)
end

local function finite_iteration(body: () -> ()): boolean
    local ok, reason = profile_guards().guarded(function(): any body(); return true end)
    if ok or reason == next_iteration then return false end
    if reason == stop_iteration then return true end
    error(reason, 0)
end
