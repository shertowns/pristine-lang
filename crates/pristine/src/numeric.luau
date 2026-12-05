--!strict
-- Each section names its helper and its earlier dependencies for emission.
local numeric = {}
--@helper MAX_INT
local MAX_INT = 9007199254740991
--@helper WORD
local WORD = 4294967296
--@helper HALF
local HALF = 65536

--@helper finite
function numeric.finite(x: number): number?
    if x > -math.huge and x < math.huge then return x end
    return nil
end

--@helper pow finite
function numeric.pow(x: number, y: number): number?
    return numeric.finite(x ^ y)
end

--@helper log10 finite
function numeric.log10(x: number): number?
    return numeric.finite(math.log10(x))
end

--@helper ln finite
function numeric.ln(x: number): number?
    return numeric.finite(math.log(x))
end

--@helper exp finite
function numeric.exp(x: number): number?
    return numeric.finite(math.exp(x))
end

--@helper sqrt finite
function numeric.sqrt(x: number): number?
    return numeric.finite(math.sqrt(x))
end

--@helper asin finite
function numeric.asin(x: number): number?
    return numeric.finite(math.asin(x))
end

--@helper acos finite
function numeric.acos(x: number): number?
    return numeric.finite(math.acos(x))
end

--@helper tan finite
function numeric.tan(x: number): number?
    return numeric.finite(math.tan(x))
end

--@helper deg finite
function numeric.deg(x: number): number?
    return numeric.finite(math.deg(x))
end

--@helper lerp finite
function numeric.lerp(a: number, b: number, t: number): number?
    return numeric.finite(a + (b - a) * t)
end

--@helper clamp
function numeric.clamp(x: number, lo: number, hi: number): number
    return math.min(math.max(x, lo), hi)
end

--@helper parse_number finite
function numeric.parse_number(text: string): number?
    local exponent = string.find(text, "[eE]")
    local mantissa = text
    if exponent then
        if not string.match(text, "^[eE][+-]?%d+$", exponent) then return nil end
        mantissa = string.sub(text, 1, exponent - 1)
    end
    if not (string.match(mantissa, "^[+-]?%d+$")
        or string.match(mantissa, "^[+-]?%d+%.%d*$")
        or string.match(mantissa, "^[+-]?%.%d+$")) then return nil end
    local x = tonumber(text)
    return if x ~= nil then numeric.finite(x) else nil
end

--@helper format_fixed
function numeric.format_fixed(x: number, digits: number): string?
    if digits < 0 or digits > 17 then return nil end
    return string.format("%." .. tostring(digits) .. "f", x)
end

--@helper number_text
function numeric.number_text(x: number): string
    local mantissa, exponent = string.match(string.format("%.16e", x), "^(.-)e([+-]?%d+)$")
    return assert(mantissa) .. "e" .. tostring(assert(tonumber(exponent)))
end

--@helper refine
function numeric.refine(x: number, lower: number, upper: number): number?
    return if lower <= x and x <= upper then x else nil
end

--@helper number_add finite
function numeric.number_add(a: number, b: number): number?
    return numeric.finite(a + b)
end

--@helper number_sub finite
function numeric.number_sub(a: number, b: number): number?
    return numeric.finite(a - b)
end

--@helper number_mul finite
function numeric.number_mul(a: number, b: number): number?
    return numeric.finite(a * b)
end

--@helper number_div finite
function numeric.number_div(a: number, b: number): number?
    if b == 0 or numeric.finite(b) == nil then return nil end
    return numeric.finite(a / b)
end

--@helper checkedInt MAX_INT
-- All callers supply an integral result. Pristine int has only one zero.
local function checkedInt(n: number): number?
    if n == 0 then return 0 end
    if n >= -MAX_INT and n <= MAX_INT then return n end
    return nil
end

--@helper floor checkedInt
function numeric.floor(x: number): number?
    return checkedInt(math.floor(x))
end

--@helper round checkedInt
function numeric.round(x: number): number?
    return checkedInt(math.round(x))
end

--@helper trunc checkedInt
function numeric.trunc(x: number): number?
    return checkedInt(if x < 0 then math.ceil(x) else math.floor(x))
end

--@helper int_add checkedInt
function numeric.int_add(a: number, b: number): number?
    return checkedInt(a + b)
end

--@helper int_sub checkedInt
function numeric.int_sub(a: number, b: number): number?
    return checkedInt(a - b)
end

--@helper int_mul checkedInt
function numeric.int_mul(a: number, b: number): number?
    return checkedInt(a * b)
end

--@helper div_floor
-- Subtracting the truncating remainder before division makes the quotient
-- exactly representable, including at the safe-integer limits.
function numeric.div_floor(a: number, b: number): number?
    if b == 0 then return nil end
    local r = math.fmod(a, b)
    local q = (a - r) / b
    if r ~= 0 and (r < 0) ~= (b < 0) then return q - 1 end
    return if q == 0 then 0 else q
end

--@helper modulo
function numeric.modulo(a: number, b: number): number?
    if b == 0 then return nil end
    local r = math.fmod(a, b)
    if r == 0 then return 0 end
    return if (r < 0) ~= (b < 0) then r + b else r
end

--@helper u32_add WORD
function numeric.u32_add(a: number, b: number): number
    return (a + b) % WORD
end

--@helper u32_sub WORD
function numeric.u32_sub(a: number, b: number): number
    return (a - b) % WORD
end

--@helper u32_mul WORD HALF
function numeric.u32_mul(a: number, b: number): number
    local loA, loB = a % HALF, b % HALF
    local hiA, hiB = math.floor(a / HALF), math.floor(b / HALF)
    local cross = (loA * hiB + hiA * loB) % HALF
    return (loA * loB + cross * HALF) % WORD
end

--@helper signed WORD
local function signed(bits: number): number
    return if bits >= 2147483648 then bits - WORD else bits
end

--@helper low_i32 signed WORD
function numeric.low_i32(value: number): number
    return signed((value % WORD) + 0)
end

--@helper i32_add signed u32_add
function numeric.i32_add(a: number, b: number): number
    return signed(numeric.u32_add(a, b))
end

--@helper i32_sub signed u32_sub
function numeric.i32_sub(a: number, b: number): number
    return signed(numeric.u32_sub(a, b))
end

--@helper i32_mul signed u32_mul
function numeric.i32_mul(a: number, b: number): number
    return signed(numeric.u32_mul(a, b))
end

--@end
return numeric
