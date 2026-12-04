local try_exit = table.freeze({})

local function try_result(value: any): any
    if value.tag == "Err" then error(profile_guards().controlExit({[try_exit] = value}), 0) end
    return value.p_0
end

local function catch_result(id: number, body: () -> any): any
    local ok, value = profile_guards().guarded(body)
    if ok then return value end
    if type(value) == "table" and rawget(value, try_exit) then
        return seal(id, {tag = "Err", p_0 = value[try_exit].p_0})
    end
    error(value, 0)
end
