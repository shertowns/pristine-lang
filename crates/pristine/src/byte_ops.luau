local byte_ops = {}

function byte_ops.trim(value: string): string
    local last = #value
    if last == 0 then return value end
    local b1 = string.byte(value, 1)
    local b2 = string.byte(value, last)
    if b1 > 32 and b2 > 32 then return value end
    local first = 1
    while first <= last do
        local b = string.byte(value, first)
        if b ~= 32 and (b < 9 or b > 13) then break end
        first += 1
    end
    while last >= first do
        local b = string.byte(value, last)
        if b ~= 32 and (b < 9 or b > 13) then break end
        last -= 1
    end
    if first == 1 and last == #value then return value end
    return string.sub(value, first, last)
end
