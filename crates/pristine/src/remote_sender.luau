local function wire_sender<T>(encode: (T) -> buffer): (any) -> (T) -> ()
    return function(event: any)
        return function(request: T)
            event:FireServer(encode(request))
        end
    end
end

local function wire_install<T>(senders: {[string]: (any) -> true}, name: string,
    encode: (T) -> buffer, lookup: ((string) -> any)?): (any) -> ()
    local function install(event: any)
        local send = wire_sender(encode)(event)
        senders[name] = function(request: T): true
            send(request)
            return true
        end
    end
    if not senders[name] then
        senders[name] = function(request: T): true
            assert(lookup, "remote sender requires installation")
            install(lookup(name))
            return senders[name](request)
        end
    end
    return install
end
