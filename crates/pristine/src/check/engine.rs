use super::*;
use engine::Operation;
#[path = "engine/spatial.rs"]
mod spatial;
#[path = "engine/players.rs"]
mod players;
#[path = "engine/world.rs"]
mod world;

// Facts in sibling scopes have separate guards. A possible write in a nested
// scope invalidates earlier guards in enclosing scopes as well.
#[derive(Clone, Default)]
pub(super) struct InstanceFacts {
    guards: HashMap<String, usize>,
    versions: std::rc::Rc<std::cell::RefCell<HashMap<String, usize>>>,
    relations: HashMap<(Operation, String, String), (usize, usize, usize)>,
    epoch: std::rc::Rc<std::cell::Cell<usize>>,
    external: HashSet<String>,
}

impl InstanceFacts {
    pub(super) fn external_place(&mut self, n: &Name) {
        self.external.insert(n.text.clone());
    }

    fn version(&self, n: &Name) -> usize {
        self.versions
            .borrow()
            .get(&n.text)
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn record(&mut self, condition: &Expr) {
        let ExprKind::Engine(op, args) = &condition.kind else {
            return;
        };
        match (op, args.as_slice()) {
            (Operation::Under | Operation::CurrentCharacter, [a, b]) => {
                if let (ExprKind::Name(a), ExprKind::Name(b)) = (&a.kind, &b.kind) {
                    if !self.external.contains(&a.text) && !self.external.contains(&b.text) {
                        self.relations.insert(
                            (*op, a.text.clone(), b.text.clone()),
                            (self.version(a), self.version(b), self.epoch.get()),
                        );
                    }
                }
            }
            (
                Operation::IsAudioPlayer,
                [Expr {
                    kind: ExprKind::Name(n),
                    ..
                }],
            )
                // An incoming inout getter can observe a different host value on each read.
                if !self.external.contains(&n.text) =>
            {
                self.guards.insert(n.text.clone(), self.version(n));
            }
            _ => {}
        }
    }

    fn operands(args: &[Expr]) -> Option<(&Name, &Name)> {
        let [a, b, ..] = args else { return None };
        match (&a.kind, &b.kind) {
            (ExprKind::Name(a), ExprKind::Name(b)) => Some((a, b)),
            _ => None,
        }
    }

    fn require(&self, op: Operation, args: &[Expr], span: Span) -> Result<()> {
        if let Some((a, b)) = Self::operands(args) {
            let key = (op, a.text.clone(), b.text.clone());
            if self.relations.get(&key)
                == Some(&(self.version(a), self.version(b), self.epoch.get()))
            {
                return Ok(());
            }
        }
        Err(error(
            "E0231",
            span,
            format!(
                "requires a fresh Engine.{} guard on these locals",
                op.name()
            ),
        ))
    }

    pub(super) fn forget_guards(&mut self) {
        self.guards.clear();
        self.relations.clear();
    }

    pub(super) fn enter_loop(&mut self, places: &HashMap<String, usize>) {
        // A later iteration may follow a write or a rebinding in this body.
        self.relations.clear();
        self.guards.retain(|name, _| !places.contains_key(name));
    }

    pub(super) fn after_call(&self, effects: &Effects) {
        if effects
            .iter()
            .any(|e| matches!(e, Effect::Writes | Effect::Yields | Effect::Awaits))
        {
            self.world_changed();
        }
    }

    pub(super) fn world_changed(&self) {
        self.epoch.set(self.epoch.get() + 1);
    }

    pub(super) fn invalidate(&self, n: &Name) {
        *self
            .versions
            .borrow_mut()
            .entry(n.text.clone())
            .or_default() += 1;
    }

    pub(in crate::check) fn proves_audio(&self, expr: &Expr) -> bool {
        matches!(&expr.kind, ExprKind::Name(n) if self.guards.get(&n.text) == Some(&self.version(n)))
    }
}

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
            if !matches!(&parent.kind, ExprKind::Name(n) if !locals.instance_facts.external.contains(&n.text))
                || !matches!(
                    self.expr(parent, locals, None)?,
                    Type::Engine(
                        HandleClass::Instance | HandleClass::Folder | HandleClass::AudioPlayer
                    )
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
        if matches!(op, Under | RenameUnder) {
            let (ancestor, tail) = rest
                .split_first_mut()
                .ok_or_else(|| error("E0205", span, "missing ancestor"))?;
            if !matches!(
                self.expr(ancestor, locals, None)?,
                Type::Engine(
                    HandleClass::Instance | HandleClass::Folder | HandleClass::AudioPlayer
                )
            ) {
                return Err(error(
                    "E0231",
                    ancestor.span,
                    "expected an ordinary ancestor",
                ));
            }
            let (member, access, params, result) = if op == Under {
                ("IsDescendantOf", "call", &[][..], Type::Bool)
            } else {
                ("Name", "write", &[Type::String][..], Type::Unit)
            };
            self.arguments(tail, params, locals, span)?;
            if op == RenameUnder {
                locals.instance_facts.require(Under, args, span)?;
            }
            let row = bindings::lookup(class.name(), member, access)
                .map_err(|why| error("E0231", span, why))?;
            row.check_ordinary(self.realm)
                .map_err(|why| error("E0231", span, why))?;
            self.charge(
                &row.contract().map_err(|why| error("E0231", span, why))?,
                locals,
                span,
            )?;
            return Ok(result);
        }
        if op == AsInstance {
            self.arguments(rest, &[], locals, span)?;
            return Ok(Type::Engine(HandleClass::Instance));
        }
        let (member, access) = match op {
            WaitForChild => ("WaitForChild", "call"),
            Clone => ("Clone", "call"),
            Name => ("Name", "read"),
            SetName => ("Name", "write"),
            ClassName | IsAudioPlayer => ("ClassName", "read"),
            SetClassName => ("ClassName", "write"),
            IsPlaying => ("IsPlaying", "read"),
            SetIsPlaying => ("IsPlaying", "write"),
            _ => unreachable!(),
        };
        let class = if matches!(op, IsPlaying | SetIsPlaying)
            && locals.instance_facts.proves_audio(receiver)
        {
            HandleClass::AudioPlayer
        } else {
            class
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
        if op == IsAudioPlayer {
            return Ok(Type::Bool);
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
