//! Finite value types shared by the compiled engine ABI and reference host.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Color,
    Vector,
    Pose,
    Hit,
}
impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Color => "Color3",
            Self::Vector => "Vector3",
            Self::Pose => "CFrame",
            Self::Hit => "SpatialHit",
        }
    }
    pub(crate) fn named(s: &str) -> Option<Self> {
        [Self::Color, Self::Vector, Self::Pose, Self::Hit]
            .into_iter()
            .find(|k| k.name() == s)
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
// Keep ordinary evaluator values small. Transforms and query hits are immutable.
#[derive(Clone, Debug, PartialEq)]
pub enum SpatialValue {
    Color([u8; 3]),
    Vector(Vector),
    Pose(Arc<Pose>),
    Hit(Arc<Hit>),
}
impl SpatialValue {
    pub(crate) fn luau_literal(&self) -> String {
        let (kind, components): (Kind, Vec<_>) = match self {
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
        let result = match (self, args) {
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
