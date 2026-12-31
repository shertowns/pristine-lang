-- Test-only controls operate after the engine aggregates physical sources.
local function installInput(slot: unknown, _keys: {any}, _extra: any): () -> ()
    local inputs: {unknown}? = if testWorld then testWorld.input else nil
    if not inputs then error("input simulation not provided",0) end
    table.insert(inputs,slot)
    return function()
        local index = table.find(inputs,slot)
        if index then table.remove(inputs,index) end
    end
end
