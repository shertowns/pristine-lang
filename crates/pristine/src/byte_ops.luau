local byte_ops = {}

local lower_letters: {[string]: string} = {}
for code = 65, 90 do
    lower_letters[string.char(code)] = string.char(code + 32)
end

function byte_ops.lower(value: string): string
    return (string.gsub(value, "[A-Z]", lower_letters))
end

local function trim_byte(code: number): boolean
    return code == 32 or (code >= 9 and code <= 13)
end

function byte_ops.trim(value: string): string
    local first, last = 1, #value
    while first <= last and trim_byte(string.byte(value, first)) do
        first += 1
    end
    while last >= first and trim_byte(string.byte(value, last)) do
        last -= 1
    end
    if first == 1 and last == #value then return value end
    return string.sub(value, first, last)
end
