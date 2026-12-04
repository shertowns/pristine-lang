return {
    clamp01 = function(x) return math.clamp(x, 0, 1) end,
    lerp = function(a, b, t) return a + (b - a) * t end,
    quadOut = function(t) return 1 - (1 - t) * (1 - t) end,
    outCubic = function(t) return 1 - math.pow(1 - math.clamp(t, 0, 1), 3) end,
    smoothstep = function(t)
        t = math.clamp(t, 0, 1)
        return t * t * (3 - 2 * t)
    end,
}
