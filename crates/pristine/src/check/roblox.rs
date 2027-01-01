//! Type-check native Roblox calls against the selected Studio dump. Raw native
//! objects are distinct from the restricted handles used by Engine.*.
use super::*;
use bindings::api::{Access as Mode, Kind, Member, TypeRef};
use bindings::native::{NativeType, Op as NativeOp, Slot, PHYSICAL_ARITIES, PHYSICAL_FIELDS};
use bindings::signature::{service_realm, studio_access, Callback};
use packages::Realm;

fn native(name: &str, span: Span) -> Result<NativeType> {
    NativeType::named(name)
        .ok_or_else(|| error("E0231", span, format!("unknown Roblox type '{name}'")))
}

fn class_name(arg: &Expr) -> Result<NativeType> {
    let ExprKind::String(name) = &arg.kind else {
        return Err(error(
            "E0231",
            arg.span,
            "Roblox class name must be a string literal",
        ));
    };
    NativeType::named(name)
        .filter(|t| t.class().is_some())
        .ok_or_else(|| error("E0231", arg.span, format!("unknown Roblox class '{name}'")))
}

fn wrong_realm(current: Realm, required: Option<Realm>, receiver: &str) -> Option<&'static str> {
    let required = required?;
    if current == required || (current == Realm::Plugin && studio_access(receiver)) {
        return None;
    }
    Some(match required {
        Realm::Server => "operation requires a server crate",
        Realm::Client => "operation requires a client crate",
        Realm::Plugin => "operation requires a plugin crate",
        Realm::Shared => return None,
    })
}

fn check_service(ty: NativeType, realm: Realm, span: Span) -> Result<()> {
    if ty.name() == "SharedTableRegistry" {
        return Err(error(
            "E0231",
            span,
            "use Parallel workers for isolated parallel execution",
        ));
    }
    if let Some(reason) = wrong_realm(realm, service_realm(ty.name()), ty.name()) {
        return Err(error(
            "E0231",
            span,
            format!("Roblox.{}: {reason}", ty.name()),
        ));
    }
    Ok(())
}

// A custom dump may omit, restrict or shadow these methods. Scoped cleanup
// must never silently call an inaccessible or suspending destructor.
fn scoped_method(ty: NativeType, method: &str, span: Span) -> Result<()> {
    let api = bindings::api::embedded();
    let allowed = api.supports_instance_method(ty.name(), method)
        && (method != "Destroy" || api.supports_instance_method(ty.name(), "GetDescendants"));
    if !allowed {
        return Err(error(
            "E0231",
            span,
            format!("scoped instance requires an accessible synchronous Instance.{method}"),
        ));
    }
    Ok(())
}

fn expected(receiver: NativeType, member: &Name, reason: &str) -> Diagnostic {
    error(
        "E0231",
        member.span,
        format!("Roblox.{}.{}: {reason}", receiver.name(), member.text),
    )
}

impl Checker {
    fn native_type(&mut self, ty: &TypeRef, nullable: bool, span: Span) -> Result<Type> {
        use bindings::signature::Form;
        let inner = match ty.form() {
            Form::Builtin(ty) => ty,
            Form::Instances => Applied::intern(
                &mut self.applied,
                Applied::Array(Type::Roblox(native("Instance", span)?)),
            ),
            Form::Enum(name) => {
                Type::Spatial(spatial::Kind::enum_family(name).ok_or_else(|| {
                    error(
                        "E0231",
                        span,
                        format!("unknown enum family {name} in Roblox API dump"),
                    )
                })?)
            }
            Form::Native(name) => Type::Roblox(native(name, span)?),
        };
        if nullable || ty.optional() {
            Ok(Applied::intern(&mut self.applied, Applied::Option(inner)))
        } else {
            Ok(inner)
        }
    }

    fn native_returns(&mut self, m: &Member, span: Span) -> Result<Type> {
        match m.returns.as_slice() {
            [] => Ok(Type::Unit),
            [ty] => self.native_type(ty, ty.category == "Class", span),
            many => {
                let slots = many
                    .iter()
                    .map(|t| self.native_type(t, t.category == "Class", span))
                    .collect::<Result<_>>()?;
                Ok(Applied::intern(&mut self.applied, Applied::Tuple(slots)))
            }
        }
    }

    // Check a known service before a subtype conversion or dynamic packing
    // erases its class. Optional parameters accept Some(subclass) as well.
    fn native_value_type(&self, ty: Type, span: Span) -> Result<Type> {
        let value = match Applied::of(ty, &self.applied) {
            Some(Applied::Option(inner)) => inner,
            _ => ty,
        };
        if let Type::Roblox(class) = value {
            check_service(class, self.realm, span)?;
        }
        Ok(value)
    }

    fn native_arg(
        &mut self,
        arg: &mut Expr,
        spec: &TypeRef,
        nullable: bool,
        locals: &Locals,
    ) -> Result<()> {
        if spec.variadic() || spec.name.trim_end_matches('?') == "Variant" {
            return self.native_dynamic(arg, locals);
        }
        let mut ty = self.native_type(spec, false, arg.span)?;
        let optional = if let Some(Applied::Option(inner)) = Applied::of(ty, &self.applied) {
            ty = inner;
            true
        } else {
            nullable
        };
        let option = if optional {
            Some(Applied::intern(&mut self.applied, Applied::Option(ty)))
        } else {
            None
        };
        let hint = match &arg.kind {
            // Infer the actual subtype inside Some(part) before checking it
            // against an optional Instance parameter.
            ExprKind::Variant(n, _) if n.text == "Some" && spec.category == "Class" => None,
            ExprKind::Variant(..) => option,
            _ => Some(ty),
        };
        let actual = self.expr(arg, locals, hint)?;
        self.native_value_type(actual, arg.span)?;
        if Some(actual) == option
            || matches!((actual, ty), (Type::Roblox(a), Type::Roblox(b)) if a.is_a(b))
        {
            return Ok(());
        }
        if let (Some(_), Some(Applied::Option(Type::Roblox(a))), Type::Roblox(b)) =
            (option, Applied::of(actual, &self.applied), ty)
        {
            if a.is_a(b) {
                return Ok(());
            }
        }
        matches_type(actual, ty, arg.span)
    }

    fn native_dynamic(&mut self, arg: &mut Expr, locals: &Locals) -> Result<()> {
        let hint = if matches!(&arg.kind, ExprKind::Variant(n, _) if n.text == "None") {
            let variant = Type::Roblox(native("Variant", arg.span)?);
            Some(Applied::intern(&mut self.applied, Applied::Option(variant)))
        } else {
            None
        };
        let ty = self.expr(arg, locals, hint)?;
        match self.native_value_type(ty, arg.span)? {
            Type::Bool | Type::Int | Type::Number | Type::String | Type::Bytes | Type::Roblox(_) => Ok(()),
            Type::Spatial(kind) if kind != spatial::Kind::Hit => Ok(()),
            _ => Err(error("E0231",arg.span,"expected a native Roblox value, scalar or spatial value. Use Roblox.array or Roblox.dictionary for collections")),
        }
    }

    fn native_handler(
        &mut self,
        handler: &mut Expr,
        params: Vec<Type>,
        result: Type,
        context: Context,
        locals: &Locals,
    ) -> Result<Effects> {
        let effects = match context {
            Context::Frame => Callback::Step.contract(),
            Context::Serial => Callback::Receipt.contract(),
            Context::NoYield => Self::event_callback_contract(context),
        };
        let target = Callable {
            params,
            result,
            effects,
        };
        self.native_callback(handler, &target, locals, false)
    }

    fn native_callback(
        &mut self,
        handler: &mut Expr,
        target: &Callable,
        locals: &Locals,
        retryable: bool,
    ) -> Result<Effects> {
        if matches!(handler.kind, ExprKind::Closure(..)) {
            let ExprKind::Closure(params, body) = take_expr(handler).kind else {
                unreachable!()
            };
            handler.kind = ExprKind::EventHandler(params, body);
        }
        self.checked_handler(handler, target, locals, retryable)
    }

    fn checked_native_argument(
        &mut self,
        arg: &mut Expr,
        policy: Callback,
        locals: &Locals,
    ) -> Result<Effects> {
        let span = arg.span;
        let (param, result, op) = match policy {
            Callback::Transform => {
                // A direct packed callback can be checked again against the
                // transform contract. An erased Roblox.Function cannot.
                if let ExprKind::Method(base, method, args) = &mut arg.kind {
                    if matches!(&base.kind, ExprKind::Name(n) if n.text == "Roblox" && !locals.types.contains_key("Roblox"))
                        && method.text == "callback"
                        && args.len() == 1
                    {
                        *arg = args.pop().unwrap();
                    }
                }
                let tuple = Type::Roblox(native("Tuple", span)?);
                (tuple, tuple, NativeOp::Function)
            }
            Callback::Step => (Type::Number, Type::Unit, NativeOp::TypedFunction),
            Callback::Receipt => {
                let decision = spatial::Kind::enum_family("ReceiptDecision")
                    .ok_or_else(|| error("E0231", span, "missing Enum.ReceiptDecision"))?;
                (
                    Type::Roblox(native("Dictionary", span)?),
                    Type::Spatial(decision),
                    NativeOp::TypedFunction,
                )
            }
        };
        let target = Callable {
            params: vec![param],
            result,
            effects: policy.contract(),
        };
        let effects = self.native_callback(arg, &target, locals, policy == Callback::Transform)?;
        let handler = take_expr(arg);
        arg.kind = ExprKind::Engine(engine::Operation::Native(op), vec![handler]);
        arg.ty = Some(Type::Roblox(native("Function", span)?));
        Ok(effects)
    }

    fn native_charge(
        &mut self,
        context: Context,
        effects: Effects,
        mut authority: Effects,
        locals: &Locals,
        span: Span,
    ) -> Result<()> {
        authority.extend(&effects);
        self.charge(
            &EffectContract {
                context,
                invocation: effects,
                authority,
            },
            locals,
            span,
        )
    }

    pub(super) fn roblox_static(
        &mut self,
        method: &Name,
        args: &mut Vec<Expr>,
        locals: &Locals,
    ) -> Result<(NativeOp, Type)> {
        self.uses_native = true;
        let span = method.span;
        let mut effects = Effects::from([Effect::Io("roblox")]);
        let mut authority = Effects::new();
        let result = match (method.text.as_str(), args.as_mut_slice()) {
            ("game", []) => {
                effects.insert(Effect::Reads);
                (NativeOp::Game, Type::Roblox(native("DataModel", span)?))
            }
            ("physicalProperties", args) => {
                let ty = NativeType::physical_properties().ok_or_else(|| {
                    error(
                        "E0231",
                        span,
                        "Roblox API dump has no PhysicalProperties datatype",
                    )
                })?;
                match args.len() {
                    1 => {
                        let material = spatial::Kind::enum_family("Material").ok_or_else(|| {
                            error("E0231", span, "Roblox API dump has no Enum.Material")
                        })?;
                        self.arguments(args, &[Type::Spatial(material)], locals, span)?;
                    }
                    n if PHYSICAL_ARITIES.contains(&n) => {
                        self.arguments(
                            args,
                            &[Type::Number; PHYSICAL_FIELDS.len()][..n],
                            locals,
                            span,
                        )?;
                    }
                    _ => {
                        return Err(error(
                            "E0205",
                            span,
                            "Roblox.physicalProperties expects Enum.Material or 3, 5 or 6 numbers",
                        ))
                    }
                }
                (NativeOp::PhysicalProperties, Type::Roblox(ty))
            }
            ("callback", [handler]) => {
                // Function parameters in Studio's dump have no declared
                // signature. Preserve nils and arity in both directions.
                let tuple = Type::Roblox(native("Tuple", span)?);
                authority =
                    self.native_handler(handler, vec![tuple], tuple, Context::NoYield, locals)?;
                (NativeOp::Function, Type::Roblox(native("Function", span)?))
            }
            (op @ ("read" | "write" | "call" | "connect" | "install"), [base, key, ..]) => {
                let Type::Roblox(receiver) = self.expr(base, locals, None)? else {
                    return Err(error(
                        "E0231",
                        base.span,
                        "expected a native Roblox receiver",
                    ));
                };
                let ExprKind::String(text) = &key.kind else {
                    return Err(error(
                        "E0231",
                        key.span,
                        "Roblox member name must be a string literal",
                    ));
                };
                let name = Name {
                    text: text.clone(),
                    span: key.span,
                };
                let mode = match op {
                    "read" => Mode::Read,
                    "write" => Mode::Write,
                    "call" => Mode::Call,
                    "connect" => Mode::Connect,
                    "install" => Mode::Install,
                    _ => unreachable!(),
                };
                // Discard the literal. The emitted operation carries the checked
                // slot, even for names that are not source identifiers.
                args.remove(1);
                if Some(receiver) == NativeType::physical_properties() {
                    return self.physical_field(receiver, &name, mode, &args[1..], locals);
                }
                let slot = Slot::lookup(receiver, &name.text)
                    .ok_or_else(|| expected(receiver, &name, "unknown Roblox member"))?;
                return self.native_access(receiver, &name, slot, mode, &mut args[1..], locals);
            }
            ("newIn", [owner, class]) => {
                let ty = class_name(class)?;
                check_service(ty, self.realm, class.span)?;
                if !ty.class().unwrap().creatable() {
                    return Err(error(
                        "E0231",
                        class.span,
                        format!("{} cannot be constructed with Instance.new", ty.name()),
                    ));
                }
                scoped_method(ty, "Destroy", class.span)?;
                self.check_scope_owner(owner, locals)?;
                self.acquires = true;
                effects.extend([Effect::Reads, Effect::Writes]);
                args.pop();
                (NativeOp::NewIn(ty), Type::Roblox(ty))
            }
            ("cloneIn", [owner, source]) => {
                self.check_scope_owner(owner, locals)?;
                let Type::Roblox(ty) = self.expr(source, locals, None)? else {
                    return Err(error(
                        "E0231",
                        source.span,
                        "Roblox.cloneIn expects a native instance",
                    ));
                };
                check_service(ty, self.realm, source.span)?;
                scoped_method(ty, "Clone", source.span)?;
                scoped_method(ty, "Destroy", source.span)?;
                self.acquires = true;
                effects.extend([Effect::Reads, Effect::Writes]);
                let instance = Type::Roblox(native("Instance", span)?);
                (
                    NativeOp::CloneIn,
                    Applied::intern(&mut self.applied, Applied::Option(instance)),
                )
            }
            (op @ ("getService" | "new"), [arg]) => {
                let ty = class_name(arg)?;
                let class = ty.class().unwrap();
                args.clear();
                if op == "getService" {
                    if !class.service() {
                        return Err(error(
                            "E0231",
                            span,
                            format!("{} is not a Roblox service", ty.name()),
                        ));
                    }
                    check_service(ty, self.realm, span)?;
                    effects.insert(Effect::Reads);
                    (NativeOp::GetService(ty), Type::Roblox(ty))
                } else {
                    check_service(ty, self.realm, span)?;
                    if !class.creatable() {
                        return Err(error(
                            "E0231",
                            span,
                            format!("{} cannot be constructed with Instance.new", ty.name()),
                        ));
                    }
                    effects.insert(Effect::Writes);
                    (NativeOp::New(ty), Type::Roblox(ty))
                }
            }
            ("cast", [value, name]) => {
                let ty = class_name(name)?;
                check_service(ty, self.realm, name.span)?;
                let actual = self.expr(value, locals, None)?;
                self.native_value_type(actual, value.span)?;
                if !matches!(actual,Type::Roblox(c) if c.class().is_some() || c.name()=="Variant") {
                    return Err(error(
                        "E0231",
                        value.span,
                        "Roblox.cast expects a native instance or Variant",
                    ));
                }
                args.pop();
                (
                    NativeOp::Cast(ty),
                    Applied::intern(&mut self.applied, Applied::Option(Type::Roblox(ty))),
                )
            }
            ("fromHandle", [value]) => {
                let Type::Engine(class) = self.expr(value, locals, None)? else {
                    return Err(error(
                        "E0231",
                        value.span,
                        "Roblox.fromHandle expects a borrowed Engine handle",
                    ));
                };
                if matches!(
                    class,
                    HandleClass::OwnedInstance | HandleClass::CameraSubject
                ) {
                    return Err(error(
                        "E0231",
                        value.span,
                        "expected a borrowed instance handle",
                    ));
                }
                (
                    NativeOp::FromHandle,
                    Type::Roblox(native(class.name(), span)?),
                )
            }
            (kind @ ("array" | "tuple" | "dictionary" | "value"), values) => {
                let name = match kind {
                    "array" => "Array",
                    "tuple" => "Tuple",
                    "dictionary" => "Dictionary",
                    _ => "Variant",
                };
                if (kind == "dictionary" && values.len() % 2 != 0)
                    || (kind == "value" && values.len() != 1)
                {
                    return Err(error("E0205",span,"Roblox.dictionary expects key/value pairs and Roblox.value expects a single value"));
                }
                for (i, v) in values.iter_mut().enumerate() {
                    if kind == "dictionary" && i % 2 == 0 {
                        let found = self.expr(v, locals, Some(Type::String))?;
                        matches_type(found, Type::String, v.span)?;
                    } else {
                        self.native_dynamic(v, locals)?;
                    }
                }
                let ty = native(name, span)?;
                (NativeOp::Pack(ty), Type::Roblox(ty))
            }
            (
                kind @ ("asInt" | "asBool" | "asString" | "asNumber" | "asArray" | "asDictionary"),
                [v],
            ) => {
                self.arguments(
                    std::slice::from_mut(v),
                    &[Type::Roblox(native("Variant", span)?)],
                    locals,
                    span,
                )?;
                let ty = match kind {
                    "asInt" => Type::Int,
                    "asBool" => Type::Bool,
                    "asString" => Type::String,
                    "asArray" => Type::Roblox(native("Array", span)?),
                    "asDictionary" => Type::Roblox(native("Dictionary", span)?),
                    _ => Type::Number,
                };
                (
                    NativeOp::Unbox,
                    Applied::intern(&mut self.applied, Applied::Option(ty)),
                )
            }
            _ => {
                return Err(error(
                    "E0231",
                    span,
                    format!(
                        "unknown Roblox operation or wrong argument count for Roblox.{}",
                        method.text
                    ),
                ))
            }
        };
        // Packing and unpacking local data is pure. Its arguments have
        // already been checked, including any calls used to produce them.
        if !matches!(result.0, NativeOp::Unbox | NativeOp::Pack(_)) {
            let context = match result.0 {
                NativeOp::Cast(_) | NativeOp::FromHandle | NativeOp::PhysicalProperties => {
                    Context::Frame
                }
                _ => Context::NoYield,
            };
            self.native_charge(context, effects, authority, locals, span)?;
        }
        Ok(result)
    }

    pub(super) fn roblox_member(
        &mut self,
        receiver: NativeType,
        name: &Name,
        args: Option<&mut Vec<Expr>>,
        locals: &Locals,
    ) -> Result<(NativeOp, Type)> {
        self.uses_native = true;
        let is_call = args.is_some();
        let args = args.map(Vec::as_mut_slice).unwrap_or_default();
        if !is_call && Some(receiver) == NativeType::physical_properties() {
            return self.physical_field(receiver, name, Mode::Read, args, locals);
        }
        if matches!(receiver.name(), "Array" | "Tuple" | "Map" | "Dictionary") && is_call {
            return self.native_collection(receiver, name, args, locals);
        }
        if matches!(receiver.name(), "RBXScriptSignal" | "RBXScriptConnection") {
            let mut effects = Effects::from([Effect::Io("roblox")]);
            let mut authority = Effects::new();
            let result = match (receiver.name(), name.text.as_str(), is_call, args) {
                ("RBXScriptSignal", "Connect", true, [handler]) => {
                    let tuple = Type::Roblox(native("Tuple", name.span)?);
                    authority = self.native_handler(
                        handler,
                        vec![tuple],
                        Type::Unit,
                        Context::NoYield,
                        locals,
                    )?;
                    effects.insert(Effect::Writes);
                    self.acquires = true;
                    (NativeOp::SignalConnect, Type::Owner(OwnerKind::Connection))
                }
                ("RBXScriptSignal", "Wait", true, []) => {
                    effects.extend([Effect::Reads, Effect::Yields]);
                    (
                        NativeOp::SignalWait,
                        Type::Roblox(native("Tuple", name.span)?),
                    )
                }
                ("RBXScriptConnection", "Connected", false, []) => {
                    effects.insert(Effect::Reads);
                    (NativeOp::Connected, Type::Bool)
                }
                ("RBXScriptConnection", "Disconnect", true, []) => {
                    effects.insert(Effect::Writes);
                    (NativeOp::Disconnect, Type::Unit)
                }
                _ => {
                    return Err(expected(
                        receiver,
                        name,
                        "invalid Roblox signal operation or argument count",
                    ))
                }
            };
            let context = if effects.contains(&Effect::Yields) {
                Context::Serial
            } else {
                Context::NoYield
            };
            self.native_charge(context, effects, authority, locals, name.span)?;
            return Ok(result);
        }
        let (slot, mode) = if let Some(slot) = Slot::lookup(receiver, &name.text) {
            (slot, if is_call { Mode::Call } else { Mode::Read })
        } else if let Some(slot) = name
            .text
            .strip_prefix("set")
            .and_then(|s| Slot::lookup(receiver, s))
            .filter(|_| is_call)
        {
            (
                slot,
                if slot.member().kind == Kind::Callback {
                    Mode::Install
                } else {
                    Mode::Write
                },
            )
        } else if let Some(slot) = name
            .text
            .strip_prefix("on")
            .and_then(|s| Slot::lookup(receiver, s))
            .filter(|_| is_call)
        {
            (slot, Mode::Connect)
        } else {
            return Err(expected(receiver, name, "unknown Roblox member"));
        };
        self.native_access(receiver, name, slot, mode, args, locals)
    }

    fn physical_field(
        &mut self,
        receiver: NativeType,
        name: &Name,
        mode: Mode,
        args: &[Expr],
        locals: &Locals,
    ) -> Result<(NativeOp, Type)> {
        let field = PHYSICAL_FIELDS
            .into_iter()
            .find(|field| *field == name.text)
            .ok_or_else(|| expected(receiver, name, "unknown Roblox member"))?;
        if mode != Mode::Read {
            return Err(expected(receiver, name, "ReadOnly property"));
        }
        if !args.is_empty() {
            return Err(expected(
                receiver,
                name,
                "property getter expects no arguments",
            ));
        }
        self.native_charge(
            Context::Frame,
            Effects::from([Effect::Reads, Effect::Io("roblox")]),
            Effects::new(),
            locals,
            name.span,
        )?;
        Ok((NativeOp::PhysicalField(field), Type::Number))
    }

    fn native_access(
        &mut self,
        receiver: NativeType,
        name: &Name,
        slot: Slot,
        mode: Mode,
        args: &mut [Expr],
        locals: &Locals,
    ) -> Result<(NativeOp, Type)> {
        let span = name.span;
        let m = slot.member();
        let restriction = if self.realm == packages::Realm::Plugin {
            m.plugin_restriction(mode)
        } else {
            m.restriction(mode)
        };
        if let Some(reason) = restriction {
            return Err(expected(receiver, name, reason));
        }
        check_service(receiver, self.realm, span)?;
        let (effects, realm) = m.requirements(receiver.name(), slot.owner(), mode);
        if let Some(why) = wrong_realm(self.realm, realm, receiver.name()) {
            return Err(expected(receiver, name, why));
        }
        if let Some(reason) = m.native_restriction(receiver.name(), slot.owner(), mode) {
            return Err(expected(receiver, name, reason));
        }
        if let Some(reason) =
            bindings::api::embedded().adapter_restriction(receiver.name(), slot.owner(), m, mode)
        {
            return Err(expected(receiver, name, reason));
        }
        if m.takes_service_literal(slot.owner(), mode) {
            if let Some(arg) = args.first() {
                let service = class_name(arg)?;
                if !service.class().unwrap().service() {
                    return Err(expected(receiver, name, "expected a service class name"));
                }
                check_service(service, self.realm, arg.span)?;
            }
        }
        let mut handler_authority = Effects::new();
        let ty = match mode {
            Mode::Read => {
                if !args.is_empty() {
                    return Err(expected(
                        receiver,
                        name,
                        "property getter expects no arguments",
                    ));
                }
                self.native_type(m.value_type.as_ref().unwrap(), m.nullable_property(), span)?
            }
            Mode::Write => {
                let [value] = args else {
                    return Err(expected(
                        receiver,
                        name,
                        "property setter expects one argument",
                    ));
                };
                let spec = m.value_type.as_ref().unwrap();
                self.native_arg(value, spec, m.nullable_property(), locals)?;
                Type::Unit
            }
            Mode::Call => {
                let min = m.required_args(slot.owner());
                if args.len() < min || (!m.variadic() && args.len() > m.parameters.len()) {
                    let max = if m.variadic() {
                        "many".to_string()
                    } else {
                        m.parameters.len().to_string()
                    };
                    return Err(expected(
                        receiver,
                        name,
                        &format!("expected {}..{} arguments, got {}", min, max, args.len()),
                    ));
                }
                for (i, arg) in args.iter_mut().enumerate() {
                    let p = &m.parameters[i.min(m.parameters.len() - 1)];
                    if let Some(policy) = m.callback_slot(slot.owner(), i) {
                        handler_authority
                            .extend(self.checked_native_argument(arg, policy, locals)?);
                    } else {
                        self.native_arg(arg, &p.ty, m.nullable_parameter(slot.owner(), p), locals)?;
                    }
                }
                if m.returns_connection() || m.render_binding(slot.owner()) {
                    self.acquires = true;
                    Type::Owner(OwnerKind::Connection)
                } else {
                    self.native_returns(m, span)?
                }
            }
            Mode::Connect | Mode::Install => {
                let [handler] = args else {
                    return Err(expected(receiver, name, "expected one callback"));
                };
                // Use the ordinary affine Connection contract for both event
                // subscriptions and removable callback registrations.
                let params = m
                    .parameters
                    .iter()
                    .map(|p| self.native_type(&p.ty, m.nullable_parameter(slot.owner(), p), span))
                    .collect::<Result<_>>()?;
                let result = self.native_returns(m, span)?;
                handler_authority = self.native_handler(
                    handler,
                    params,
                    result,
                    m.callback_context(slot.owner()),
                    locals,
                )?;
                self.acquires = true;
                Type::Owner(OwnerKind::Connection)
            }
        };
        let context = m.native_context(slot.owner(), mode, &effects);
        self.native_charge(context, effects, handler_authority, locals, span)?;
        Ok((NativeOp::Access(slot, mode), ty))
    }

    fn native_collection(
        &mut self,
        receiver: NativeType,
        name: &Name,
        args: &mut [Expr],
        locals: &Locals,
    ) -> Result<(NativeOp, Type)> {
        let span = name.span;
        let indexed = matches!(receiver.name(), "Array" | "Tuple");
        let result = match name.text.as_str() {
            "len" if indexed && args.is_empty() => (NativeOp::Len, Type::Int),
            "get" => {
                let key = if indexed { Type::Int } else { Type::String };
                self.arguments(args, &[key], locals, span)?;
                (NativeOp::Get, Type::Roblox(native("Variant", span)?))
            }
            _ => return Err(expected(receiver, name, "unknown native collection method")),
        };
        Ok(result)
    }
}
