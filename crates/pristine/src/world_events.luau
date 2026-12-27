local function ownSignal(owner: any, signal: any, handler: any, withInstance: boolean, removed: boolean?): true
    local disconnect = task_state.subscribe(function(invoke: any)
        local connection = signal:Connect(function(value: any)
            if withInstance then
                local handle = wrap(value)
                -- Streaming can remove an instance from the client's tree
                -- before its removal callback runs. Retain the identity of
                -- an existing handle without granting access to a new one.
                if removed and clientApi and handle == nil then
                    handle = handleByRaw[value]
                end
                if handle ~= nil then invoke(handle) end
            else
                invoke()
            end
        end)
        return function() connection:Disconnect() end
    end, handler, nil)
    owner.own(disconnect)
    return true
end
local function characterRemoving(owner: any, player: EngineHandle, handler: any): true
    local raw = adapterRaw(player, "Player")
    return ownSignal(owner, raw.CharacterRemoving, function(model: EngineHandle)
        if valid(model, "Model") then handler(model) end
    end, true)
end
local function connected(player: EngineHandle): boolean
    return players.underPlayers(player) and connectedPlayer(adapterRaw(player, "Player"))
end
local function presenceChanged(owner: any, player: EngineHandle, handler: any): true
    local raw = adapterRaw(player, "Player")
    return ownSignal(owner, raw:GetPropertyChangedSignal("Presence"), handler, false)
end
local function onDestroying(owner: any, target: EngineHandle, handler: any): true
    return ownSignal(owner, destroyingSignal(anyInstanceRaw(target)), handler, false)
end
local function tagEvent(added: boolean): any
    return function(owner: any, tag: string, handler: any): true
        local service = engineService("CollectionService")
        local signal = if added then service:GetInstanceAddedSignal(text(tag)) else service:GetInstanceRemovedSignal(text(tag))
        return ownSignal(owner, signal, function(handle: EngineHandle)
            -- CollectionService can also contain protected classes.
            local raw = rawByHandle[handle]
            if valid(handle, "Instance") or valid(handle, "Model") then
                handler(handle)
            elseif not added and raw and (disposed[raw] or clientApi) and raw.ClassName ~= "Player" and raw.ClassName ~= "Camera" then
                handler(handle)
            end
        end, true, not added)
    end
end
local function inDataModel(target: EngineHandle): boolean
    -- Liveness remains safe to query after a client handle is detached.
    if disposed[rawByHandle[target]] then return false end
    if not valid(target, "Instance") and not valid(target, "Model") then return false end
    return inGame(rawByHandle[target])
end
