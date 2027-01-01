local testContext: any = ...
local function testPlayer(world: any, id: number): any
    if not world.release then
        if game:GetService("RunService"):IsServer() then
            local players = game:GetService("Players")
            local auto = players.CharacterAutoLoads
            players.CharacterAutoLoads = false
            world.restore = function() players.CharacterAutoLoads = auto end
        end
        world.release = function(previous: any)
            world.instances[previous] = nil
            previous:Destroy()
        end
    end
    local player = testContext.Join({identity = {userId = id}})
    world.instances[player] = true
    return player
end
