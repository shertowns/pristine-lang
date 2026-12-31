-- The same validation and logical transition filter run on every host.
-- Raw enum codes are supplied by the pinned catalog.
local activeActions: {[string]: any} = {}
local function validAction(direction: boolean, name: string, priority: number, keys: {any}, extra: any): boolean
    if #name == 0 or #name > 100 or string.find(name, "\0", 1, true) or priority < -2147483648 or priority > 2147483647 then return false end
    if #keys > 16 or (#keys == 0 and extra == nil) then return false end
    local function stick(code: number): boolean
        return code == ACTION_STICK1 or code == ACTION_STICK2
    end
    if direction and ((#keys ~= 0 and #keys ~= 4) or (extra ~= nil and not stick(extra[1]))) then return false end
    local seen: {[number]: boolean} = {}
    for _, key in keys do
        local code = key[1]
        if code == ACTION_NONE or stick(code) or seen[code] then return false end
        seen[code] = true
    end
    return true
end

local function bindInput(direction: boolean): any
    return function(owner: any, name: string, priority: number, sink: boolean, keys: {any}, extra: any,
        handler: any, lost: (() -> ())?, id: number, sealValue: any): any
        local function failure(message: string): any return wrapResult(false,message,id,sealValue) end
        if not lifetimeAlive(owner) then return failure("action lifetime ended") end
        if not validAction(direction,name,priority,keys,extra) then return failure("invalid action binding") end
        if activeActions[name] then return failure("action already bound") end
        local slot: any = {direction=direction, name=name, priority=priority, sink=sink, active=true}
        activeActions[name] = slot
        local x: any = if direction then 0 else false
        local y = 0
        local remove: (() -> ())? = nil
        local cleanup: any = nil
        local function close()
            if not slot.active then return end
            activeActions[name] = nil
            slot.active = false
            if cleanup and cleanup.action then unlinkCleanup(lifetimeState[owner],cleanup) end
            cleanup = nil
            handler, lost = nil, nil
            if remove then remove(); remove = nil end
        end
        slot.detach = function()
            if not slot.active then return end
            -- A detach handler owns the final state transition. With no
            -- handler, preserve the original low-level neutral edge.
            local ended, changed = lost, handler
            close()
            if ended then ended()
            elseif direction then
                if x ~= 0 or y ~= 0 then changed(0,0) end
            elseif x then changed(false) end
        end
        slot.change = function(a: any, b: any)
            if not slot.active or not lifetimeAlive(owner) then return end
            if direction then
                if type(a) ~= "number" or type(b) ~= "number" or a-a ~= 0 or b-b ~= 0 then return end
                if a ~= x or b ~= y then x,y = a,b; handler(a,b) end
            elseif type(a) == "boolean" and a ~= x then
                x = a
                handler(a)
            end
        end
        slot.reset = function()
            if direction then slot.change(0,0) else slot.change(false,nil) end
        end
        local ok, result = pcall(installInput,slot,keys,extra)
        if not ok then close(); return failure(tostring(result)) end
        remove = result
        if not slot.active then result(); return failure("action lifetime ended") end
        cleanup = addCleanup(lifetimeState[owner],close)
        if not slot.active then return failure("action lifetime ended") end
        return wrapResult(true,true,id,sealValue)
    end
end
