//! Finite value types shared by the compiled engine ABI and reference host.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    EasingStyle,
    EasingDirection,
    KeyCode,
    FontWeight,
    FontStyle,
    Material,
    HighlightDepthMode,
    TextXAlignment,
    ApplyStrokeMode,
    BorderStrokePosition,
    Font,
    Vector2,
    UDim,
    UDim2,
    NumberSequenceKeypoint,
    NumberSequence,
    Color,
    Vector,
    Pose,
    Hit,
}
mod enums;

impl Kind {
    pub(crate) fn factory_type(self) -> Option<&'static str> {
        match self {
            Self::Hit => None,
            Self::Vector | Self::Pose | Self::Color | Self::Vector2 | Self::UDim | Self::UDim2
            | Self::EasingStyle | Self::EasingDirection | Self::KeyCode | Self::FontWeight
            | Self::FontStyle | Self::Material | Self::HighlightDepthMode | Self::TextXAlignment
            | Self::ApplyStrokeMode | Self::BorderStrokePosition
            | Self::Font | Self::NumberSequenceKeypoint | Self::NumberSequence => Some(self.name()),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::EasingStyle => "EasingStyle",
            Self::EasingDirection => "EasingDirection",
            Self::KeyCode => "KeyCode",
            Self::FontWeight => "FontWeight",
            Self::FontStyle => "FontStyle",
            Self::Material => "Material",
            Self::HighlightDepthMode => "HighlightDepthMode",
            Self::TextXAlignment => "TextXAlignment",
            Self::ApplyStrokeMode => "ApplyStrokeMode",
            Self::BorderStrokePosition => "BorderStrokePosition",
            Self::Vector2 => "Vector2",
            Self::UDim => "UDim",
            Self::UDim2 => "UDim2",
            Self::NumberSequenceKeypoint => "NumberSequenceKeypoint",
            Self::NumberSequence => "NumberSequence",
            Self::Color => "Color3",
            Self::Font => "Font",
            Self::Vector => "Vector3",
            Self::Pose => "CFrame",
            Self::Hit => "SpatialHit",
        }
    }
    pub(crate) fn named(s: &str) -> Option<Self> {
        [Self::NumberSequenceKeypoint, Self::NumberSequence, Self::Vector2, Self::UDim,
            Self::UDim2, Self::Color, Self::Font, Self::Vector, Self::Pose, Self::Hit]
            .into_iter()
            .find(|k| k.name() == s)
            .or_else(|| Self::enum_family(s))
    }
}

pub type Vector = [f64; 3];
pub(super) fn engine_number(n: f64) -> f64 {
    (n as f32).into()
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: Vector,
    pub rotation: [Vector; 3],
}
impl Default for Pose {
    fn default() -> Self {
        Self {
            position: [0.; 3],
            rotation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        }
    }
}
fn add(a: Vector, b: Vector) -> Vector {
    std::array::from_fn(|i| a[i] + b[i])
}
fn subtract(a: Vector, b: Vector) -> Vector {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn transpose(m: [Vector; 3]) -> [Vector; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| m[j][i]))
}
fn apply(m: [Vector; 3], v: Vector) -> Vector {
    m.map(|r| dot(r, v))
}
fn product(a: [Vector; 3], b: [Vector; 3]) -> [Vector; 3] {
    let cols = transpose(b);
    a.map(|r| cols.map(|c| dot(r, c)))
}
impl Pose {
    fn euler(position: Vector, x: f64, y: f64, z: f64) -> Self {
        let (sx, cx) = x.sin_cos();
        let (sy, cy) = y.sin_cos();
        let (sz, cz) = z.sin_cos();
        Self {
            position,
            rotation: [
                [cy * cz, -cy * sz, sy],
                [sx * sy * cz + cx * sz, cx * cz - sx * sy * sz, -sx * cy],
                [sx * sz - cx * sy * cz, cx * sy * sz + sx * cz, cx * cy],
            ],
        }
    }
    fn compose(self, local: Self) -> Self {
        Self {
            position: add(self.position, apply(self.rotation, local.position)),
            rotation: product(self.rotation, local.rotation),
        }
    }
    fn relative(self, world: Self) -> Self {
        let inv = transpose(self.rotation);
        Self {
            position: apply(inv, subtract(world.position, self.position)),
            rotation: product(inv, world.rotation),
        }
    }
    pub fn finite(self) -> bool {
        self.position
            .into_iter()
            .chain(self.rotation.into_iter().flatten())
            .all(f64::is_finite)
    }
    fn rigid(self) -> bool {
        let [a, b, c] = self.rotation;
        let cross = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        self.finite()
            && [a, b, c]
                .into_iter()
                .all(|v| (dot(v, v) - 1.).abs() <= 1e-4)
            && dot(a, b).abs() <= 1e-4
            && dot(a, c).abs() <= 1e-4
            && dot(b, c).abs() <= 1e-4
            && (dot(cross, c) - 1.).abs() <= 1e-4
    }
    pub(super) fn engine_pose(self) -> Option<Self> {
        let pose = Self {
            position: self.position.map(engine_number),
            rotation: self.rotation.map(|r| r.map(engine_number)),
        };
        pose.rigid().then_some(pose)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub distance: f64,
    pub position: Vector,
    pub normal: Vector,
}
#[derive(Clone, Debug, PartialEq)]
pub struct FontValue {
    family: String,
    weight: i32,
    style: i32,
}

// Keep ordinary evaluator values small. Transforms and query hits are immutable.
#[derive(Clone, Debug, PartialEq)]
pub enum SpatialValue {
    Enum(Kind, i32),
    Font(Arc<FontValue>),
    Vector2([f64; 2]),
    UDim(f64, i32),
    UDim2([(f64, i32); 2]),
    NumberSequenceKeypoint([f32; 3]),
    NumberSequence(Arc<[[f32; 3]]>),
    Color([u8; 3]),
    Vector(Vector),
    Pose(Arc<Pose>),
    Hit(Arc<Hit>),
}
fn valid_keypoint([time, value, envelope]: [f32; 3]) -> bool {
    (0.0..=1.0).contains(&time) && value.is_finite() && envelope.is_finite() && envelope >= 0.0
}
fn validate_sequence(points: &[[f32; 3]]) -> std::result::Result<(), &'static str> {
    if !(2..=20).contains(&points.len()) {
        return Err("NumberSequence requires 2..20 keypoints");
    }
    if !points.iter().copied().all(valid_keypoint) {
        return Err("invalid NumberSequenceKeypoint components");
    }
    if points[0][0] != 0.0 || points[points.len() - 1][0] != 1.0 {
        return Err("NumberSequence must start at 0 and end at 1");
    }
    if points.windows(2).any(|p| p[0][0] > p[1][0]) {
        return Err("NumberSequence times must be nondecreasing");
    }
    Ok(())
}
impl SpatialValue {
    pub(crate) fn luau_literal(&self) -> String {
        let (kind, components): (Kind, Vec<_>) = match self {
            Self::Enum(family, code) => (*family, vec![f64::from(*code)]),
            Self::Font(font) => return format!(
                "engine.spatial.font({}, {}, {})",
                strings::luau_literal(&font.family),
                Self::Enum(Kind::FontWeight, font.weight).luau_literal(),
                Self::Enum(Kind::FontStyle, font.style).luau_literal(),
            ),
            Self::Vector2(v) => (Kind::Vector2, v.to_vec()),
            Self::UDim(scale, offset) => (Kind::UDim, vec![*scale, f64::from(*offset)]),
            Self::UDim2([(xs, xo), (ys, yo)]) => (
                Kind::UDim2,
                vec![*xs, f64::from(*xo), *ys, f64::from(*yo)],
            ),
            Self::NumberSequenceKeypoint(p) => (Kind::NumberSequenceKeypoint, p.map(f64::from).to_vec()),
            Self::NumberSequence(points) => (Kind::NumberSequence, points.iter().flatten().copied().map(f64::from).collect()),
            Self::Color(rgb) => (Kind::Color, rgb.map(f64::from).to_vec()),
            Self::Vector(v) => (Kind::Vector, v.to_vec()),
            Self::Pose(p) => (
                Kind::Pose,
                p.position
                    .into_iter()
                    .chain(p.rotation.into_iter().flatten())
                    .collect(),
            ),
            Self::Hit(h) => (
                Kind::Hit,
                std::iter::once(h.distance)
                    .chain(h.position)
                    .chain(h.normal)
                    .collect(),
            ),
        };
        let values = components
            .iter()
            .map(|x| format!("{x:e}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("engine.spatial.literal('{}',{{{values}}})", kind.name())
    }
    pub(crate) fn valid(&self, k: Kind) -> bool {
        match (self, k) {
            (Self::Enum(family, code), _) => *family == k && k.has_enum_code(*code),
            (Self::Font(_), Kind::Font) => true,
            (Self::Vector2(v), Kind::Vector2) => v.iter().all(|n| n.abs() <= f64::from(f32::MAX)),
            (Self::UDim(s, _), Kind::UDim) => s.abs() <= f64::from(f32::MAX),
            (Self::UDim2(dims), Kind::UDim2) => dims.iter().all(|(s, _)| s.abs() <= f64::from(f32::MAX)),
            (Self::NumberSequenceKeypoint(p), Kind::NumberSequenceKeypoint) => valid_keypoint(*p),
            (Self::NumberSequence(points), Kind::NumberSequence) => validate_sequence(points).is_ok(),
            (Self::Color(_), Kind::Color) => true,
            (Self::Vector(v), Kind::Vector) => v.iter().copied().all(f64::is_finite),
            (Self::Pose(p), Kind::Pose) => p.rigid(),
            (Self::Hit(h), Kind::Hit) => {
                h.distance.is_finite()
                    && h.distance >= 0.
                    && h.position.into_iter().chain(h.normal).all(f64::is_finite)
            }
            _ => false,
        }
    }
}

macro_rules! operations {
    ($($tag:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(crate) enum Op { $($tag),+ }
        impl Op {
            pub(crate) fn name(self)-> &'static str {match self { $(Self::$tag => $name),+ }}
            pub(crate) fn named(s:&str)->Option<Self> {match s { $($name=>Some(Self::$tag),)+ _=>None }}
        }
    }
}
operations! {
    Font => "font",
    Vector2 => "vector2",
    UDim => "udim",
    UDim2 => "udim2",
    NumberKeypoint => "numberKeypoint",
    NumberSequence => "numberSequence",
    Rgb => "rgb",
    Vector => "vector",
    Pose => "pose",
    ToWorld => "toWorld",
    ToLocal => "toLocal",
    Position => "position",
    Delta => "delta",
    X => "x",
    Y => "y",
    Z => "z",
    PointToWorld => "pointToWorld",
    DirectionToWorld => "directionToWorld",
    PointToLocal => "pointToLocal",
    NativePointToLocal => "nativePointToLocal",
    DirectionToLocal => "directionToLocal",
    Pivot => "pivot",
    PivotTo => "pivotTo",
    Blockcast => "blockcast",
    HitDistance => "hitDistance",
    HitPosition => "hitPosition",
    HitNormal => "hitNormal",
    FindModel => "findModel",
    FindFolder => "findFolder",
    FindModelRef => "findModelRef",
    HullSize => "hullSize",
    Heartbeat => "heartbeat",
    RenderStep => "renderStep",
    CameraOverride => "cameraOverride",
}
impl Op {
    pub(crate) fn binding(self) -> Option<(&'static str, &'static str, &'static str)> {
        Some(match self {
            Self::Pivot => ("Model", "GetPivot", "call"),
            Self::PivotTo => ("Model", "PivotTo", "call"),
            Self::Blockcast => ("WorldRoot", "Blockcast", "call"),
            Self::HullSize => ("Instance", "GetAttribute", "call"),
            Self::FindModel | Self::FindFolder | Self::FindModelRef => {
                ("Instance", "GetChildren", "call")
            }
            Self::Heartbeat => ("RunService", "Heartbeat", "connect"),
            Self::RenderStep | Self::CameraOverride => ("RunService", "BindToRenderStep", "call"),
            _ => return None,
        })
    }
    pub(crate) fn frame(self) -> bool {
        matches!(
            self,
            Self::Heartbeat | Self::RenderStep | Self::CameraOverride
        )
    }
    pub(crate) fn evaluate(self, args: &[Value], span: Span) -> Result<Option<Value>> {
        use SpatialValue::{Hit as H, Pose as P, Vector as V};
        use Value::{Number as N, Spatial as S};
        let offset = |n: i64| {
            i32::try_from(n)
                .map_err(|_| error("R0001", span, "UDim offset exceeds signed 32-bit range"))
        };
        let layout = |v: SpatialValue, kind| {
            if v.valid(kind) {
                Ok(S(v))
            } else {
                Err(error("R0001", span, "layout component exceeds native range"))
            }
        };
        let result = match (self, args) {
            (Self::Font, [Value::String(family), S(SpatialValue::Enum(Kind::FontWeight, weight)), S(SpatialValue::Enum(Kind::FontStyle, style))]) => {
                S(SpatialValue::Font(Arc::new(FontValue {
                    family: family.clone(), weight: *weight, style: *style,
                })))
            }
            (Self::Vector2, [N(x), N(y)]) => {
                layout(SpatialValue::Vector2([*x, *y]), Kind::Vector2)?
            }
            (Self::UDim, [N(s), Value::Int(o)]) => {
                layout(SpatialValue::UDim(*s, offset(*o)?), Kind::UDim)?
            }
            (Self::UDim2, [N(xs), Value::Int(xo), N(ys), Value::Int(yo)]) => {
                let dims = [(*xs, offset(*xo)?), (*ys, offset(*yo)?)];
                layout(SpatialValue::UDim2(dims), Kind::UDim2)?
            }
            (Self::NumberKeypoint, [N(t), N(v), N(e)]) => {
                let point = [*t as f32, *v as f32, *e as f32];
                if !valid_keypoint(point) {
                    return Err(error("R0001", span, "invalid NumberSequenceKeypoint components"));
                }
                S(SpatialValue::NumberSequenceKeypoint(point))
            }
            (Self::NumberSequence, [Value::Array(items)]) => {
                if !(2..=20).contains(&items.len()) {
                    return Err(error("R0001", span, "NumberSequence requires 2..20 keypoints"));
                }
                let points = items.iter().map(|item| match item {
                    S(SpatialValue::NumberSequenceKeypoint(p)) => Ok(*p),
                    _ => Err(error("R0001", span, "expected NumberSequenceKeypoint")),
                }).collect::<Result<Vec<_>>>()?;
                validate_sequence(&points).map_err(|why| error("R0001", span, why))?;
                S(SpatialValue::NumberSequence(points.into()))
            }
            (Self::Rgb, [Value::Int(r), Value::Int(g), Value::Int(b)]) => {
                let channel = |n| u8::try_from(n)
                    .map_err(|_| error("R0001", span, "RGB channel must be an integer in 0..255"));
                S(SpatialValue::Color([channel(*r)?, channel(*g)?, channel(*b)?]))
            }
            (Self::Vector, [N(x), N(y), N(z)]) => S(V([*x, *y, *z])),
            (Self::Pose, [S(V(p)), N(x), N(y), N(z)]) => S(P(Arc::new(Pose::euler(*p, *x, *y, *z)))),
            (Self::Position, [S(P(p))]) => S(V(p.position)),
            (Self::Delta, [S(V(a)), S(V(b))]) => S(V(subtract(*a, *b))),
            (Self::X, [S(V(v))]) => N(v[0]),
            (Self::Y, [S(V(v))]) => N(v[1]),
            (Self::Z, [S(V(v))]) => N(v[2]),
            (Self::ToWorld, [S(P(base)), S(P(local))]) => S(P(Arc::new(base.compose(**local)))),
            (Self::ToLocal, [S(P(base)), S(P(world))]) => S(P(Arc::new(base.relative(**world)))),
            (Self::PointToWorld, [S(P(base)), S(V(p))]) => {
                S(V(add(base.position, apply(base.rotation, *p))))
            }
            (Self::DirectionToWorld, [S(P(base)), S(V(p))]) => S(V(apply(base.rotation, *p))),
            (Self::PointToLocal, [S(P(base)), S(V(p))]) => S(V(apply(
                transpose(base.rotation),
                subtract(*p, base.position),
            ))),
            (Self::DirectionToLocal, [S(P(base)), S(V(p))]) => {
                S(V(apply(transpose(base.rotation), *p)))
            }
            (Self::HitDistance, [S(H(hit))]) => N(hit.distance),
            (Self::HitPosition, [S(H(hit))]) => S(V(hit.position)),
            (Self::HitNormal, [S(H(hit))]) => S(V(hit.normal)),
            _ => return Ok(None),
        };
        if matches!(result,S(V(v)) if !v.into_iter().all(f64::is_finite))
            || matches!(&result,S(P(p)) if !p.rigid())
        {
            return Err(error("R0001", span, "nonfinite spatial result"));
        }
        Ok(Some(result))
    }
}
pub(crate) type NativePointToLocalHost = dyn Fn(Pose, Vector) -> std::result::Result<Vector, String>;
pub type QueryHost =
    dyn Fn(Pose, Vector, Vector, &ModelInstance) -> std::result::Result<Option<Hit>, String>;
