local reports: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any
local function capture(reason: any): any
    if type(reason) == "table" and reports[reason] then return reason end
    local trace = debug.traceback(nil, 2)
    local report = setmetatable({cause = reason, traceback = trace, attached = {}}, {
        __tostring = function() return tostring(reason) .. "\n" .. trace end,
    })
    reports[report] = true
    return report
end
