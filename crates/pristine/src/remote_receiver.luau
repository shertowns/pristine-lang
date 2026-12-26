-- Trusted host supplies the RemoteEvent, monotonic clock and application handler.
local function wire_receiver<T>(decode: (buffer) -> T, bytes: number, rate: number, seconds: number)
    return function(event: any, clock: () -> number, accept: (number, T, any) -> ())
        type Window = {times: {number}, first: number, count: number, last: number}
        local windows: {[number]: Window} = {}
        local sweep = -math.huge
        return event.OnServerEvent:Connect(function(player: any, data: any, ...: any)
            if typeof(data) ~= "buffer" or buffer.len(data) > bytes or select("#", ...) ~= 0 then return end
            local sender: number = player.UserId
            local now = clock()
            if now >= sweep then
                for id, window in windows do
                    if window.last + seconds <= now then windows[id] = nil end
                end
                sweep = now + seconds
            end
            if rate == 0 then return end
            local w = windows[sender]
            if not w then
                w = {times={}, first=1, count=0, last=now}
                windows[sender] = w
            end
            while w.count > 0 and w.times[w.first] + seconds <= now do
                w.first = w.first % rate + 1
                w.count -= 1
            end
            if w.count >= rate then return end
            w.times[(w.first - 1 + w.count) % rate + 1] = now
            w.count += 1
            w.last = now
            local ok, request = pcall(decode, data)
            if ok then accept(sender, request, player) end
        end)
    end
end
