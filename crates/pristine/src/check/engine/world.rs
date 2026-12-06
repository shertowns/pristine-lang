use super::*;

impl Checker {
    fn check_scope_owner(&mut self, owner: &mut Expr, locals: &Locals) -> Result<()> {
        let scope_name = match &owner.kind {
            ExprKind::Name(n) if locals.owner_types.get(&n.text) == Some(&OwnerKind::Scope) => {
                Some(n)
            }
            _ => None,
        };
        if let Some(n) = scope_name {
            locals.require_open(n)?;
            owner.ty = Some(Type::Owner(OwnerKind::Scope));
            Ok(())
        } else {
            matches_type(
                self.expr(owner, locals, None)?,
                Type::Realm(RealmType::AppScope),
                owner.span,
            )
        }
    }

    fn check_any_instance(&mut self, arg: &mut Expr, locals: &Locals) -> Result<HandleClass> {
        let ty = self.expr(arg, locals, None)?;
        match ty {
            Type::Engine(c) if c.is_instance_like() => Ok(c),
            _ => Err(error(
                "E0231",
                arg.span,
                "expected an Instance or typed Roblox handle",
            )),
        }
    }

    pub(super) fn world_or_service(
        &mut self,
        op: Operation,
        args: &mut [Expr],
        locals: &Locals,
        span: Span,
    ) -> Result<Option<Type>> {
        use crate::spatial::Kind;
        use Operation::*;
        let inst = Type::Engine(HandleClass::Instance);
        let player = Type::Engine(HandleClass::Player);
        let err_str = Type::String;

        let result_of = |applied: &mut Vec<Applied>, ok: Type| {
            Applied::intern(applied, Applied::Result(ok, err_str))
        };

        let result = match op {
            Clock | ServerTime => {
                self.arguments(args, &[], locals, span)?;
                let reads_frame = EffectContract {
                    invocation: [Effect::Reads].into(),
                    authority: [Effect::Reads].into(),
                    context: Context::Frame,
                };
                self.charge(&reads_frame, locals, span)?;
                Type::Number
            }
            PlayerFromCharacter => {
                if self.realm != packages::Realm::Server {
                    return Err(error(
                        "E0231",
                        span,
                        "playerFromCharacter requires a server crate",
                    ));
                }
                self.arguments(args, &[Type::Engine(HandleClass::Model)], locals, span)?;
                let reads = EffectContract {
                    invocation: [Effect::Reads].into(),
                    authority: [Effect::Reads].into(),
                    context: Context::NoYield,
                };
                self.charge(&reads, locals, span)?;
                Applied::intern(&mut self.applied, Applied::Option(player))
            }
            CharacterAdded => {
                if self.realm != packages::Realm::Server {
                    return Err(error(
                        "E0231",
                        span,
                        "characterAdded requires a server crate",
                    ));
                }
                let [owner, target_player, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "characterAdded requires scope, player, and handler",
                    ));
                };
                self.acquires = true;
                self.check_scope_owner(owner, locals)?;
                matches_type(
                    self.expr(target_player, locals, Some(player))?,
                    player,
                    target_player.span,
                )?;
                let target = Callable {
                    params: vec![Type::Engine(HandleClass::Model)],
                    result: Type::Unit,
                    effects: Self::event_callback_contract(Context::NoYield),
                };
                let mut contract = EffectContract {
                    invocation: [Effect::Writes].into(),
                    authority: [Effect::Writes].into(),
                    context: Context::NoYield,
                };
                contract
                    .authority
                    .extend(self.handler(handler, &target, locals)?);
                self.charge(&contract, locals, span)?;
                Type::Unit
            }
            Workspace => {
                self.arguments(args, &[], locals, span)?;
                let reads = EffectContract {
                    invocation: [Effect::Reads].into(),
                    authority: [Effect::Reads].into(),
                    context: Context::NoYield,
                };
                self.charge(&reads, locals, span)?;
                inst
            }
            FindChild => {
                let [parent, name] = args else {
                    return Err(error("E0205", span, "findChild requires parent and name"));
                };
                self.check_any_instance(parent, locals)?;
                matches_type(
                    self.expr(name, locals, Some(Type::String))?,
                    Type::String,
                    name.span,
                )?;
                let row = bindings::lookup("Instance", "FindFirstChild", "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                Applied::intern(&mut self.applied, Applied::Option(inst))
            }
            FindChildPath => {
                let [parent, path] = args else {
                    return Err(error("E0205", span, "findChildPath requires parent and path"));
                };
                self.check_any_instance(parent, locals)?;
                let str_arr = Applied::intern(&mut self.applied, Applied::Array(Type::String));
                matches_type(self.expr(path, locals, Some(str_arr))?, str_arr, path.span)?;
                let row = bindings::lookup("Instance", "FindFirstChild", "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                Applied::intern(&mut self.applied, Applied::Option(inst))
            }
            Parent => {
                let [target] = args else {
                    return Err(error("E0205", span, "parent requires one handle"));
                };
                self.check_any_instance(target, locals)?;
                let reads = EffectContract {
                    invocation: [Effect::Reads].into(),
                    authority: [Effect::Reads].into(),
                    context: Context::NoYield,
                };
                self.charge(&reads, locals, span)?;
                Applied::intern(&mut self.applied, Applied::Option(inst))
            }
            GetChildren => {
                let [target] = args else {
                    return Err(error("E0205", span, "getChildren requires one handle"));
                };
                self.check_any_instance(target, locals)?;
                let reads = EffectContract {
                    invocation: [Effect::Reads].into(),
                    authority: [Effect::Reads].into(),
                    context: Context::NoYield,
                };
                self.charge(&reads, locals, span)?;
                Applied::intern(&mut self.applied, Applied::Array(inst))
            }
            Narrow(target) => {
                let [handle] = args else {
                    return Err(error("E0205", span, "handle cast requires one instance handle"));
                };
                self.check_any_instance(handle, locals)?;
                let row = bindings::lookup("Object", "ClassName", "read")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                Applied::intern(&mut self.applied, Applied::Option(Type::Engine(target)))
            }
            Create => {
                let [class_arg, parent] = args else {
                    return Err(error("E0205", span, "create requires className and parent"));
                };
                matches_type(
                    self.expr(class_arg, locals, Some(Type::String))?,
                    Type::String,
                    class_arg.span,
                )?;
                self.check_any_instance(parent, locals)?;
                let row = bindings::lookup("Instance", "Parent", "write")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                Applied::intern(&mut self.applied, Applied::Option(inst))
            }
            Destroy => {
                let [target] = args else {
                    return Err(error("E0205", span, "destroy requires one Instance"));
                };
                let class = self.check_any_instance(target, locals)?;
                if class == HandleClass::Model {
                    return Err(error(
                        "E0231",
                        target.span,
                        "destroy requires an ordinary Instance handle",
                    ));
                }
                let row = bindings::lookup("Instance", "Destroy", "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                Type::Unit
            }
            GetAttrString | GetAttrNumber | GetAttrBool => {
                let [target, name] = args else {
                    return Err(error("E0205", span, "attribute read requires handle and name"));
                };
                self.check_any_instance(target, locals)?;
                matches_type(
                    self.expr(name, locals, Some(Type::String))?,
                    Type::String,
                    name.span,
                )?;
                let row = bindings::lookup("Instance", "GetAttribute", "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                let inner = match op {
                    GetAttrString => Type::String,
                    GetAttrNumber => Type::Number,
                    GetAttrBool => Type::Bool,
                    _ => unreachable!(),
                };
                Applied::intern(&mut self.applied, Applied::Option(inner))
            }
            SetAttrString | SetAttrNumber | SetAttrBool => {
                let [target, name, value] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "attribute write requires handle, name, and value",
                    ));
                };
                self.check_any_instance(target, locals)?;
                matches_type(
                    self.expr(name, locals, Some(Type::String))?,
                    Type::String,
                    name.span,
                )?;
                let expected = match op {
                    SetAttrString => Type::String,
                    SetAttrNumber => Type::Number,
                    SetAttrBool => Type::Bool,
                    _ => unreachable!(),
                };
                matches_type(self.expr(value, locals, Some(expected))?, expected, value.span)?;
                let row = bindings::lookup("Instance", "SetAttribute", "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                Type::Unit
            }
            ClearAttr => {
                let [target, name] = args else {
                    return Err(error("E0205", span, "clearAttr requires handle and name"));
                };
                self.check_any_instance(target, locals)?;
                matches_type(
                    self.expr(name, locals, Some(Type::String))?,
                    Type::String,
                    name.span,
                )?;
                let row = bindings::lookup("Instance", "SetAttribute", "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                Type::Unit
            }
            HasTag | AddTag | RemoveTag => {
                let [target, tag] = args else {
                    return Err(error("E0205", span, "tag operation requires handle and tag"));
                };
                self.check_any_instance(target, locals)?;
                matches_type(
                    self.expr(tag, locals, Some(Type::String))?,
                    Type::String,
                    tag.span,
                )?;
                let member = match op {
                    HasTag => "HasTag",
                    AddTag => "AddTag",
                    RemoveTag => "RemoveTag",
                    _ => unreachable!(),
                };
                let row = bindings::lookup("CollectionService", member, "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                if op == HasTag { Type::Bool } else { Type::Unit }
            }
            GetTagged => {
                self.arguments(args, &[Type::String], locals, span)?;
                let row = bindings::lookup("CollectionService", "GetTagged", "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                Applied::intern(&mut self.applied, Applied::Array(inst))
            }
            TweenNumber | TweenColor | TweenVector3 | TweenCFrame | TweenUDim2 => {
                let [target, prop, value, duration, style, dir] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "tween requires handle, property, target, duration, EasingStyle, and EasingDirection",
                    ));
                };
                let class = self.check_any_instance(target, locals)?;
                matches_type(
                    self.expr(prop, locals, Some(Type::String))?,
                    Type::String,
                    prop.span,
                )?;
                let expected = match op {
                    TweenNumber => Type::Number,
                    TweenColor => Type::Spatial(Kind::Color),
                    TweenVector3 => Type::Spatial(Kind::Vector),
                    TweenCFrame => Type::Spatial(Kind::Pose),
                    TweenUDim2 => Type::Spatial(Kind::UDim2),
                    _ => unreachable!(),
                };
                if let ExprKind::String(prop_name) = &prop.kind {
                    if let Some(spec) = bindings::properties::lookup(class.name(), prop_name) {
                        if !spec.writable {
                            return Err(error(
                                "E0231",
                                prop.span,
                                format!("Roblox property '{}.{}' is read-only", class.name(), prop_name),
                            ));
                        }
                        if spec.ty.to_type() != expected {
                            return Err(error(
                                "E0201",
                                value.span,
                                format!(
                                    "tween target type does not match '{}.{}'",
                                    class.name(),
                                    prop_name
                                ),
                            ));
                        }
                    } else if class != HandleClass::Instance {
                        let hint = bindings::properties::class_properties(class.name()).and_then(|props| {
                            suggest(prop_name, props.iter().filter(|p| p.writable).map(|p| p.name))
                        });
                        return Err(error(
                            "E0204",
                            prop.span,
                            with_hint(
                                format!("unknown Roblox property '{}' on {}", prop_name, class.name()),
                                hint,
                            ),
                        ));
                    }
                }
                matches_type(self.expr(value, locals, Some(expected))?, expected, value.span)?;
                matches_type(
                    self.expr(duration, locals, Some(Type::Number))?,
                    Type::Number,
                    duration.span,
                )?;
                matches_type(
                    self.expr(style, locals, Some(Type::Spatial(Kind::EasingStyle)))?,
                    Type::Spatial(Kind::EasingStyle),
                    style.span,
                )?;
                matches_type(
                    self.expr(dir, locals, Some(Type::Spatial(Kind::EasingDirection)))?,
                    Type::Spatial(Kind::EasingDirection),
                    dir.span,
                )?;
                self.uses_roblox_enum = true;
                let row = bindings::lookup("TweenService", "Create", "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                Type::Unit
            }
            OnTouched => {
                let [owner, part, handler] = args else {
                    return Err(error("E0205", span, "onTouched requires scope, part, and handler"));
                };
                self.acquires = true;
                self.check_scope_owner(owner, locals)?;
                match self.expr(part, locals, None)? {
                    Type::Engine(c) if c.is_base_part() => {}
                    _ => {
                        return Err(error(
                            "E0201",
                            part.span,
                            "expected a BasePart, Part, or MeshPart handle",
                        ));
                    }
                }
                let row = bindings::lookup("BasePart", "Touched", "connect")
                    .map_err(|why| error("E0231", span, why))?;
                let mut contract = row.contract().map_err(|why| error("E0231", span, why))?;
                let ctx = row
                    .callback
                    .as_ref()
                    .unwrap()
                    .contract()
                    .map_err(|why| error("E0231", span, why))?
                    .context;
                let target = Callable {
                    params: vec![inst],
                    result: Type::Unit,
                    effects: Self::event_callback_contract(ctx),
                };
                contract.authority = contract.invocation.clone();
                contract.authority.extend(self.handler(handler, &target, locals)?);
                self.charge(&contract, locals, span)?;
                Type::Unit
            }
            OnPromptTriggered => {
                if self.realm != packages::Realm::Server {
                    return Err(error(
                        "E0231",
                        span,
                        "onPromptTriggered requires a server crate",
                    ));
                }
                let [owner, prompt, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "onPromptTriggered requires scope, prompt, and handler",
                    ));
                };
                self.acquires = true;
                self.check_scope_owner(owner, locals)?;
                let prompt_ty = Type::Engine(HandleClass::ProximityPrompt);
                matches_type(self.expr(prompt, locals, Some(prompt_ty))?, prompt_ty, prompt.span)?;
                let row = bindings::lookup("ProximityPrompt", "Triggered", "connect")
                    .map_err(|why| error("E0231", span, why))?;
                let mut contract = row.contract().map_err(|why| error("E0231", span, why))?;
                let ctx = row
                    .callback
                    .as_ref()
                    .unwrap()
                    .contract()
                    .map_err(|why| error("E0231", span, why))?
                    .context;
                let target = Callable {
                    params: vec![player],
                    result: Type::Unit,
                    effects: Self::event_callback_contract(ctx),
                };
                contract.authority = contract.invocation.clone();
                contract.authority.extend(self.handler(handler, &target, locals)?);
                self.charge(&contract, locals, span)?;
                Type::Unit
            }
            HttpGet | HttpPost => {
                if self.realm != packages::Realm::Server {
                    return Err(error("E0231", span, "HTTP operations require a server crate"));
                }
                let (member, params): (&str, &[Type]) = if op == HttpGet {
                    ("GetAsync", &[Type::String])
                } else {
                    ("PostAsync", &[Type::String, Type::String, Type::String])
                };
                self.arguments(args, params, locals, span)?;
                let row = bindings::lookup("HttpService", member, "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                result_of(&mut self.applied, Type::String)
            }
            MessagingPublish => {
                if self.realm != packages::Realm::Server {
                    return Err(error(
                        "E0231",
                        span,
                        "MessagingService operations require a server crate",
                    ));
                }
                self.arguments(args, &[Type::String, Type::String], locals, span)?;
                let row = bindings::lookup("MessagingService", "PublishAsync", "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                result_of(&mut self.applied, Type::Unit)
            }
            MessagingSubscribe => {
                if self.realm != packages::Realm::Server {
                    return Err(error(
                        "E0231",
                        span,
                        "MessagingService operations require a server crate",
                    ));
                }
                let [owner, topic, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "messagingSubscribe requires scope, topic, and handler",
                    ));
                };
                self.acquires = true;
                self.check_scope_owner(owner, locals)?;
                matches_type(
                    self.expr(topic, locals, Some(Type::String))?,
                    Type::String,
                    topic.span,
                )?;
                let row = bindings::lookup("MessagingService", "SubscribeAsync", "call")
                    .map_err(|why| error("E0231", span, why))?;
                let mut contract = row.contract().map_err(|why| error("E0231", span, why))?;
                let ctx = row
                    .callback
                    .as_ref()
                    .unwrap()
                    .contract()
                    .map_err(|why| error("E0231", span, why))?
                    .context;
                let target = Callable {
                    params: vec![Type::String],
                    result: Type::Unit,
                    effects: Self::event_callback_contract(ctx),
                };
                contract.authority = contract.invocation.clone();
                contract.authority.extend(self.handler(handler, &target, locals)?);
                self.charge(&contract, locals, span)?;
                result_of(&mut self.applied, Type::Unit)
            }
            DatastoreGet | DatastoreSet | DatastoreRemove => {
                if self.realm != packages::Realm::Server {
                    return Err(error(
                        "E0231",
                        span,
                        "DataStore operations require a server crate",
                    ));
                }
                let (member, params, ok_ty): (&str, &[Type], Type) = match op {
                    DatastoreGet => (
                        "GetAsync",
                        &[Type::String, Type::String],
                        Applied::intern(&mut self.applied, Applied::Option(Type::String)),
                    ),
                    DatastoreSet => (
                        "SetAsync",
                        &[Type::String, Type::String, Type::String],
                        Type::Unit,
                    ),
                    DatastoreRemove => ("RemoveAsync", &[Type::String, Type::String], Type::Unit),
                    _ => unreachable!(),
                };
                self.arguments(args, params, locals, span)?;
                let row = bindings::lookup("GlobalDataStore", member, "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                result_of(&mut self.applied, ok_ty)
            }
            DatastoreUpdate => {
                if self.realm != packages::Realm::Server {
                    return Err(error(
                        "E0231",
                        span,
                        "DataStore operations require a server crate",
                    ));
                }
                let [store, key, transform] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "datastoreUpdate requires store, key, and transform",
                    ));
                };
                matches_type(
                    self.expr(store, locals, Some(Type::String))?,
                    Type::String,
                    store.span,
                )?;
                matches_type(
                    self.expr(key, locals, Some(Type::String))?,
                    Type::String,
                    key.span,
                )?;
                let opt_str = Applied::intern(&mut self.applied, Applied::Option(Type::String));
                let pure_contract = EffectContract {
                    invocation: Effects::new(),
                    authority: Effects::new(),
                    context: Context::NoYield,
                };
                if let ExprKind::Transform(param, body) = &mut transform.kind {
                    let ret = self.transform_body(
                        param,
                        body,
                        opt_str,
                        Some(opt_str),
                        locals,
                        pure_contract,
                    )?;
                    matches_type(ret, opt_str, body.span)?;
                } else {
                    let target = Callable {
                        params: vec![opt_str],
                        result: opt_str,
                        effects: pure_contract,
                    };
                    let actual = self.expr(transform, locals, None)?;
                    let (bound, callable) = self.callable_type(actual).ok_or_else(|| {
                        error(
                            "E0224",
                            transform.span,
                            "datastoreUpdate requires a pure fn(Option<string>) -> Option<string> transform",
                        )
                    })?;
                    callable.fits(&target, transform.span)?;
                    transform.ty = Some(bound);
                }
                let row = bindings::lookup("GlobalDataStore", "UpdateAsync", "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                result_of(&mut self.applied, opt_str)
            }
            PlaySound | StopSound => {
                let [sound] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        format!("{} requires a Sound or AudioPlayer handle", op.name()),
                    ));
                };
                match self.expr(sound, locals, None)? {
                    Type::Engine(HandleClass::Sound | HandleClass::AudioPlayer) => {}
                    _ => {
                        return Err(error(
                            "E0201",
                            sound.span,
                            "expected a Sound or AudioPlayer handle",
                        ));
                    }
                }
                let writes = EffectContract {
                    invocation: [Effect::Writes].into(),
                    authority: [Effect::Writes].into(),
                    context: Context::NoYield,
                };
                self.charge(&writes, locals, span)?;
                Type::Unit
            }
            EmitParticles => {
                let [emitter, count] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "emitParticles requires a ParticleEmitter and count",
                    ));
                };
                let emitter_ty = Type::Engine(HandleClass::ParticleEmitter);
                matches_type(
                    self.expr(emitter, locals, Some(emitter_ty))?,
                    emitter_ty,
                    emitter.span,
                )?;
                matches_type(
                    self.expr(count, locals, Some(Type::Int))?,
                    Type::Int,
                    count.span,
                )?;
                let writes = EffectContract {
                    invocation: [Effect::Writes].into(),
                    authority: [Effect::Writes].into(),
                    context: Context::NoYield,
                };
                self.charge(&writes, locals, span)?;
                Type::Unit
            }
            TakeDamage => {
                let [hum, amount] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "takeDamage requires a Humanoid and amount",
                    ));
                };
                let hum_ty = Type::Engine(HandleClass::Humanoid);
                matches_type(self.expr(hum, locals, Some(hum_ty))?, hum_ty, hum.span)?;
                matches_type(
                    self.expr(amount, locals, Some(Type::Number))?,
                    Type::Number,
                    amount.span,
                )?;
                let writes = EffectContract {
                    invocation: [Effect::Writes].into(),
                    authority: [Effect::Writes].into(),
                    context: Context::NoYield,
                };
                self.charge(&writes, locals, span)?;
                Type::Unit
            }
            MoveTo => {
                let [hum, target] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "moveTo requires a Humanoid and Vector3 target",
                    ));
                };
                let hum_ty = Type::Engine(HandleClass::Humanoid);
                let vec_ty = Type::Spatial(Kind::Vector);
                matches_type(self.expr(hum, locals, Some(hum_ty))?, hum_ty, hum.span)?;
                matches_type(
                    self.expr(target, locals, Some(vec_ty))?,
                    vec_ty,
                    target.span,
                )?;
                let writes = EffectContract {
                    invocation: [Effect::Writes].into(),
                    authority: [Effect::Writes].into(),
                    context: Context::NoYield,
                };
                self.charge(&writes, locals, span)?;
                Type::Unit
            }
            ApplyImpulse => {
                let [part, impulse] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "applyImpulse requires a BasePart and Vector3 impulse",
                    ));
                };
                match self.expr(part, locals, None)? {
                    Type::Engine(c) if c.is_base_part() => {}
                    _ => {
                        return Err(error(
                            "E0201",
                            part.span,
                            "expected a BasePart, Part, or MeshPart handle",
                        ));
                    }
                }
                let vec_ty = Type::Spatial(Kind::Vector);
                matches_type(
                    self.expr(impulse, locals, Some(vec_ty))?,
                    vec_ty,
                    impulse.span,
                )?;
                let writes = EffectContract {
                    invocation: [Effect::Writes].into(),
                    authority: [Effect::Writes].into(),
                    context: Context::NoYield,
                };
                self.charge(&writes, locals, span)?;
                Type::Unit
            }
            UserOwnsGamePass => {
                if self.realm != packages::Realm::Server {
                    return Err(error(
                        "E0231",
                        span,
                        "Marketplace operations require a server crate",
                    ));
                }
                self.arguments(args, &[Type::Int, Type::Int], locals, span)?;
                let row = bindings::lookup("MarketplaceService", "UserOwnsGamePassAsync", "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                result_of(&mut self.applied, Type::Bool)
            }
            PromptProductPurchase | PromptGamePassPurchase => {
                if self.realm != packages::Realm::Server {
                    return Err(error(
                        "E0231",
                        span,
                        "Marketplace operations require a server crate",
                    ));
                }
                self.arguments(args, &[player, Type::Int], locals, span)?;
                let member = if op == PromptProductPurchase {
                    "PromptProductPurchase"
                } else {
                    "PromptGamePassPurchase"
                };
                let row = bindings::lookup("MarketplaceService", member, "call")
                    .map_err(|why| error("E0231", span, why))?;
                self.charge(
                    &row.contract().map_err(|why| error("E0231", span, why))?,
                    locals,
                    span,
                )?;
                Type::Unit
            }
            _ => return Ok(None),
        };
        Ok(Some(result))
    }
}
