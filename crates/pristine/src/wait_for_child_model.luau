-- Headless hosts have no external child arrivals. Match the interpreter's
-- immediate snapshot and single engine turn on timeout.
return function(receiver: any, childName: string, timeout: number, allowed: (any) -> boolean): any
    assert(timeout > 0 and timeout < math.huge, "E0301: timeout must be finite and positive")
    assert(allowed(receiver), "E0301: protected receiver")
    local child = receiver:FindFirstChild(childName)
    if child ~= nil and allowed(child) then return child end
    local engineTimeout: (() -> ())? = task_state.engineTimeout
    if engineTimeout then engineTimeout() end
    return nil
end
