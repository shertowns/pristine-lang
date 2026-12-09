//! Scalar primitives for typed operands. The caller maps a missing checked
//! arithmetic result to a panic, and a missing failable result to failure.
pub const LUAU: &str = include_str!("numeric.luau");
pub const MAX_INT: i64 = (1 << 53) - 1;

#[derive(Debug, Clone, Copy)]
pub(super) enum Unary {
    Sin,
    Cos,
    Atan,
    Rad,
    LowU32,
    U32ToInt,
    LowI32,
    I32ToInt,
    ToNumber,
}

impl Unary {
    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "sin" => Some(Self::Sin),
            "cos" => Some(Self::Cos),
            "atan" => Some(Self::Atan),
            "rad" => Some(Self::Rad),
            "low_u32" => Some(Self::LowU32),
            "u32_to_int" => Some(Self::U32ToInt),
            "low_i32" => Some(Self::LowI32),
            "i32_to_int" => Some(Self::I32ToInt),
            "to_number" => Some(Self::ToNumber),
            _ => None,
        }
    }

    pub(super) fn types(self) -> (super::Type, super::Type) {
        use super::Type::*;
        match self {
            Self::Sin | Self::Cos | Self::Atan | Self::Rad => (Number, Number),
            Self::LowU32 => (Int, U32),
            Self::U32ToInt => (U32, Int),
            Self::LowI32 => (Int, I32),
            Self::I32ToInt => (I32, Int),
            Self::ToNumber => (Int, Number),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum MathOp {
    Abs,
    Sign,
    Min,
    Max,
    Clamp,
    Atan2,
    Pi,
    Noise,
}

impl MathOp {
    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "abs" => Some(Self::Abs),
            "sign" => Some(Self::Sign),
            "min" => Some(Self::Min),
            "max" => Some(Self::Max),
            "clamp" => Some(Self::Clamp),
            "atan2" => Some(Self::Atan2),
            "pi" => Some(Self::Pi),
            "noise" => Some(Self::Noise),
            _ => None,
        }
    }

    pub(super) fn arity(self) -> usize {
        match self {
            Self::Pi => 0,
            Self::Abs | Self::Sign => 1,
            Self::Min | Self::Max | Self::Atan2 => 2,
            Self::Clamp | Self::Noise => 3,
        }
    }
}

const PERLIN_PERM: [u8; 256] = [
    151, 160, 137, 91, 90, 15, 131, 13, 201, 95, 96, 53, 194, 233, 7, 225,
    140, 36, 103, 30, 69, 142, 8, 99, 37, 240, 21, 10, 23, 190, 6, 148,
    247, 120, 234, 75, 0, 26, 197, 62, 94, 252, 219, 203, 117, 35, 11, 32,
    57, 177, 33, 88, 237, 149, 56, 87, 174, 20, 125, 136, 171, 168, 68, 175,
    74, 165, 71, 134, 139, 48, 27, 166, 77, 146, 158, 231, 83, 111, 229, 122,
    60, 211, 133, 230, 220, 105, 92, 41, 55, 46, 245, 40, 244, 102, 143, 54,
    65, 25, 63, 161, 1, 216, 80, 73, 209, 76, 132, 187, 208, 89, 18, 169,
    200, 196, 135, 130, 116, 188, 159, 86, 164, 100, 109, 198, 173, 186, 3, 64,
    52, 217, 226, 250, 124, 123, 5, 202, 38, 147, 118, 126, 255, 82, 85, 212,
    207, 206, 59, 227, 47, 16, 58, 17, 182, 189, 28, 42, 223, 183, 170, 213,
    119, 248, 152, 2, 44, 154, 163, 70, 221, 153, 101, 155, 167, 43, 172, 9,
    129, 22, 39, 253, 19, 98, 108, 110, 79, 113, 224, 232, 178, 185, 112, 104,
    218, 246, 97, 228, 251, 34, 242, 193, 238, 210, 144, 12, 191, 179, 162, 241,
    81, 51, 145, 235, 249, 14, 239, 107, 49, 192, 214, 31, 181, 199, 106, 157,
    184, 84, 204, 176, 115, 121, 50, 45, 127, 4, 150, 254, 138, 236, 205, 93,
    222, 114, 67, 29, 24, 72, 243, 141, 128, 195, 78, 66, 215, 61, 156, 180,
];

/// Ken Perlin's improved 3D noise matching Luau's `math.noise(x, y, z)`.
/// Coordinates outside `[-2^24, 2^24]` are reduced modulo the period `256` in
/// binary64 so `f32` conversion never overflows to `NaN` and `i32` floor stays
/// identical across x86-64 and ARM64.
pub fn perlin_noise(x: f64, y: f64, z: f64) -> f64 {
    let norm = |c: f64| if c.abs() > 16_777_216.0 { c.rem_euclid(256.0) } else { c };
    let (xf, yf, zf) = (norm(x) as f32, norm(y) as f32, norm(z) as f32);
    let fx = xf.floor();
    let fy = yf.floor();
    let fz = zf.floor();
    let xi = (fx as i32) & 255;
    let yi = (fy as i32) & 255;
    let zi = (fz as i32) & 255;
    let x = xf - fx;
    let y = yf - fy;
    let z = zf - fz;
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let lerp = |t: f32, a: f32, b: f32| a + t * (b - a);
    let grad = |h: u8, gx: f32, gy: f32, gz: f32| -> f32 {
        let h = h & 15;
        let u = if h < 8 { gx } else { gy };
        let v = if h < 4 { gy } else if h == 12 || h == 14 { gx } else { gz };
        (if (h & 1) == 0 { u } else { -u }) + (if (h & 2) == 0 { v } else { -v })
    };
    let p = |i: i32| PERLIN_PERM[(i & 255) as usize];
    let (u, v, w) = (fade(x), fade(y), fade(z));
    let a = p(xi) as i32 + yi;
    let aa = p(a) as i32 + zi;
    let ab = p(a + 1) as i32 + zi;
    let b = p(xi + 1) as i32 + yi;
    let ba = p(b) as i32 + zi;
    let bb = p(b + 1) as i32 + zi;
    let res = lerp(
        w,
        lerp(
            v,
            lerp(u, grad(p(aa), x, y, z), grad(p(ba), x - 1.0, y, z)),
            lerp(u, grad(p(ab), x, y - 1.0, z), grad(p(bb), x - 1.0, y - 1.0, z)),
        ),
        lerp(
            v,
            lerp(u, grad(p(aa + 1), x, y, z - 1.0), grad(p(ba + 1), x - 1.0, y, z - 1.0)),
            lerp(u, grad(p(ab + 1), x, y - 1.0, z - 1.0), grad(p(bb + 1), x - 1.0, y - 1.0, z - 1.0)),
        ),
    );
    f64::from(res)
}

pub fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

pub fn number_add(a: f64, b: f64) -> Option<f64> {
    finite(a + b)
}

pub fn number_sub(a: f64, b: f64) -> Option<f64> {
    finite(a - b)
}

pub fn number_mul(a: f64, b: f64) -> Option<f64> {
    finite(a * b)
}

pub fn number_div(a: f64, b: f64) -> Option<f64> {
    if b == 0.0 || !b.is_finite() {
        return None;
    }
    finite(a / b)
}

/// Rounded corner extrema bound every binary64 result on a finite rectangle.
/// Division is monotone on each side of zero. A rectangle touching zero is
/// deliberately left to the runtime check.
pub(crate) fn finite_range(op: super::Op, a: [f64; 2], b: [f64; 2]) -> Option<[f64; 2]> {
    use super::Op;
    let checked = match op {
        Op::Add => number_add,
        Op::Sub => number_sub,
        Op::Mul => number_mul,
        Op::Div if b[1] < 0.0 || b[0] > 0.0 => number_div,
        _ => return None,
    };
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for x in a {
        for y in b {
            let value = checked(x, y)?;
            lo = lo.min(value);
            hi = hi.max(value);
        }
    }
    Some([lo, hi])
}

fn converted(whole: f64) -> Option<i64> {
    (-(MAX_INT as f64)..=MAX_INT as f64)
        .contains(&whole)
        .then_some(whole as i64)
}

pub fn floor(value: f64) -> Option<i64> {
    converted(value.floor())
}

/// Nearest integer, with ties away from zero (Luau math.round).
pub fn round(value: f64) -> Option<i64> {
    converted(value.round())
}

pub fn trunc(value: f64) -> Option<i64> {
    converted(value.trunc())
}

fn checked_int(result: i128) -> Option<i64> {
    (result.abs() <= i128::from(MAX_INT)).then_some(result as i64)
}

pub fn int_add(a: i64, b: i64) -> Option<i64> {
    checked_int(i128::from(a) + i128::from(b))
}

pub fn int_sub(a: i64, b: i64) -> Option<i64> {
    checked_int(i128::from(a) - i128::from(b))
}

pub fn int_mul(a: i64, b: i64) -> Option<i64> {
    checked_int(i128::from(a) * i128::from(b))
}

fn div_mod(a: i64, b: i64) -> Option<(i64, i64)> {
    let q = a.checked_div(b)?;
    let r = a % b;
    Some(if r != 0 && (r < 0) != (b < 0) {
        (q - 1, r + b)
    } else {
        (q, r)
    })
}

pub fn div_floor(a: i64, b: i64) -> Option<i64> {
    div_mod(a, b).map(|(q, _)| q)
}

pub fn modulo(a: i64, b: i64) -> Option<i64> {
    div_mod(a, b).map(|(_, r)| r)
}

pub fn u32_add(a: u32, b: u32) -> u32 {
    a.wrapping_add(b)
}
pub fn u32_sub(a: u32, b: u32) -> u32 {
    a.wrapping_sub(b)
}
pub fn u32_mul(a: u32, b: u32) -> u32 {
    a.wrapping_mul(b)
}
pub fn i32_add(a: i32, b: i32) -> i32 {
    a.wrapping_add(b)
}
pub fn i32_sub(a: i32, b: i32) -> i32 {
    a.wrapping_sub(b)
}
pub fn i32_mul(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fmt::Write as _,
        io::Write as _,
        path::PathBuf,
        process::{Command, Stdio},
    };

    // Each assertion checks the Rust implementation now and records the same
    // input and independently computed answer for each Luau optimization level.
    fn scalar(x: f64) -> String {
        if x.is_nan() {
            return "(0/0)".into();
        }
        if x.is_infinite() {
            return if x.is_sign_negative() {
                "-math.huge"
            } else {
                "math.huge"
            }
            .into();
        }
        format!("{x:e}")
    }

    fn case(
        cases: &mut String,
        name: &str,
        a: f64,
        b: Option<f64>,
        want: Option<f64>,
        got: Option<f64>,
    ) {
        assert_eq!(
            got.map(f64::to_bits),
            want.map(f64::to_bits),
            "{name}({a}, {b:?})"
        );
        let want = want.map(scalar).unwrap_or_else(|| "nil".into());
        let b = b.map(scalar).unwrap_or_else(|| "nil".into());
        writeln!(cases, "check('{name}', {}, {b}, {want})", scalar(a)).unwrap();
    }

    fn int_cases(cases: &mut String, a: i64, b: i64) {
        let (x, y) = (a as i128, b as i128);
        let bound = i128::from(MAX_INT);
        for (op, exact, got) in [
            ("int_add", x + y, int_add(a, b)),
            ("int_sub", x - y, int_sub(a, b)),
            ("int_mul", x * y, int_mul(a, b)),
        ] {
            let want = (-bound..=bound).contains(&exact).then_some(exact as f64);
            case(
                cases,
                op,
                a as f64,
                Some(b as f64),
                want,
                got.map(|n| n as f64),
            );
        }
        // Euclidean remainder is positive. Negating the dividend and result
        // gives a nonpositive remainder for a negative divisor.
        let rem = (y != 0).then(|| (x * y.signum()).rem_euclid(y.abs()) * y.signum());
        for (op, want, got) in [
            ("div_floor", rem.map(|r| (x - r) / y), div_floor(a, b)),
            ("modulo", rem, modulo(a, b)),
        ] {
            case(
                cases,
                op,
                a as f64,
                Some(b as f64),
                want.map(|n| n as f64),
                got.map(|n| n as f64),
            );
        }
    }

    fn word_cases(cases: &mut String, a: u32, b: u32) {
        let (x, y) = (i128::from(a), i128::from(b));
        let (sa, sb) = (a as i32, b as i32);
        for (uop, sop, exact, ugot, sgot) in [
            ("u32_add", "i32_add", x + y, u32_add(a, b), i32_add(sa, sb)),
            ("u32_sub", "i32_sub", x - y, u32_sub(a, b), i32_sub(sa, sb)),
            ("u32_mul", "i32_mul", x * y, u32_mul(a, b), i32_mul(sa, sb)),
        ] {
            let low = exact.rem_euclid(1 << 32);
            let signed = if low >= 1 << 31 { low - (1 << 32) } else { low };
            case(
                cases,
                uop,
                a.into(),
                Some(b.into()),
                Some(low as f64),
                Some(ugot.into()),
            );
            case(
                cases,
                sop,
                sa.into(),
                Some(sb.into()),
                Some(signed as f64),
                Some(sgot.into()),
            );
        }
    }

    fn float_cases(cases: &mut String) {
        let max = MAX_INT as f64;
        for (x, fl, ro, tr) in [
            (-0.0, 0., 0., 0.),
            (0.5, 0., 1., 0.),
            (-0.5, -1., -1., 0.),
            (0.49999999999999994, 0., 0., 0.),
            (-0.49999999999999994, -1., 0., 0.),
            (max, max, max, max),
            (-max, -max, -max, -max),
            (
                4503599627370495.5,
                4503599627370495.,
                4503599627370496.,
                4503599627370495.,
            ),
        ] {
            for (name, want, got) in [
                ("floor", fl, floor(x)),
                ("round", ro, round(x)),
                ("trunc", tr, trunc(x)),
            ] {
                case(cases, name, x, None, Some(want), got.map(|n| n as f64));
            }
        }
        for x in [
            max + 1.,
            -max - 1.,
            f64::MAX,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            for (name, got) in [
                ("floor", floor(x)),
                ("round", round(x)),
                ("trunc", trunc(x)),
            ] {
                case(cases, name, x, None, None, got.map(|n| n as f64));
            }
        }
        for x in [
            -0.,
            f64::from_bits(1),
            f64::MAX,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NAN,
        ] {
            case(
                cases,
                "finite",
                x,
                None,
                x.is_finite().then_some(x),
                finite(x),
            );
        }
        for (a, b, want) in [
            (3., 2., Some(1.5)),
            (0., -2., Some(-0.)),
            (-0., -2., Some(0.)),
            (f64::from_bits(1), 2., Some(0.)),
            (f64::MAX, 0.5, None),
            (1., 0., None),
            (1., -0., None),
            (0., 0., None),
            (1., f64::INFINITY, None),
            (f64::INFINITY, 1., None),
            (1., f64::NAN, None),
        ] {
            case(cases, "number_div", a, Some(b), want, number_div(a, b));
        }
        for (name, a, b, want, got) in [
            (
                "number_add",
                f64::MAX,
                f64::MAX,
                None,
                number_add(f64::MAX, f64::MAX),
            ),
            (
                "number_sub",
                -f64::MAX,
                f64::MAX,
                None,
                number_sub(-f64::MAX, f64::MAX),
            ),
            ("number_mul", -f64::MAX, 2., None, number_mul(-f64::MAX, 2.)),
            ("number_add", 1.25, 0.5, Some(1.75), number_add(1.25, 0.5)),
            ("number_sub", 1.25, 0.5, Some(0.75), number_sub(1.25, 0.5)),
            ("number_mul", 1.25, 0.5, Some(0.625), number_mul(1.25, 0.5)),
        ] {
            case(cases, name, a, Some(b), want, got);
        }
    }

    #[test]
    fn numeric_oracle_at_all_luau_optimization_levels() {
        let mut cases = String::new();
        let ints = [
            -MAX_INT,
            -MAX_INT + 1,
            -3002399751580331,
            -3,
            -2,
            -1,
            0,
            1,
            2,
            3,
            3002399751580331,
            MAX_INT - 1,
            MAX_INT,
        ];
        for a in ints {
            for b in ints {
                int_cases(&mut cases, a, b);
            }
        }
        let words = [
            0,
            1,
            2,
            65535,
            65536,
            65537,
            0x7fff_ffff,
            0x8000_0000,
            0xffff_fffe,
            u32::MAX,
        ];
        for a in words {
            for b in words {
                word_cases(&mut cases, a, b);
            }
        }
        let mut state = 0x1133_4477_99cc_aaffu64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..1024 {
            let (a, b) = (next(), next());
            int_cases(
                &mut cases,
                (a as i64) % (MAX_INT + 1),
                (b as i64) % (MAX_INT + 1),
            );
            word_cases(&mut cases, a as u32, b as u32);
        }
        float_cases(&mut cases);
        let count = cases.lines().count();
        let runner = format!(
            r#"
local luau = require("@lune/luau")
for level = 0, 2 do
    local numeric = luau.load(luau.compile([==[{LUAU}]==], {{optimizationLevel = level}}))()
    local count = 0
    local function check(op, a, b, expected)
        local actual = numeric[op](a, b)
        assert(actual == expected and (actual ~= 0 or 1/actual == 1/expected),
            string.format("O%d %s(%s, %s): got %s, expected %s", level, op, tostring(a), tostring(b), tostring(actual), tostring(expected)))
        count += 1
    end
    {cases}
    assert(count == {count})
    print(string.format("O%d passed %d numeric cases", level, count))
end
"#
        );
        let cwd = std::env::current_dir().unwrap();
        let lune: PathBuf = cwd
            .ancestors()
            .map(|p| p.join("tools/.bin/lune"))
            .find(|p| p.is_file())
            .expect("install the pinned Lune using tools/setup-lune.sh");
        let mut child = Command::new(lune)
            .args(["run", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(runner.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        print!("{}", String::from_utf8_lossy(&output.stdout));
    }
}
