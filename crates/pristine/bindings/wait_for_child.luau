-- Internal to the reviewed native adapter. Its receiver/result predicate is
-- supplied by the adapter that owns the handle boundary.
return function(receiver: any, childName: string, timeout: number, isAllowedHandle: (any) -> boolean): any
    assert(type(timeout) == "number" and timeout > 0 and timeout < math.huge,
        "WaitForChild requires a finite timeout greater than zero")
    assert(type(childName) == "string", "WaitForChild requires a child name")
    assert(isAllowedHandle(receiver), "protected receiver")
    local child = receiver:WaitForChild(childName, timeout)
    if child ~= nil and isAllowedHandle(child) then
        return child
    end
    return nil
end
