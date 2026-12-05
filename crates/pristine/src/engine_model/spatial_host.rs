use super::*;
use spatial::{Kind, Op, SpatialValue};

impl ModelInstance {
    /// Set the target of an ObjectValue in a deterministic streamed scene.
    pub fn set_object_value(&self, target: Option<&ModelInstance>) {
        assert_eq!(self.0.class, "ObjectValue");
        *self.0.reference.write().unwrap() =
            target.map(|t| Arc::downgrade(&t.0)).unwrap_or_default();
    }
    /// Set or remove the Vector3 HullSize attribute for the next source read.
    pub fn set_hull_size(&self, size: Option<spatial::Vector>) {
        *self.0.hull_size.write().unwrap() = size.map(|v| v.map(spatial::engine_number));
    }
}
impl Module {
    /// Supply native CFrame and Vector3 construction and PointToObjectSpace for the reference evaluator.
    pub fn set_model_native_point_to_local(
        &self,
        transform: impl Fn(spatial::Pose, spatial::Vector) -> std::result::Result<spatial::Vector, String>
            + 'static,
    ) {
        self.model_native_point_to_local
            .replace(Some(Box::new(transform)));
    }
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
            (Op::NativePointToLocal, [Spatial(Pose(frame)), Spatial(Vector(point))]) => {
                let exceeds_range = |n: &f64| n.abs() > f64::from(f32::MAX);
                if frame
                    .position
                    .iter()
                    .chain(frame.rotation.iter().flatten())
                    .any(exceeds_range)
                {
                    return Err(error("R0001", span, "CFrame exceeds native range"));
                }
                if point.iter().any(exceeds_range) {
                    return Err(error("R0001", span, "Vector3 exceeds native range"));
                }
                let host = self.model_native_point_to_local.borrow();
                let transform = host.as_ref().ok_or_else(|| {
                    error(
                        "E0301",
                        span,
                        "nativePointToLocal requires a native geometry host",
                    )
                })?;
                let local = transform(**frame, *point).map_err(|why| error("E0301", span, why))?;
                if !local.into_iter().all(f64::is_finite) {
                    return Err(error("R0001", span, "nonfinite spatial result"));
                }
                Ok(Spatial(Vector(local)))
            }
            (Op::Unit, [Spatial(Vector(v))]) => {
                Ok(self.option_value(ty, spatial::unit_vector(*v).map(|u| Spatial(Vector(u)))))
            }
            (Op::LookAt, [Spatial(Vector(pos)), Spatial(Vector(target))]) => {
                Ok(self.option_value(ty, spatial::look_at(*pos, *target).map(|p| Spatial(Pose(Arc::new(p))))))
            }
            (Op::Raycast, [Spatial(Vector(origin)), Spatial(Vector(direction)), Engine(_exclude)]) => {
                let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
                if !origin.iter().all(|v| v.is_finite()) || !length.is_finite() || length > 15000. {
                    return Err(error("E0301", span, "invalid raycast origin or direction"));
                }
                Ok(self.option_value(ty, None))
            }
            (Op::RaycastAll, [Spatial(Vector(origin)), Spatial(Vector(direction))]) => {
                let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
                if !origin.iter().all(|v| v.is_finite()) || !length.is_finite() || length > 15000. {
                    return Err(error("E0301", span, "invalid raycast origin or direction"));
                }
                Ok(self.option_value(ty, None))
            }
            (Op::PartsInBox, [Spatial(Pose(p)), Spatial(Vector(size))]) => {
                if size.iter().any(|v| !v.is_finite() || *v <= 0. || *v > 512.) || !p.finite() {
                    return Err(error("E0301", span, "invalid overlap box dimensions"));
                }
                Ok(Value::Array(Vec::new()))
            }
            (Op::PartsInRadius, [Spatial(Vector(center)), Value::Number(radius)]) => {
                if !center.iter().all(|v| v.is_finite()) || !radius.is_finite() || *radius <= 0. || *radius > 512. {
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
            (Op::HullSize, [Engine(root)]) => {
                let size = (*root.0.hull_size.read().unwrap())
                    .filter(|v| v.iter().all(|n| *n > 0. && *n <= 512.));
                Ok(self.option_value(ty, size.map(|v| Spatial(Vector(v)))))
            }
            (
                Op::FindModel | Op::FindFolder | Op::FindModelRef,
                [Engine(root), Value::Array(path)],
            ) => {
                let _edit = TREE_EDIT.lock().unwrap_or_else(|e| e.into_inner());
                let lookup = || {
                    if path.is_empty() {
                        return None;
                    }
                    let mut current = root.clone();
                    for component in path {
                        let Value::String(name) = component else {
                            return None;
                        };
                        if name.is_empty()
                            || !matches!(current.0.class.as_str(), "Folder" | "Model")
                        {
                            return None;
                        }
                        let next = {
                            let children = current.0.children.read().unwrap();
                            let mut matching = children
                                .iter()
                                .filter(|c| *c.0.name.read().unwrap() == *name);
                            let child = matching.next()?.clone();
                            if matching.next().is_some() {
                                return None;
                            }
                            child
                        };
                        current = next;
                    }
                    if op == Op::FindModelRef {
                        if current.0.class != "ObjectValue" {
                            return None;
                        }
                        let target = ModelInstance(current.0.reference.read().unwrap().upgrade()?);
                        if !target.valid(HandleClass::Model) {
                            return None;
                        }
                        let mut parent = target.0.parent.read().unwrap().upgrade();
                        while let Some(node) = parent {
                            if node.class == "Workspace" {
                                return Some(Engine(target));
                            }
                            parent = node.parent.read().unwrap().upgrade();
                        }
                        return None;
                    }
                    current
                        .valid(if op == Op::FindModel {
                            HandleClass::Model
                        } else {
                            HandleClass::Folder
                        })
                        .then_some(Engine(current))
                };
                Ok(self.option_value(ty, lookup()))
            }
            _ => Err(error("E0301", span, "invalid spatial arguments")),
        }
    }
}
