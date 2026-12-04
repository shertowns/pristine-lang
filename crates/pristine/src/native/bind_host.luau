-- Defer all realm initialization until the game's startup supplies its libraries.
local function hostModule(required: {[string]: boolean}, start: ({[string]: any}) -> any)
    local started = false
    local function bind(libraries: any): any
        assert(not started, "Pristine host binding already started")
        assert(type(libraries) == "table" and getmetatable(libraries) == nil,
            "expected a plain table of Pristine host libraries")
        local inputs: {[string]: any} = {}
        for name in required do
            local library = rawget(libraries, name)
            assert(type(library) == "table", "missing or invalid Pristine host library " .. name)
            inputs[name] = library
        end
        for key in libraries do
            assert(type(key) == "string" and required[key], "unexpected Pristine host library")
        end
        -- Startup may yield or raise after installing callbacks. Admit it only once.
        started = true
        return start(table.freeze(inputs))
    end
    return table.freeze({["$bindHost"] = bind})
end
