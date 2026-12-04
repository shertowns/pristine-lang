local function wire_client_events(resolve: () -> any, decode: (buffer) -> any)
    return {
        listen = function(notify: (any) -> ())
            local subscription = resolve().OnClientEvent:Connect(function(data: any, ...: any)
                if typeof(data) ~= "buffer" or select("#", ...) ~= 0 then return end
                local ok, request = pcall(decode, data)
                if ok then notify(request) end
            end)
            return function() subscription:Disconnect() end
        end,
    }
end
