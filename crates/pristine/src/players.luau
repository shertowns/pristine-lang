-- The caller owns the opaque-handle registry and the reviewed server service provider.
local function playerBindings(playersService: (() -> any)?, wrap: (any) -> EngineHandle?, rawHandle: (EngineHandle, string) -> any, text: (any) -> string)
    local nativeType: string = "Instance"
    local function service(): any
        local raw = assert(playersService, "requires a linked server Players service")()
        assert(typeof(raw) == nativeType and raw.ClassName == "Players", "invalid Players service")
        return raw
    end

    local function subscribe(event: string, owner: any, handler: (EngineHandle) -> any): true
        local disconnect = task_state.subscribe(function(invoke: any)
            local connection = service()[event]:Connect(invoke)
            return function() connection:Disconnect() end
        end, function(raw: any)
            if typeof(raw) == nativeType and raw.ClassName == "Player" then
                handler(assert(wrap(raw)))
            end
        end, nil)
        owner.own(disconnect)
        return true
    end

    local function characterRaw(p: EngineHandle): any
        local raw = rawHandle(p, "Player").Character
        if typeof(raw) == nativeType and raw.ClassName == "Model" then return raw end
        return nil
    end

    return table.freeze({
        character = function(p: EngineHandle): EngineHandle?
            return wrap(characterRaw(p))
        end,
        currentCharacter = function(p: EngineHandle, h: EngineHandle): boolean
            return characterRaw(p) == rawHandle(h, "Model")
        end,
        playerFromCharacter = function(h: EngineHandle): EngineHandle?
            local found = service():GetPlayerFromCharacter(rawHandle(h, "Model"))
            if typeof(found) == nativeType and found.ClassName == "Player" then
                return wrap(found)
            end
            return nil
        end,
        characterAdded = function(owner: any, p: EngineHandle, handler: (EngineHandle) -> any): true
            local rawPlayer = rawHandle(p, "Player")
            local disconnect = task_state.subscribe(function(invoke: any)
                local connection = rawPlayer.CharacterAdded:Connect(invoke)
                return function() connection:Disconnect() end
            end, function(raw: any)
                if typeof(raw) == nativeType and raw.ClassName == "Model" then
                    local model = wrap(raw)
                    if model then handler(model) end
                end
            end, nil)
            owner.own(disconnect)
            return true
        end,
        playerAdded = function(owner, handler): true return subscribe("PlayerAdded", owner, handler) end,
        playerRemoving = function(owner, handler): true return subscribe("PlayerRemoving", owner, handler) end,
        getPlayers = function(): {EngineHandle}
            local result = {}
            for _, raw in service():GetPlayers() do
                if typeof(raw) == nativeType and raw.ClassName == "Player" then
                    table.insert(result, assert(wrap(raw)))
                end
            end
            return result
        end,
        userId = function(h): number
            local id = rawHandle(h, "Player").UserId
            assert(type(id) == "number" and math.abs(id) <= 9007199254740991 and id == math.floor(id), "invalid Player.UserId")
            return id
        end,
        underPlayers = function(h): boolean
            local under = rawHandle(h, "Player"):IsDescendantOf(service())
            assert(type(under) == "boolean", "invalid IsDescendantOf result")
            return under
        end,
        kick = function(h, message): true
            rawHandle(h, "Player"):Kick(text(message))
            return true
        end,
    })
end
