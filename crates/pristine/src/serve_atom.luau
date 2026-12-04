local function serve_atom(atom: any, transition: any)
    return function(event: any, sender: number, req: any, player: any)
        local result = shared.transact(atom, transition, sender, req)
        if served_player(sender) == player then event:FireClient(player, result.tag, result.p_0) end
    end
end
