local function ownSignal(owner: any, signal: any, handler: any, withInstance: boolean): true
    local disconnect = task_state.subscribe(function(invoke: any)
        local connection = signal:Connect(function(value: any)
            if withInstance then
                local handle = wrap(value)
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
    return connectedPlayer(adapterRaw(player, "Player"))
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
            if valid(handle, "Instance") or valid(handle, "Model") then handler(handle) end
        end, true)
    end
end
local function inDataModel(target: EngineHandle): boolean
    return inGame(anyInstanceRaw(target))
end
