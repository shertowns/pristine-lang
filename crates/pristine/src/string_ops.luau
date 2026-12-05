local text_ops = {}

local function upper_letter(c: string): string
    return string.char(string.byte(c) - 32)
end

function text_ops.ascii_upper(value: string): string
    return (string.gsub(value, "[a-z]", upper_letter))
end

function text_ops.truncate_bytes(value: string, limit: number): string
    if limit <= 0 then return "" end
    if limit >= #value then return value end
    -- If the first excluded byte is a continuation, exclude its whole character.
    local next_start = assert(utf8.offset(value, 0, limit + 1))
    return string.sub(value, 1, next_start - 1)
end

function text_ops.int_text(value: number): string
    return if value == 0 then "0" else string.format("%.0f", value)
end

function text_ops.starts_with(value: string, prefix: string): boolean
    return #prefix <= #value and string.sub(value, 1, #prefix) == prefix
end

function text_ops.ends_with(value: string, suffix: string): boolean
    if #suffix == 0 then return true end
    return #suffix <= #value and string.sub(value, -#suffix) == suffix
end

function text_ops.str_slice(value: string, start: number, finish: number): string
    local len = #value
    local lo = math.clamp(start, 0, len)
    local hi = math.clamp(finish, 0, len)
    while lo < len do
        local b = string.byte(value, lo + 1)
        if b < 128 or b >= 192 then break end
        lo += 1
    end
    while hi > 0 and hi < len do
        local b = string.byte(value, hi + 1)
        if b < 128 or b >= 192 then break end
        hi -= 1
    end
    if lo >= hi then return "" end
    return string.sub(value, lo + 1, hi)
end

function text_ops.str_split(value: string, sep: string): {string}
    local out: {string} = {}
    if #sep == 0 then
        for _, cp in utf8.codes(value) do
            table.insert(out, utf8.char(cp))
        end
        return table.freeze(out)
    end
    local pos = 1
    while true do
        local found, last = string.find(value, sep, pos, true)
        if not found then
            table.insert(out, string.sub(value, pos))
            break
        end
        table.insert(out, string.sub(value, pos, found - 1))
        pos = (last :: number) + 1
    end
    return table.freeze(out)
end

function text_ops.str_replace(value: string, from: string, to: string): string
    if #from == 0 then return value end
    local out: {string} = {}
    local pos = 1
    while true do
        local found, last = string.find(value, from, pos, true)
        if not found then
            table.insert(out, string.sub(value, pos))
            break
        end
        table.insert(out, string.sub(value, pos, found - 1))
        table.insert(out, to)
        pos = (last :: number) + 1
    end
    return table.concat(out)
end
