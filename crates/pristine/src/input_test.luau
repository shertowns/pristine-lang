-- Test-only controls operate after the engine aggregates physical sources.
local function installInput(slot: any, _keys: {any}, _extra: any): () -> ()
    if not testWorld or not testWorld.input then error("input simulation not provided",0) end
    local inputs = testWorld.input
    table.insert(inputs,slot)
    return function()
        local index = table.find(inputs,slot)
        if index then table.remove(inputs,index) end
    end
end
