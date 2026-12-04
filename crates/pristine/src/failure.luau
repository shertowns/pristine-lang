local failure = table.freeze({})

local function succeed<T>(value: T?): T
    if value == nil then error(profile_guards().controlExit(failure), 0) end
    return value
end

local function propagate<T>(ok: boolean, value: T): T
    if not ok then error(profile_guards().controlExit(failure), 0) end
    return value
end

local function attempt<T>(operation: () -> T): (boolean, T?)
    local ok, value = profile_guards().guarded(operation)
    if ok then return true, value end
    if value == failure then return false, nil end
    error(value, 0)
end
