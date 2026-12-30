use super::*;
use crate::spatial::{Kind, Op};
impl Checker {
    pub(super) fn spatial(
        &mut self,
        op: Op,
        args: &mut [Expr],
        locals: &Locals,
        span: Span,
    ) -> Result<Type> {
        use Op::*;
        let vector = Type::Spatial(Kind::Vector);
        let pose = Type::Spatial(Kind::Pose);
        let hit = Type::Spatial(Kind::Hit);
        let model = Type::Engine(HandleClass::Model);
        let number = Type::Number;
        let row = op
            .binding()
            .map(|(class, member, mode)| {
                bindings::lookup(class, member, mode).map_err(|why| error("E0231", span, why))
            })
            .transpose()?;
        if op.frame() {
            if matches!(op, RenderStep | CameraOverride) && self.realm != packages::Realm::Client {
                return Err(error(
                    "E0231",
                    span,
                    format!("{} requires a client crate", op.name()),
                ));
            }
            let [owner, rest @ ..] = args else {
                return Err(error("E0205", span, "expected scope and frame callback"));
            };
            let handler = match (op, rest) {
                (RenderStep | CameraOverride, [priority, handler]) => {
                    self.arguments(std::slice::from_mut(priority), &[Type::Int], locals, span)?;
                    handler
                }
                (Heartbeat, [handler]) => handler,
                _ => {
                    return Err(error(
                        "E0205",
                        span,
                        "incorrect frame registration arguments",
                    ))
                }
            };
            self.acquires = true;
            self.check_scope_owner(owner, locals)?;
            let row = row.unwrap();
            let result_ty = if op == CameraOverride {
                pose
            } else {
                Type::Unit
            };
            let mut contract =
                self.binding_event_contract(row, handler, vec![number], result_ty, locals, span)?;
            if op == CameraOverride {
                for (class, member, access) in [
                    ("Workspace", "CurrentCamera", "read"),
                    ("Camera", "CameraType", "read"),
                    ("Camera", "CameraType", "write"),
                    ("Camera", "CFrame", "read"),
                    ("Camera", "CFrame", "write"),
                ] {
                    let row = bindings::lookup(class, member, access)
                        .map_err(|why| error("E0231", span, why))?;
                    let op = row.contract().map_err(|why| error("E0231", span, why))?;
                    contract.invocation.extend(op.invocation);
                    contract.authority.extend(op.authority);
                }
            }
            self.charge(&contract, locals, span)?;
            return Ok(Type::Unit);
        }
        let (params, result) = match op {
            Font => (
                vec![
                    Type::String,
                    Type::Spatial(Kind::FontWeight),
                    Type::Spatial(Kind::FontStyle),
                ],
                Type::Spatial(Kind::Font),
            ),
            Vector2 => (vec![number; 2], Type::Spatial(Kind::Vector2)),
            Center => (vec![], Type::Spatial(Kind::Vector2)),
            UDim => (vec![number, Type::Int], Type::Spatial(Kind::UDim)),
            Radius => (vec![Type::Int], Type::Spatial(Kind::UDim)),
            UDim2 => (
                vec![number, Type::Int, number, Type::Int],
                Type::Spatial(Kind::UDim2),
            ),
            Px => (vec![Type::Int, Type::Int], Type::Spatial(Kind::UDim2)),
            Fill => (vec![], Type::Spatial(Kind::UDim2)),
            NumberKeypoint => (vec![number; 3], Type::Spatial(Kind::NumberSequenceKeypoint)),
            NumberSequence => {
                let points = Applied::Array(Type::Spatial(Kind::NumberSequenceKeypoint));
                (
                    vec![Applied::intern(&mut self.applied, points)],
                    Type::Spatial(Kind::NumberSequence),
                )
            }
            Rgb => (vec![Type::Int; 3], Type::Spatial(Kind::Color)),
            Vector => (vec![number; 3], vector),
            Pose => (vec![vector, number, number, number], pose),
            ToWorld | ToLocal => (vec![pose, pose], pose),
            Position => (vec![pose], vector),
            Delta | Add | Cross => (vec![vector, vector], vector),
            Scale => (vec![vector, number], vector),
            Dot | Distance => (vec![vector, vector], number),
            Magnitude | X | Y | Z => (vec![vector], number),
            Unit => (
                vec![vector],
                Applied::intern(&mut self.applied, Applied::Option(vector)),
            ),
            LerpVector => (vec![vector, vector, number], vector),
            LookAt => (
                vec![vector, vector],
                Applied::intern(&mut self.applied, Applied::Option(pose)),
            ),
            LerpPose => (vec![pose, pose, number], pose),
            RightVector | UpVector | LookVector => (vec![pose], vector),
            PointToWorld | DirectionToWorld | PointToLocal | DirectionToLocal => {
                (vec![pose, vector], vector)
            }
            Pivot => (vec![model], pose),
            PivotTo => (vec![model, pose], Type::Unit),
            Blockcast => (
                vec![pose, vector, vector, model],
                Applied::intern(&mut self.applied, Applied::Option(hit)),
            ),
            Raycast => (
                vec![vector, vector, model],
                Applied::intern(&mut self.applied, Applied::Option(hit)),
            ),
            RaycastAll => (
                vec![vector, vector],
                Applied::intern(&mut self.applied, Applied::Option(hit)),
            ),
            PartsInBox => (
                vec![pose, vector],
                Applied::intern(
                    &mut self.applied,
                    Applied::Array(Type::Engine(HandleClass::Instance)),
                ),
            ),
            PartsInRadius => (
                vec![vector, number],
                Applied::intern(
                    &mut self.applied,
                    Applied::Array(Type::Engine(HandleClass::Instance)),
                ),
            ),
            HitDistance => (vec![hit], number),
            HitPosition | HitNormal => (vec![hit], vector),
            HitInstance => (
                vec![hit],
                Applied::intern(
                    &mut self.applied,
                    Applied::Option(Type::Engine(HandleClass::Instance)),
                ),
            ),
            Heartbeat | RenderStep | CameraOverride => unreachable!(),
        };
        if matches!(op, Raycast | Blockcast) && args.len() == params.len() {
            let last = params.len() - 1;
            self.arguments(&mut args[..last], &params[..last], locals, span)?;
            let exclude = &mut args[last];
            match self.expr(exclude, locals, Some(model))? {
                Type::Engine(HandleClass::Model) => {}
                Type::Roblox(class) if class.name() == "Model" => {
                    self.uses_native = true;
                    self.charge_effects(
                        &[Effect::Io("roblox")],
                        Context::Frame,
                        locals,
                        exclude.span,
                    )?;
                }
                _ => {
                    return Err(error(
                        "E0201",
                        exclude.span,
                        "expected Model or Roblox.Model as the cast exclusion",
                    ))
                }
            }
        } else {
            self.arguments(args, &params, locals, span)?;
        }
        if let Some(row) = row {
            self.charge(
                &row.contract().map_err(|why| error("E0231", span, why))?,
                locals,
                span,
            )?;
        }
        Ok(result)
    }
}
