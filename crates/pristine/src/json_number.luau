-- Luau and the reference encoder both print shortest round-tripping digits.
-- Match the reference's decimal window [1e-5, 1e16) and exponent spelling.
local function json_number(value: number): string
    if value == 0 then return "0.0" end
    local magnitude = math.abs(value)
    if magnitude >= 1e-5 and magnitude < 1e16 then
        local text = tostring(value)
        return if value % 1 == 0 then text .. ".0" else text
    end

    local text = tostring(magnitude)
    local sign = if value < 0 then "-" else ""
    if string.find(text, "e", 1, true) then
        return sign .. (string.gsub(text, "e%-0", "e-"))
    end

    -- Luau still uses decimal notation at 1e-6 and from 1e16 through 1e20.
    local digits, exponent
    if magnitude < 1 then
        digits = string.sub(text, 8) -- drop "0.00000"
        exponent = "-6"
    else
        digits = string.gsub(text, "0+$", "")
        exponent = "+" .. tostring(#text - 1)
    end
    local fraction = if #digits == 1 then "" else "." .. string.sub(digits, 2)
    return sign .. string.sub(digits, 1, 1) .. fraction .. "e" .. exponent
end
