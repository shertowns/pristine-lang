-- A suspended host callback must fail in its caller before execution continues.
local function invoke(callback: any, ...: number)
    local thread = coroutine.create(callback)
    local result = table.pack(coroutine.resume(thread, ...))
    if coroutine.status(thread) ~= "dead" then
        coroutine.close(thread)
        error("AbilityContext callback yielded")
    end
    if not result[1] then error(result[2], 0) end
    assert(result.n == 1, "AbilityContext callback must return unit")
end

return {
    acquire = function(host: any, ticket: string, cancelled: () -> boolean): {value: any, resource: any, close: () -> ()}?
        if cancelled() then return nil end
        local pair = host.take(ticket)
        if pair == nil then return nil end
        local movement, overdrive = pair.grantMovement, pair.onOverdrive
        assert(type(movement) == "function" and type(overdrive) == "function", "invalid AbilityContext")
        local ctx = {grantMovement = movement, onOverdrive = overdrive}
        return {
            value = ctx, resource = ctx,
            close = function() table.clear(ctx) end,
        }
    end,
    active = function(_, ctx) return ctx.grantMovement ~= nil end,
    grantMovement = function(_, ctx, distance, seconds)
        invoke(assert(ctx.grantMovement), distance, seconds)
    end,
    onOverdrive = function(_, ctx, endsAt)
        invoke(assert(ctx.onOverdrive), endsAt)
    end,
}
