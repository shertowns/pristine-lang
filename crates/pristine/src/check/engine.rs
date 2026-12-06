use super::*;
use engine::Operation;
#[path = "engine/spatial.rs"]
mod spatial;
#[path = "engine/players.rs"]
mod players;
#[path = "engine/world.rs"]
mod world;
#[path = "engine/client.rs"]
mod client;

// Until the language supports general affine locals, an owned clone may only
// enter an exhaustive match whose successful arm immediately consumes it.
pub(super) fn check_clone_arms(arms: &[Arm], span: Span) -> Result<()> {
    for arm in arms.iter().filter(|arm| arm.variant.text == "Some") {
        let [owner] = arm.bindings.as_slice() else {
            return Err(error("E0231", span, "bind the clone owner"));
        };
        let consumes = matches!(arm.body.value.as_deref().map(|e| &e.kind),
            Some(ExprKind::Engine(Operation::Dispose | Operation::ParentTo, args))
            if matches!(args.first().map(|arg| &arg.kind), Some(ExprKind::Name(n)) if n.text == owner.text));
        if !consumes || !arm.body.statements.is_empty() {
            return Err(error(
                "E0231",
                span,
                "clone owner requires immediate disposal or parent_to with a local parent",
            ));
        }
    }
    Ok(())
}

impl Checker {
    pub(super) fn engine(
        &mut self,
        op: Operation,
        args: &mut [Expr],
        locals: &Locals,
        span: Span,
        consuming: bool,
    ) -> Result<Type> {
        use Operation::*;
        if let Spatial(op) = op { return self.spatial(op,args,locals,span); }
        if op == GameplaySeed {
            self.arguments(args, &[], locals, span)?;
            let effects = Effects::from([Effect::Io("entropy")]);
            self.charge(&EffectContract { invocation: effects.clone(), authority: effects, context: Context::NoYield }, locals, span)?;
            return Ok(Type::Int);
        }
        if op == LogCustomEvent {
            let row = bindings::lookup("AnalyticsService", "LogCustomEvent", "call")
                .map_err(|why| error("E0231", span, why))?;
            if self.realm != packages::Realm::Server || row.adapter.as_deref() != Some("analytics") {
                return Err(error("E0231", span, "analytics emission requires a server crate"));
            }
            self.arguments(args, &[Type::Engine(HandleClass::Player), Type::String, Type::Number], locals, span)?;
            self.charge(&row.contract().map_err(|why| error("E0231", span, why))?, locals, span)?;
            return Ok(Type::Unit);
        }
        if let Some(review) = op.player_binding() {
            return self.player_operation(op, review, args, locals, span);
        }
        if let Some(ty) = self.world_or_service(op, args, locals, span)? {
            return Ok(ty);
        }
        if let Some(ty) = self.client_op(op, args, locals, span)? {
            return Ok(ty);
        }
        self.acquires |= op == Clone;
        let (receiver, rest) = args
            .split_first_mut()
            .ok_or_else(|| error("E0205", span, "missing engine receiver"))?;
        let Type::Engine(class) = self.expr(receiver, locals, None)? else {
            return Err(error(
                "E0231",
                receiver.span,
                "expected a nominal engine handle",
            ));
        };
        if op == ParentTo {
            let [parent] = rest else {
                return Err(error(
                    "E0205",
                    span,
                    "parent_to requires an owner and parent",
                ));
            };
            if class != HandleClass::OwnedInstance {
                return Err(error("E0231", span, "parent_to requires an owned clone"));
            }
            if !matches!(&parent.kind, ExprKind::Name(n) if !locals.external_places.contains(&n.text))
                || !matches!(
                    self.expr(parent, locals, None)?,
                    Type::Engine(c) if c.is_ordinary()
                )
            {
                return Err(error(
                    "E0231",
                    parent.span,
                    "bind the ordinary parent handle to a local before cloning",
                ));
            }
            let row = bindings::lookup("Instance", "Parent", "write")
                .map_err(|why| error("E0231", span, why))?;
            row.check_ordinary(self.realm)
                .map_err(|why| error("E0231", span, why))?;
            self.charge(
                &row.contract().map_err(|why| error("E0231", span, why))?,
                locals,
                span,
            )?;
            return Ok(Type::Engine(HandleClass::Instance));
        }
        if op == Dispose {
            if class != HandleClass::OwnedInstance || !rest.is_empty() {
                return Err(error("E0231", span, "dispose requires one owned clone"));
            }
            // The immediately enclosing clone charges reads and writes.
            return Ok(Type::Bool);
        }
        if class == HandleClass::OwnedInstance {
            return Err(error("E0231", span, "consume the clone owner"));
        }
        if class == HandleClass::CameraSubject {
            return Err(error("E0231", span, "expected a reviewed CameraSubject operation"));
        }
        if class == HandleClass::Model {
            return Err(error(
                "E0231",
                span,
                "expected a reviewed character operation",
            ));
        }
        if class == HandleClass::Player {
            return Err(error("E0231", span, "expected a reviewed Player operation"));
        }
        if op == AsInstance {
            self.arguments(rest, &[], locals, span)?;
            return Ok(Type::Engine(HandleClass::Instance));
        }
        if op == Under {
            let (ancestor, tail) = rest
                .split_first_mut()
                .ok_or_else(|| error("E0205", span, "missing ancestor"))?;
            if !matches!(
                self.expr(ancestor, locals, None)?,
                Type::Engine(c) if c.is_ordinary()
            ) {
                return Err(error(
                    "E0231",
                    ancestor.span,
                    "expected an ordinary ancestor",
                ));
            }
            self.arguments(tail, &[], locals, span)?;
            let row = bindings::lookup(class.name(), "IsDescendantOf", "call")
                .map_err(|why| error("E0231", span, why))?;
            row.check_ordinary(self.realm)
                .map_err(|why| error("E0231", span, why))?;
            self.charge(
                &row.contract().map_err(|why| error("E0231", span, why))?,
                locals,
                span,
            )?;
            return Ok(Type::Bool);
        }
        let (member, access) = match op {
            WaitForChild => ("WaitForChild", "call"),
            Clone => ("Clone", "call"),
            _ => unreachable!(),
        };
        let row = bindings::lookup(class.name(), member, access)
            .map_err(|why| error("E0231", span, why))?;
        row.check_ordinary(self.realm)
            .map_err(|why| error("E0231", span, why))?;
        let signature = &row.overloads[0];
        let params = signature
            .arguments
            .iter()
            .map(|t| match t.as_str() {
                "string" => Ok(Type::String),
                "bool" => Ok(Type::Bool),
                "finite_positive_seconds" => Ok(Type::Number),
                _ => Err(error("E0231", span, "unsupported engine argument")),
            })
            .collect::<Result<Vec<_>>>()?;
        self.arguments(rest, &params, locals, span)?;
        self.charge(
            &row.contract().map_err(|why| error("E0231", span, why))?,
            locals,
            span,
        )?;
        if op == WaitForChild
            && literal_number(&rest[1]).is_some_and(|n| !n.is_finite() || n <= 0.0)
        {
            return Err(error(
                "E0231",
                rest[1].span,
                "timeout must be finite and positive",
            ));
        }
        match signature.returns.first().map(String::as_str) {
            None => Ok(Type::Unit),
            Some("string") => Ok(Type::String),
            Some("bool") => Ok(Type::Bool),
            Some("Option<Instance>") => Ok(Applied::intern(
                &mut self.applied,
                Applied::Option(Type::Engine(HandleClass::Instance)),
            )),
            Some("Option<OwnedInstance>") if consuming => Ok(Applied::intern(
                &mut self.applied,
                Applied::Option(Type::Engine(HandleClass::OwnedInstance)),
            )),
            Some("Option<OwnedInstance>") => Err(error(
                "E0231",
                span,
                "match the optional clone and dispose or parent its owner",
            )),
            _ => Err(error("E0231", span, "unsupported engine result")),
        }
    }
}
