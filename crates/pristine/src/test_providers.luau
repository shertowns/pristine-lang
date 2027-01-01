-- Only test targets can instantiate or control this host. Each provided test
-- swaps the engine captured by the same compiled functions for one fresh world.
local function __provide(time: number?, simulateInput: boolean): (any, any)
    local world: any = { failRead = 0, failWrite = 0, loseReply = 0, writes = 0, passes = {}, prompts = 0, users = {}, instances = {} }
    if simulateInput then world.input = {} end
    local api: any = table.clone(newEngine(world) :: any)
    local control: any = {}
    if simulateInput then
        local inputs: {any} = world.input
        local focused = true
        local function send(name: string, direction: boolean, a: any, b: any)
            if focused then
                for _, slot in table.clone(inputs) do
                    if slot.name == name and slot.direction == direction then slot.change(a,b) end
                end
            end
            return true
        end
        function control.press(name: string) return send(name,false,true,nil) end
        function control.release(name: string) return send(name,false,false,nil) end
        function control.detach(name: string)
            for _, slot in table.clone(inputs) do
                if slot.name == name then slot.detach() end
            end
            return true
        end
        function control.move(name: string, x: number, y: number) return send(name,true,x,y) end
        function control.focus() focused = true; return true end
        function control.blur()
            focused = false
            for _, slot in table.clone(inputs) do slot.reset() end
            return true
        end
    end
    local now = time or 0
    api.clock = function() return now end
    api.serverTime = api.clock
    function control.advance(delta: number)
        assert(delta >= 0 and now + delta < math.huge, "invalid clock advance")
        now += delta
        return true
    end
    function control.fail_next_read() world.failRead += 1; return true end
    function control.fail_next_write() world.failWrite += 1; return true end
    function control.lose_next_reply() world.loseReply += 1; return true end
    function control.writes() return world.writes end
    function control.stale_next_read(raw: string) world.stale = raw; return true end
    function control.conflict_next_update(raw: string) world.conflict = raw; return true end
    function control.associated(store: string, key: string, id: number)
        local bucket = world.users[store]
        return bucket ~= nil and bucket[key] ~= nil and table.find(bucket[key], id) ~= nil
    end
    function control.set_pass(id: number, pass: number, owned: boolean)
        if not world.passes[id] then world.passes[id] = {} end
        world.passes[id][pass] = owned
        return true
    end
    function control.deliver(user: number, product: number, purchase: string, spent: number)
        type Receipt = {PlayerId: number, ProductId: number, PurchaseId: string, CurrencySpent: number}
        local deliver: ((Receipt) -> boolean)? = world.deliverReceipt
        if not deliver then return false end
        return deliver({PlayerId=user, ProductId=product, PurchaseId=purchase, CurrencySpent=spent})
    end
    function control.prompts() return world.prompts end
    do
        local players: {any} = {}
        local raw: {[any]: any} = {}
        local added, removing, characters = {}, {}, {}
        local ready, changed, despawning = {}, {}, {}
        local current: {[any]: any} = {}
        local models: {[any]: any} = {}
        type Listener = (unknown) -> ()
        local function on(list: {Listener}, owner: any, handler: any)
            local disconnect = task_state.subscribe(function(invoke: Listener)
                table.insert(list, invoke)
                return function()
                    local i = table.find(list, invoke)
                    if i then table.remove(list, i) end
                end
            end, handler, nil)
            owner.own(disconnect)
            return true
        end
        local function fire(list: {Listener}, value: unknown)
            for _, callback in table.clone(list) do callback(value) end
        end
        function api.playerAdded(owner: any, handler: any) return on(added, owner, handler) end
        function api.playerRemoving(owner: any, handler: any) return on(removing, owner, handler) end
        function api.connected(player: any) return ready[player] == true end
        function api.presenceChanged(owner: any, player: any, handler: any)
            return on(changed[player], owner, function() handler() end)
        end
        function api.characterRemoving(owner: any, player: any, handler: any)
            return on(despawning[player], owner, handler)
        end
        function api.characterAdded(owner: any, player: any, handler: any)
            return on(characters[player], owner, handler)
        end
        function api.getPlayers() return table.clone(players) end
        function api.underPlayers(player: any) return table.find(players, player) ~= nil end
        function api.playerFromCharacter(model: any)
            for _, player in players do
                if api.currentCharacter(player, model) then return player end
            end
            return nil
        end
        function api.kick(_player: any, _message: string) return true end
        local function join(id: number, connected: boolean)
            for _, p in players do assert(api.userId(p) ~= id, "duplicate simulated user") end
            local player = testPlayer(world, id)
            local handle = assert(api.wrap(player))
            raw[handle] = player
            characters[handle] = {}
            ready[handle] = connected
            changed[handle] = {}
            despawning[handle] = {}
            table.insert(players, handle)
            fire(added, handle)
            return handle
        end
        function control.simulate(id: number) return join(id, true) end
        function control.loading(id: number) return join(id, false) end
        function control.connect(player: any)
            assert(api.underPlayers(player), "simulated player has left")
            if not ready[player] then
                ready[player] = true
                fire(changed[player], player)
            end
            return true
        end
        function control.despawn(player: any)
            local model = current[player]
            if model then
                current[player] = nil
                fire(despawning[player], model)
                if current[player] == nil then raw[player].Character = nil end
                local previous = models[model]
                models[model] = nil
                local destroy: ((unknown) -> ())? = world.destroyCharacter
                if destroy then destroy(previous) else previous:Destroy() end
            end
            return true
        end
        function control.leave(player: any)
            local i = table.find(players, player)
            if i then
                control.despawn(player)
                fire(removing, player)
                table.remove(players, i)
                ready[player] = false
                local release: ((any) -> ())? = world.release
                if release then release(raw[player]) end
            end
            return true
        end
        function control.respawn(player: any)
            assert(api.underPlayers(player), "simulated player has left")
            control.despawn(player)
            local model = world.newInstance("Model")
            model.Name = "Character"
            model.Parent = world.service("Workspace")
            raw[player].Character = model
            local handle = assert(api.wrap(model))
            models[handle] = model
            current[player] = handle
            fire(characters[player], handle)
            return handle
        end
    end
    function control.close()
        for instance in world.instances do instance:Destroy() end
        local restore: (() -> ())? = world.restore
        if restore then restore() end
    end
    return table.freeze(api), control
end
