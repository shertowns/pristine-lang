local function serve_atom(atom: any, transition: any)
    return function(event: any, sender: number, req: any)
        local result = shared.transact(atom, transition, sender, req)
        local player = served_player(sender)
        if player then event:FireClient(player, result.tag, result.p_0) end
    end
end
