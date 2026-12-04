    logCustomEvent = function(player: EngineHandle, name: string, value: number): true
        local raw = adapterRaw(player, "Player")
        pcall(deliver, raw, name, value)
        return true
    end,
