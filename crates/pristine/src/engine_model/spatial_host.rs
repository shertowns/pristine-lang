use super::*;
use spatial::{Kind, Op, SpatialValue};

fn validate_exclusion(model: &ModelInstance, span: Span) -> Result<()> {
    if !model.valid(HandleClass::Model) {
        return Err(error("E0301", span, "invalid Model handle"));
    }
    Ok(())
}

impl Module {
    /// Set the deterministic world's nonyielding collision query. An unconfigured world has no colliders.
    pub fn set_model_blockcast(
        &self,
        query: impl Fn(
                spatial::Pose,
                spatial::Vector,
                spatial::Vector,
                &ModelInstance,
            ) -> std::result::Result<Option<spatial::Hit>, String>
            + 'static,
    ) {
        self.model_blockcast.replace(Some(Box::new(query)));
    }
    pub(super) fn model_spatial(
        &self,
        op: Op,
        args: &[Value],
        ty: Type,
        span: Span,
    ) -> Result<Value> {
        use SpatialValue::{Hit, Pose, Vector};
        use Value::{Engine, Spatial};
        if let Some(v) = op.evaluate(args, span)? {
            return Ok(v);
        }
        match (op, args) {
            (Op::HitInstance, [Spatial(Hit(hit))]) => {
                let found = hit
                    .instance
                    .as_ref()
                    .filter(|h| h.is_instance_or_model())
                    .cloned()
                    .map(Engine);
                Ok(self.option_value(ty, found))
            }
            (Op::Unit, [Spatial(Vector(v))]) => {
                Ok(self.option_value(ty, spatial::unit_vector(*v).map(|u| Spatial(Vector(u)))))
            }
            (Op::LookAt, [Spatial(Vector(pos)), Spatial(Vector(target))]) => Ok(self.option_value(
                ty,
                spatial::look_at(*pos, *target).map(|p| Spatial(Pose(Arc::new(p)))),
            )),
            (Op::Raycast, [Spatial(Vector(origin)), Spatial(Vector(direction)), Engine(_)])
            | (Op::RaycastAll, [Spatial(Vector(origin)), Spatial(Vector(direction))]) => {
                let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
                if !origin.iter().all(|v| v.is_finite()) || !length.is_finite() || length > 15000. {
                    return Err(error("E0301", span, "invalid raycast origin or direction"));
                }
                // Like Luau, skip the filter if the native direction rounds to zero.
                if let [_, _, Engine(exclude)] = args {
                    if direction.map(spatial::engine_number) != [0.; 3] {
                        validate_exclusion(exclude, span)?;
                    }
                }
                Ok(self.option_value(ty, None))
            }
            (Op::PartsInBox, [Spatial(Pose(p)), Spatial(Vector(size))]) => {
                if size.iter().any(|v| !v.is_finite() || *v <= 0. || *v > 512.) || !p.finite() {
                    return Err(error("E0301", span, "invalid overlap box dimensions"));
                }
                if p.position
                    .map(spatial::engine_number)
                    .iter()
                    .any(|v| !v.is_finite())
                {
                    return Err(error("R0001", span, "nonfinite spatial component"));
                }
                Ok(Value::Array(Vec::new()))
            }
            (Op::PartsInRadius, [Spatial(Vector(center)), Value::Number(radius)]) => {
                if !center.iter().all(|v| v.is_finite())
                    || !radius.is_finite()
                    || *radius <= 0.
                    || *radius > 512.
                {
                    return Err(error("E0301", span, "invalid overlap radius"));
                }
                Ok(Value::Array(Vec::new()))
            }
            (Op::Pivot, [Engine(m)]) => Ok(Spatial(Pose(Arc::new(*m.0.pivot.read().unwrap())))),
            (Op::PivotTo, [Engine(m), Spatial(Pose(p))]) => {
                *m.0.pivot.write().unwrap() = p
                    .engine_pose()
                    .ok_or_else(|| error("R0001", span, "pose exceeds engine precision"))?;
                Ok(Value::Unit)
            }
            (
                Op::Blockcast,
                [Spatial(Pose(p)), Spatial(Vector(size)), Spatial(Vector(direction)), Engine(exclude)],
            ) => {
                let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
                if size.iter().any(|v| *v <= 0. || *v > 512.) || length > 1024. {
                    return Err(error(
                        "E0301",
                        span,
                        "invalid blockcast dimensions or direction",
                    ));
                }
                let size = size.map(spatial::engine_number);
                if size.contains(&0.) {
                    return Err(error(
                        "E0301",
                        span,
                        "blockcast size below engine precision",
                    ));
                }
                let direction = direction.map(spatial::engine_number);
                let hit = if direction == [0.; 3] {
                    None
                } else {
                    let p = p
                        .engine_pose()
                        .ok_or_else(|| error("R0001", span, "pose exceeds engine precision"))?;
                    validate_exclusion(exclude, span)?;
                    if let Some(host) = self.model_blockcast.borrow().as_ref() {
                        host(p, size, direction, exclude)
                            .map_err(|why| error("E0301", span, why))?
                    } else {
                        None
                    }
                };
                let hit = hit.map(|h| Hit(Arc::new(h)));
                if hit.as_ref().is_some_and(|h| !h.valid(Kind::Hit)) {
                    return Err(error("E0301", span, "invalid blockcast result"));
                }
                Ok(self.option_value(ty, hit.map(Spatial)))
            }
            _ => Err(error("E0301", span, "invalid spatial arguments")),
        }
    }
}
