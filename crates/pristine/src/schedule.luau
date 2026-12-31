-- Only included in a scheduled headless test. The scope runtime still
-- finishes the entire batch before performing race elections.
local function __pr_schedule(initial: number, prefix: {number}?, limit: number)
    local word, limited = initial, false
    local choices: {string} = {}
    local function start()
        choices, word, limited = {}, initial, false
    end
    local function batch(ready: {() -> ()})
        if limited then return end
        local replay = prefix
        local n = #ready
        for first = 1, n - 1 do
            local width = n - first + 1
            if #choices >= limit or width > limit + 1 then
                limited = true
                return
            end
            local choice = 0
            if replay then
                choice = replay[#choices+1] or 0
                if choice >= width then choice = 0 end
            else
                word = bit32.bxor(word, bit32.lshift(word, 13))
                word = bit32.bxor(word, bit32.rshift(word, 17))
                word = bit32.bxor(word, bit32.lshift(word, 5))
                choice = word % width
            end
            table.insert(choices, tostring(width) .. "/" .. tostring(choice))
            if choice > 0 then
                local selected = table.remove(ready, first+choice)
                table.insert(ready, first, assert(selected))
            end
        end
    end
    local function report(): string
        return table.concat(choices, ",") .. (if limited then "!" else "")
    end
    return {start=start, batch=batch, report=report}
end
