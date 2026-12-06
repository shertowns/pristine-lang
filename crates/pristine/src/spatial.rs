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
    TextYAlignment,
    HorizontalAlignment,
    VerticalAlignment,
    FillDirection,
    ScaleType,
    AutomaticSize,
    PartType,
    HumanoidStateType,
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
            | Self::TextYAlignment | Self::HorizontalAlignment | Self::VerticalAlignment
            | Self::FillDirection | Self::ScaleType | Self::AutomaticSize
            | Self::PartType | Self::HumanoidStateType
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
            Self::TextYAlignment => "TextYAlignment",
            Self::HorizontalAlignment => "HorizontalAlignment",
            Self::VerticalAlignment => "VerticalAlignment",
            Self::FillDirection => "FillDirection",
            Self::ScaleType => "ScaleType",
            Self::AutomaticSize => "AutomaticSize",
            Self::PartType => "PartType",
            Self::HumanoidStateType => "HumanoidStateType",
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
fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn scale(v: Vector, s: f64) -> Vector {
    [v[0] * s, v[1] * s, v[2] * s]
}
fn magnitude(v: Vector) -> f64 {
    dot(v, v).sqrt()
}
pub(crate) fn unit_vector(v: Vector) -> Option<Vector> {
    let m = magnitude(v);
    if !m.is_finite() || m == 0.0 {
        return None;
    }
    let out = [v[0] / m, v[1] / m, v[2] / m];
    out.into_iter().all(f64::is_finite).then_some(out)
}
pub(crate) fn look_at(pos: Vector, target: Vector) -> Option<Pose> {
    let fwd = subtract(target, pos);
    let m = magnitude(fwd);
    if !m.is_finite() || m == 0.0 {
        return None;
    }
    let z = [-fwd[0] / m, -fwd[1] / m, -fwd[2] / m];
    let up = if z[1].abs() > 0.9999 {
        [0.0, 0.0, -1.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let x = unit_vector(cross(up, z))?;
    let y = cross(z, x);
    let p = Pose {
        position: pos,
        rotation: [
            [x[0], y[0], z[0]],
            [x[1], y[1], z[1]],
            [x[2], y[2], z[2]],
        ],
    };
    p.rigid().then_some(p)
}
fn matrix_to_quat(m: [Vector; 3]) -> [f64; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let (w, x, y, z) = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        (
            0.25 * s,
            (m[2][1] - m[1][2]) / s,
            (m[0][2] - m[2][0]) / s,
            (m[1][0] - m[0][1]) / s,
        )
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        (
            (m[2][1] - m[1][2]) / s,
            0.25 * s,
            (m[0][1] + m[1][0]) / s,
            (m[0][2] + m[2][0]) / s,
        )
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        (
            (m[0][2] - m[2][0]) / s,
            (m[0][1] + m[1][0]) / s,
            0.25 * s,
            (m[1][2] + m[2][1]) / s,
        )
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        (
            (m[1][0] - m[0][1]) / s,
            (m[0][2] + m[2][0]) / s,
            (m[1][2] + m[2][1]) / s,
            0.25 * s,
        )
    };
    let n = (w * w + x * x + y * y + z * z).sqrt();
    [w / n, x / n, y / n, z / n]
}
fn quat_to_matrix([w, x, y, z]: [f64; 4]) -> [Vector; 3] {
    let (xx, yy, zz) = (x * x, y * y, z * z);
    let (xy, xz, yz) = (x * y, x * z, y * z);
    let (wx, wy, wz) = (w * x, w * y, w * z);
    [
        [1.0 - 2.0 * (yy + zz), 2.0 * (xy - wz), 2.0 * (xz + wy)],
        [2.0 * (xy + wz), 1.0 - 2.0 * (xx + zz), 2.0 * (yz - wx)],
        [2.0 * (xz - wy), 2.0 * (yz + wx), 1.0 - 2.0 * (xx + yy)],
    ]
}
fn lerp_pose(a: Pose, b: Pose, t: f64) -> Pose {
    let pos = std::array::from_fn(|i| a.position[i] + (b.position[i] - a.position[i]) * t);
    let q1 = matrix_to_quat(a.rotation);
    let mut q2 = matrix_to_quat(b.rotation);
    let mut d = q1[0] * q2[0] + q1[1] * q2[1] + q1[2] * q2[2] + q1[3] * q2[3];
    if d < 0.0 {
        q2 = q2.map(|c| -c);
        d = -d;
    }
    let q = if d > 0.9995 {
        let raw = std::array::from_fn::<f64, 4, _>(|i| q1[i] + (q2[i] - q1[i]) * t);
        let n = (raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2] + raw[3] * raw[3]).sqrt();
        raw.map(|c| c / n)
    } else {
        let theta = d.clamp(-1.0, 1.0).acos();
        let sin_t = theta.sin();
        let s1 = ((1.0 - t) * theta).sin() / sin_t;
        let s2 = (t * theta).sin() / sin_t;
        let raw = std::array::from_fn::<f64, 4, _>(|i| s1 * q1[i] + s2 * q2[i]);
        let n = (raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2] + raw[3] * raw[3]).sqrt();
        raw.map(|c| c / n)
    };
    Pose {
        position: pos,
        rotation: quat_to_matrix(q),
    }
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
    pub(crate) fn default_for(kind: Kind) -> Self {
        match kind {
            Kind::Color => Self::Color([0, 0, 0]),
            Kind::Vector => Self::Vector([0.0, 0.0, 0.0]),
            Kind::Pose => Self::Pose(Arc::new(Pose::default())),
            Kind::Vector2 => Self::Vector2([0.0, 0.0]),
            Kind::UDim => Self::UDim(0.0, 0),
            Kind::UDim2 => Self::UDim2([(0.0, 0), (0.0, 0)]),
            Kind::Font => Self::Font(Arc::new(FontValue {
                family: "rbxasset://fonts/families/SourceSansPro.json".into(),
                weight: Kind::FontWeight.enum_code("Regular").unwrap_or(400),
                style: Kind::FontStyle.enum_code("Normal").unwrap_or(0),
            })),
            Kind::NumberSequenceKeypoint => Self::NumberSequenceKeypoint([0.0, 0.0, 0.0]),
            Kind::NumberSequence => Self::NumberSequence(Arc::from([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]])),
            Kind::Hit => Self::Hit(Arc::new(Hit { distance: 0.0, position: [0.0; 3], normal: [0.0, 1.0, 0.0] })),
            enum_kind => Self::Enum(enum_kind, enum_kind.default_enum_code()),
        }
    }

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
    Add => "add",
    Scale => "scale",
    Dot => "dot",
    Cross => "cross",
    Magnitude => "magnitude",
    Distance => "distance",
    Unit => "unit",
    LerpVector => "lerpVector",
    LookAt => "lookAt",
    LerpPose => "lerpPose",
    RightVector => "rightVector",
    UpVector => "upVector",
    LookVector => "lookVector",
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
    Raycast => "raycast",
    RaycastAll => "raycastAll",
    PartsInBox => "partsInBox",
    PartsInRadius => "partsInRadius",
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
            Self::Raycast | Self::RaycastAll => ("WorldRoot", "Raycast", "call"),
            Self::PartsInBox => ("WorldRoot", "GetPartBoundsInBox", "call"),
            Self::PartsInRadius => ("WorldRoot", "GetPartBoundsInRadius", "call"),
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
            (Self::Add, [S(V(a)), S(V(b))]) => S(V(add(*a, *b))),
            (Self::Scale, [S(V(v)), N(s)]) => S(V(scale(*v, *s))),
            (Self::Dot, [S(V(a)), S(V(b))]) => {
                let d = dot(*a, *b);
                if !d.is_finite() {
                    return Err(error("R0001", span, "nonfinite spatial result"));
                }
                N(d)
            }
            (Self::Cross, [S(V(a)), S(V(b))]) => S(V(cross(*a, *b))),
            (Self::Magnitude, [S(V(v))]) => {
                let m = magnitude(*v);
                if !m.is_finite() {
                    return Err(error("R0001", span, "nonfinite spatial result"));
                }
                N(m)
            }
            (Self::Distance, [S(V(a)), S(V(b))]) => {
                let m = magnitude(subtract(*a, *b));
                if !m.is_finite() {
                    return Err(error("R0001", span, "nonfinite spatial result"));
                }
                N(m)
            }
            (Self::LerpVector, [S(V(a)), S(V(b)), N(t)]) => S(V(std::array::from_fn(|i| {
                a[i] + (b[i] - a[i]) * *t
            }))),
            (Self::LerpPose, [S(P(a)), S(P(b)), N(t)]) => S(P(Arc::new(lerp_pose(**a, **b, *t)))),
            (Self::RightVector, [S(P(p))]) => S(V([p.rotation[0][0], p.rotation[1][0], p.rotation[2][0]])),
            (Self::UpVector, [S(P(p))]) => S(V([p.rotation[0][1], p.rotation[1][1], p.rotation[2][1]])),
            (Self::LookVector, [S(P(p))]) => S(V([-p.rotation[0][2], -p.rotation[1][2], -p.rotation[2][2]])),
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
