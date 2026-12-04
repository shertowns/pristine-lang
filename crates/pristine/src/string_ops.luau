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
