-- Only compiler-issued callable objects have a registered signature.
local function callable_body(value: any, bound: number): any
    local id = nominal_types[value]
    assert(id ~= nil and callable_bounds[bound][id], "E0301: invalid callable")
    return value.invoke
end
