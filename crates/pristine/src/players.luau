-- The caller owns the opaque-handle registry and the reviewed server service provider.
local function playerBindings(playersService: (() -> any)?, wrap: (any) -> EngineHandle?, player: (any) -> any, text: (any) -> string)
    local nativeType: string = "Instance"
    local function service(): any
        local raw = assert(playersService, "requires a linked server Players service")()
        assert(typeof(raw) == nativeType and raw.ClassName == "Players", "invalid Players service")
        return raw
    end

    local function subscribe(event: string, owner: any, handler: (EngineHandle) -> any): true
        local active = true
        local connection = service()[event]:Connect(function(raw: any)
            if active and typeof(raw) == nativeType and raw.ClassName == "Player" then
                handler(assert(wrap(raw)))
            end
        end)
        owner.own(function()
            if active then
                active = false
                connection:Disconnect()
            end
        end)
        return true
    end

    return table.freeze({
        playerAdded = function(owner, handler) return subscribe("PlayerAdded", owner, handler) end,
        playerRemoving = function(owner, handler) return subscribe("PlayerRemoving", owner, handler) end,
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
            local id = player(h).UserId
            assert(type(id) == "number" and math.abs(id) <= 9007199254740991 and id == math.floor(id), "invalid Player.UserId")
            return id
        end,
        underPlayers = function(h): boolean
            local under = player(h):IsDescendantOf(service())
            assert(type(under) == "boolean", "invalid IsDescendantOf result")
            return under
        end,
        kick = function(h, message): true
            player(h):Kick(text(message))
            return true
        end,
    })
end
