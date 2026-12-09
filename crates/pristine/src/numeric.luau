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
    if x - x == 0 then return x end
    return nil
end

--@helper chk_f
local function chk_f(x: number): number
    if x - x == 0 then return x end
    error("R0001: non-finite numeric result", 0)
end

--@helper chk_div
local function chk_div(a: number, b: number): number
    local r = a / b
    if r - r == 0 then return r end
    error("R0001: non-finite numeric result", 0)
end

--@helper chk_i MAX_INT
local function chk_i(n: number): number
    if n >= -MAX_INT and n <= MAX_INT then return n + 0 end
    error("R0001: integer overflow", 0)
end

--@helper pow
local function n_pow(x: number, y: number): number?
    local r = math.pow(x, y)
    return if r - r == 0 then r else nil
end

--@helper log10
local function n_log10(x: number): number?
    local r = math.log10(x)
    return if r - r == 0 then r else nil
end

--@helper ln
local function n_ln(x: number): number?
    local r = math.log(x)
    return if r - r == 0 then r else nil
end

--@helper exp
local function n_exp(x: number): number?
    local r = math.exp(x)
    return if r - r == 0 then r else nil
end

--@helper sqrt
local function n_sqrt(x: number): number?
    local r = math.sqrt(x)
    return if r - r == 0 then r else nil
end

--@helper asin
local function n_asin(x: number): number?
    local r = math.asin(x)
    return if r - r == 0 then r else nil
end

--@helper acos
local function n_acos(x: number): number?
    local r = math.acos(x)
    return if r - r == 0 then r else nil
end

--@helper tan
local function n_tan(x: number): number?
    local r = math.tan(x)
    return if r - r == 0 then r else nil
end

--@helper deg
local function n_deg(x: number): number?
    local r = math.deg(x)
    return if r - r == 0 then r else nil
end

--@helper lerp
local function n_lerp(a: number, b: number, t: number): number?
    local r = a + (b - a) * t
    return if r - r == 0 then r else nil
end

--@helper clamp
function numeric.clamp(x: number, lo: number, hi: number): number
    return math.min(math.max(x, lo), hi)
end

--@helper noise
local function n_noise(x: number, y: number, z: number): number
    if x < -16777216 or x > 16777216 then x = x % 256 end
    if y < -16777216 or y > 16777216 then y = y % 256 end
    if z < -16777216 or z > 16777216 then z = z % 256 end
    return math.noise(x, y, z)
end

--@helper parse_number
local function n_parse_number(text: string): number?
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
    return if x ~= nil and x - x == 0 then x else nil
end

--@helper format_fixed
local function n_format_fixed(x: number, digits: number): string?
    if digits < 0 or digits > 17 then return nil end
    return string.format("%." .. tostring(digits) .. "f", x)
end

--@helper number_text
local function n_number_text(x: number): string
    local mantissa, exponent = string.match(string.format("%.16e", x), "^(.-)e([+-]?%d+)$")
    return assert(mantissa) .. "e" .. tostring(assert(tonumber(exponent)))
end

--@helper refine
local function n_refine(x: number, lower: number, upper: number): number?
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

--@helper number_mul
local function n_number_mul(a: number, b: number): number?
    local r = a * b
    return if r - r == 0 then r else nil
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

--@helper floor MAX_INT
local function n_floor(x: number): number?
    local n = math.floor(x)
    return if n >= -MAX_INT and n <= MAX_INT then n + 0 else nil
end

--@helper round MAX_INT
local function n_round(x: number): number?
    local n = math.round(x)
    return if n >= -MAX_INT and n <= MAX_INT then n + 0 else nil
end

--@helper trunc MAX_INT
local function n_trunc(x: number): number?
    local n = if x < 0 then math.ceil(x) else math.floor(x)
    return if n >= -MAX_INT and n <= MAX_INT then n + 0 else nil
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
local function n_div_floor(a: number, b: number): number?
    if b == 0 then return nil end
    local r = math.fmod(a, b)
    local q = (a - r) / b
    if r ~= 0 and (r < 0) ~= (b < 0) then return q - 1 end
    return if q == 0 then 0 else q
end

--@helper modulo
local function n_modulo(a: number, b: number): number?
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
numeric.pow = n_pow
numeric.log10 = n_log10
numeric.ln = n_ln
numeric.exp = n_exp
numeric.sqrt = n_sqrt
numeric.asin = n_asin
numeric.acos = n_acos
numeric.tan = n_tan
numeric.deg = n_deg
numeric.lerp = n_lerp
numeric.parse_number = n_parse_number
numeric.format_fixed = n_format_fixed
numeric.number_text = n_number_text
numeric.refine = n_refine
numeric.number_mul = n_number_mul
numeric.floor = n_floor
numeric.round = n_round
numeric.trunc = n_trunc
numeric.div_floor = n_div_floor
numeric.modulo = n_modulo
return numeric
