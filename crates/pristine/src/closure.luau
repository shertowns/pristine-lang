-- Typed calls already own their inputs, including opaque task outcomes that
-- cannot enter through Luau. Never put the unchecked body in the public table.
local function seal_closure(id: number, body: any, entry: any): any
    local function invoke(...: any): any
        return entry(body, ...)
    end
    callable_impl[invoke] = body
    return seal(id, {invoke = invoke, identity = newproxy(false)})
end
