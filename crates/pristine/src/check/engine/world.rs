use super::*;

impl Checker {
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
        let model = Type::Engine(HandleClass::Model);
        let vec_ty = Type::Spatial(Kind::Vector);

        let opt = |applied: &mut Vec<Applied>, t| Applied::intern(applied, Applied::Option(t));
        let arr = |applied: &mut Vec<Applied>, t| Applied::intern(applied, Applied::Array(t));
        let result_of = |applied: &mut Vec<Applied>, ok| {
            Applied::intern(applied, Applied::Result(ok, Type::String))
        };

        let result = match op {
            Clock | ServerTime | Workspace | PlayerFromCharacter | EmitParticles | TakeDamage
            | MoveTo => {
                if op == PlayerFromCharacter {
                    self.require_server(span, "playerFromCharacter requires a server crate")?;
                }
                let (params, effects, ctx, ret): (&[Type], &[Effect], Context, Type) = match op {
                    Clock | ServerTime => (&[], &[Effect::Reads], Context::Frame, Type::Number),
                    Workspace => (&[], &[Effect::Reads], Context::NoYield, inst),
                    PlayerFromCharacter => (
                        &[model],
                        &[Effect::Reads],
                        Context::NoYield,
                        opt(&mut self.applied, player),
                    ),
                    EmitParticles => (
                        &[Type::Engine(HandleClass::ParticleEmitter), Type::Int],
                        &[Effect::Writes],
                        Context::NoYield,
                        Type::Unit,
                    ),
                    TakeDamage => (
                        &[Type::Engine(HandleClass::Humanoid), Type::Number],
                        &[Effect::Writes],
                        Context::NoYield,
                        Type::Unit,
                    ),
                    MoveTo => (
                        &[Type::Engine(HandleClass::Humanoid), vec_ty],
                        &[Effect::Writes],
                        Context::NoYield,
                        Type::Unit,
                    ),
                    _ => unreachable!(),
                };
                self.arguments(args, params, locals, span)?;
                self.charge_effects(effects, ctx, locals, span)?;
                ret
            }
            GetTagged
            | HttpGet
            | HttpPost
            | MessagingPublish
            | DatastoreGet
            | DatastoreGetFresh
            | DatastoreSet
            | DatastoreRemove
            | UserOwnsGamePass
            | PromptProductPurchase
            | PromptGamePassPurchase => {
                let (server_msg, class, member, params, ret): (
                    Option<&str>,
                    &str,
                    &str,
                    &[Type],
                    Type,
                ) = match op {
                    GetTagged => (
                        None,
                        "CollectionService",
                        "GetTagged",
                        &[Type::String],
                        arr(&mut self.applied, inst),
                    ),
                    HttpGet => (
                        Some("HTTP operations require a server crate"),
                        "HttpService",
                        "GetAsync",
                        &[Type::String],
                        result_of(&mut self.applied, Type::String),
                    ),
                    HttpPost => (
                        Some("HTTP operations require a server crate"),
                        "HttpService",
                        "PostAsync",
                        &[Type::String, Type::String, Type::String],
                        result_of(&mut self.applied, Type::String),
                    ),
                    MessagingPublish => (
                        Some("MessagingService operations require a server crate"),
                        "MessagingService",
                        "PublishAsync",
                        &[Type::String, Type::String],
                        result_of(&mut self.applied, Type::Unit),
                    ),
                    DatastoreGet | DatastoreGetFresh => {
                        let ok = opt(&mut self.applied, Type::String);
                        (
                            Some("DataStore operations require a server crate"),
                            "GlobalDataStore",
                            "GetAsync",
                            &[Type::String, Type::String],
                            result_of(&mut self.applied, ok),
                        )
                    }
                    DatastoreSet => (
                        Some("DataStore operations require a server crate"),
                        "GlobalDataStore",
                        "SetAsync",
                        &[Type::String, Type::String, Type::String],
                        result_of(&mut self.applied, Type::Unit),
                    ),
                    DatastoreRemove => (
                        Some("DataStore operations require a server crate"),
                        "GlobalDataStore",
                        "RemoveAsync",
                        &[Type::String, Type::String],
                        result_of(&mut self.applied, Type::Unit),
                    ),
                    UserOwnsGamePass => (
                        Some("Marketplace operations require a server crate"),
                        "MarketplaceService",
                        "UserOwnsGamePassAsync",
                        &[Type::Int, Type::Int],
                        result_of(&mut self.applied, Type::Bool),
                    ),
                    PromptProductPurchase | PromptGamePassPurchase => (
                        Some("Marketplace operations require a server crate"),
                        "MarketplaceService",
                        if op == PromptProductPurchase {
                            "PromptProductPurchase"
                        } else {
                            "PromptGamePassPurchase"
                        },
                        &[player, Type::Int],
                        Type::Unit,
                    ),
                    _ => unreachable!(),
                };
                if let Some(msg) = server_msg {
                    self.require_server(span, msg)?;
                }
                self.arguments(args, params, locals, span)?;
                self.charge_binding(class, member, "call", locals, span)?;
                ret
            }
            Lifetime | Alive | EndLifetime => {
                let [target] = args else {
                    return Err(error("E0205", span, "expected one lifetime or owner"));
                };
                if op == Lifetime {
                    self.acquires = true;
                    self.check_scope_owner(target, locals)?;
                    self.charge_effects(&[Effect::Writes], Context::NoYield, locals, span)?;
                    Type::Realm(RealmType::Lifetime)
                } else {
                    self.check_arg(target, Type::Realm(RealmType::Lifetime), locals)?;
                    if op == Alive {
                        self.charge_effects(&[Effect::Reads], Context::NoYield, locals, span)?;
                        Type::Bool
                    } else {
                        self.charge_effects(
                            &[Effect::Reads, Effect::Writes],
                            Context::NoYield,
                            locals,
                            span,
                        )?;
                        Type::Unit
                    }
                }
            }
            OnCleanup => {
                let [owner, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "onCleanup requires an owner and handler",
                    ));
                };
                self.check_scope_owner(owner, locals)?;
                self.acquires = true;
                // An already-ended owner runs this handler synchronously.
                self.charge_effects(
                    &[Effect::Reads, Effect::Writes],
                    Context::NoYield,
                    locals,
                    span,
                )?;
                let target = Callable {
                    params: vec![],
                    result: Type::Unit,
                    effects: EffectContract {
                        invocation: [Effect::Reads, Effect::Writes].into(),
                        authority: Effect::ALL.into_iter().collect(),
                        context: Context::NoYield,
                    },
                };
                let effects = self.handler(handler, &target, locals)?;
                self.authority.extend(effects);
                Type::Unit
            }
            CharacterAdded | CharacterRemoving | PresenceChanged => {
                self.require_server(span, "character and presence events require a server crate")?;
                let [owner, target, handler] = args else {
                    return Err(error("E0205", span, "expected scope, player, and handler"));
                };
                self.acquires = true;
                self.check_scope_owner(owner, locals)?;
                self.check_arg(target, player, locals)?;
                if op == PresenceChanged {
                    self.charge_binding("Player", "Presence", "read", locals, span)?;
                    self.charge_signal(
                        "Player",
                        "GetPropertyChangedSignal",
                        handler,
                        vec![],
                        locals,
                        span,
                    )?;
                } else {
                    let event = if op == CharacterAdded {
                        "CharacterAdded"
                    } else {
                        "CharacterRemoving"
                    };
                    self.charge_binding_event(
                        ("Player", event, "connect"),
                        handler,
                        vec![model],
                        locals,
                        span,
                    )?;
                }
                Type::Unit
            }
            OnDestroying | TagAdded | TagRemoved => {
                let [owner, target, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "expected scope, instance or tag, and handler",
                    ));
                };
                self.acquires = true;
                self.check_scope_owner(owner, locals)?;
                if op == OnDestroying {
                    self.check_any_instance(target, locals)?;
                    self.charge_binding_event(
                        ("Instance", "Destroying", "connect"),
                        handler,
                        vec![],
                        locals,
                        span,
                    )?;
                } else {
                    self.check_arg(target, Type::String, locals)?;
                    let method = if op == TagAdded {
                        "GetInstanceAddedSignal"
                    } else {
                        "GetInstanceRemovedSignal"
                    };
                    self.charge_signal(
                        "CollectionService",
                        method,
                        handler,
                        vec![inst],
                        locals,
                        span,
                    )?;
                }
                Type::Unit
            }
            InDataModel => {
                let [target] = args else {
                    return Err(error("E0205", span, "inDataModel requires one instance"));
                };
                self.check_any_instance(target, locals)?;
                self.charge_binding("Instance", "IsDescendantOf", "call", locals, span)?;
                Type::Bool
            }
            FindChild | FindChildPath => {
                let [parent, second] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        if op == FindChild {
                            "findChild requires parent and name"
                        } else {
                            "findChildPath requires parent and path"
                        },
                    ));
                };
                self.check_any_instance(parent, locals)?;
                let expected = if op == FindChild {
                    Type::String
                } else {
                    arr(&mut self.applied, Type::String)
                };
                self.check_arg(second, expected, locals)?;
                self.charge_binding("Instance", "FindFirstChild", "call", locals, span)?;
                opt(&mut self.applied, inst)
            }
            Parent | GetChildren => {
                let [target] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        format!("{} requires one handle", op.name()),
                    ));
                };
                self.check_any_instance(target, locals)?;
                self.charge_effects(&[Effect::Reads], Context::NoYield, locals, span)?;
                if op == Parent {
                    opt(&mut self.applied, inst)
                } else {
                    arr(&mut self.applied, inst)
                }
            }
            Narrow(target) => {
                let [handle] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "handle cast requires one instance handle",
                    ));
                };
                self.check_any_instance(handle, locals)?;
                self.charge_binding("Object", "ClassName", "read", locals, span)?;
                opt(&mut self.applied, Type::Engine(target))
            }
            Create => {
                let [class_arg, parent] = args else {
                    return Err(error("E0205", span, "create requires className and parent"));
                };
                self.check_arg(class_arg, Type::String, locals)?;
                self.check_any_instance(parent, locals)?;
                self.charge_binding("Instance", "Parent", "write", locals, span)?;
                opt(&mut self.applied, inst)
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
                self.charge_binding("Instance", "Destroy", "call", locals, span)?;
                Type::Unit
            }
            GetAttrString | GetAttrNumber | GetAttrBool | ClearAttr => {
                let [target, name] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        if op == ClearAttr {
                            "clearAttr requires handle and name"
                        } else {
                            "attribute read requires handle and name"
                        },
                    ));
                };
                self.check_any_instance(target, locals)?;
                self.check_arg(name, Type::String, locals)?;
                let member = if op == ClearAttr {
                    "SetAttribute"
                } else {
                    "GetAttribute"
                };
                self.charge_binding("Instance", member, "call", locals, span)?;
                match op {
                    GetAttrString => opt(&mut self.applied, Type::String),
                    GetAttrNumber => opt(&mut self.applied, Type::Number),
                    GetAttrBool => opt(&mut self.applied, Type::Bool),
                    ClearAttr => Type::Unit,
                    _ => unreachable!(),
                }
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
                self.check_arg(name, Type::String, locals)?;
                let expected = match op {
                    SetAttrString => Type::String,
                    SetAttrNumber => Type::Number,
                    SetAttrBool => Type::Bool,
                    _ => unreachable!(),
                };
                self.check_arg(value, expected, locals)?;
                self.charge_binding("Instance", "SetAttribute", "call", locals, span)?;
                Type::Unit
            }
            HasTag | AddTag | RemoveTag => {
                let [target, tag] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "tag operation requires handle and tag",
                    ));
                };
                self.check_any_instance(target, locals)?;
                self.check_arg(tag, Type::String, locals)?;
                let member = match op {
                    HasTag => "HasTag",
                    AddTag => "AddTag",
                    RemoveTag => "RemoveTag",
                    _ => unreachable!(),
                };
                self.charge_binding("CollectionService", member, "call", locals, span)?;
                if op == HasTag {
                    Type::Bool
                } else {
                    Type::Unit
                }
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
                self.check_arg(prop, Type::String, locals)?;
                let expected = match op {
                    TweenNumber => Type::Number,
                    TweenColor => Type::Spatial(Kind::Color),
                    TweenVector3 => vec_ty,
                    TweenCFrame => Type::Spatial(Kind::Pose),
                    TweenUDim2 => Type::Spatial(Kind::UDim2),
                    _ => unreachable!(),
                };
                if let ExprKind::String(prop_name) = &prop.kind {
                    let spec = if class == HandleClass::Instance {
                        bindings::properties::lookup(class.name(), prop_name)
                            .map(|s| {
                                self.lookup_roblox_property(class.name(), s.name, prop.span, true)
                            })
                            .transpose()?
                    } else {
                        Some(self.lookup_roblox_property(
                            class.name(),
                            prop_name,
                            prop.span,
                            true,
                        )?)
                    };
                    if let Some(spec) = spec {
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
                    }
                }
                self.check_arg(value, expected, locals)?;
                self.check_arg(duration, Type::Number, locals)?;
                self.check_arg(style, Type::Spatial(Kind::EasingStyle), locals)?;
                self.check_arg(dir, Type::Spatial(Kind::EasingDirection), locals)?;
                self.uses_roblox_enum = true;
                self.charge_binding("TweenService", "Create", "call", locals, span)?;
                Type::Unit
            }
            OnTouched => {
                let [owner, part, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "onTouched requires scope, part, and handler",
                    ));
                };
                self.acquires = true;
                self.check_scope_owner(owner, locals)?;
                self.check_handle_class(
                    part,
                    locals,
                    HandleClass::is_base_part,
                    "E0201",
                    "expected a BasePart, Part, or MeshPart handle",
                )?;
                self.charge_binding_event(
                    ("BasePart", "Touched", "connect"),
                    handler,
                    vec![inst],
                    locals,
                    span,
                )?;
                Type::Unit
            }
            OnPromptTriggered => {
                self.require_server(span, "onPromptTriggered requires a server crate")?;
                let [owner, prompt, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "onPromptTriggered requires scope, prompt, and handler",
                    ));
                };
                self.acquires = true;
                self.check_scope_owner(owner, locals)?;
                self.check_arg(prompt, Type::Engine(HandleClass::ProximityPrompt), locals)?;
                self.charge_binding_event(
                    ("ProximityPrompt", "Triggered", "connect"),
                    handler,
                    vec![player],
                    locals,
                    span,
                )?;
                Type::Unit
            }
            BindReceiptHandler | ProcessReceipt => {
                self.require_server(span, "receipt handlers require a server crate")?;
                let [owner, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "receipt registration requires scope and handler",
                    ));
                };
                self.acquires = true;
                self.check_scope_owner(owner, locals)?;
                let (member, access) = if op == BindReceiptHandler {
                    ("BindReceiptHandler", "call")
                } else {
                    ("ProcessReceipt", "install")
                };
                let bad_binding = |why| error("E0231", span, why);
                let row =
                    bindings::lookup("MarketplaceService", member, access).map_err(bad_binding)?;
                let mut contract = row.contract().map_err(bad_binding)?;
                // A receipt callback is serial and returns a decision. A signal
                // handler cannot yield and its return value is discarded.
                let target = Callable {
                    params: vec![Type::Int, Type::Int, Type::String, Type::Int],
                    result: Type::Bool,
                    effects: row
                        .callback
                        .as_ref()
                        .unwrap()
                        .contract()
                        .map_err(bad_binding)?,
                };
                contract.authority = contract.invocation.clone();
                contract
                    .authority
                    .extend(self.handler(handler, &target, locals)?);
                self.charge(&contract, locals, span)?;
                result_of(&mut self.applied, Type::Unit)
            }
            MessagingSubscribe => {
                self.require_server(span, "MessagingService operations require a server crate")?;
                let [owner, topic, handler] = args else {
                    return Err(error(
                        "E0205",
                        span,
                        "messagingSubscribe requires scope, topic, and handler",
                    ));
                };
                self.acquires = true;
                self.check_scope_owner(owner, locals)?;
                self.check_arg(topic, Type::String, locals)?;
                self.charge_binding_event(
                    ("MessagingService", "SubscribeAsync", "call"),
                    handler,
                    vec![Type::String],
                    locals,
                    span,
                )?;
                result_of(&mut self.applied, Type::Unit)
            }
            OrderedBest | OrderedTop => {
                self.require_server(span, "ordered DataStores require a server crate")?;
                self.charge_binding(
                    "DataStoreService",
                    "GetOrderedDataStore",
                    "call",
                    locals,
                    span,
                )?;
                let ok = if op == OrderedBest {
                    self.arguments(
                        args,
                        &[Type::String, Type::String, Type::Int, Type::Bool],
                        locals,
                        span,
                    )?;
                    self.charge_binding("OrderedDataStore", "UpdateAsync", "call", locals, span)?;
                    Type::Int
                } else {
                    self.arguments(args, &[Type::String, Type::Bool, Type::Int], locals, span)?;
                    self.charge_binding(
                        "OrderedDataStore",
                        "GetSortedAsync",
                        "call",
                        locals,
                        span,
                    )?;
                    self.charge_binding("DataStorePages", "GetCurrentPage", "call", locals, span)?;
                    let row = Applied::intern(
                        &mut self.applied,
                        Applied::Tuple(vec![Type::String, Type::Int]),
                    );
                    arr(&mut self.applied, row)
                };
                result_of(&mut self.applied, ok)
            }
            DatastoreUpdate | DatastoreUpdateUser => {
                self.require_server(span, "DataStore operations require a server crate")?;
                let (store, key, transform) = match args {
                    [store, key, transform] if op == DatastoreUpdate => (store, key, transform),
                    [store, key, user, transform] if op == DatastoreUpdateUser => {
                        self.check_arg(user, Type::Int, locals)?;
                        (store, key, transform)
                    }
                    _ => {
                        return Err(error(
                            "E0205",
                            span,
                            if op == DatastoreUpdate {
                                "datastoreUpdate requires store, key, and transform"
                            } else {
                                "datastoreUpdateUser requires store, key, user ID and transform"
                            },
                        ))
                    }
                };
                self.check_arg(store, Type::String, locals)?;
                self.check_arg(key, Type::String, locals)?;
                let opt_str = opt(&mut self.applied, Type::String);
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
                    if self.may_acquire(transform, locals) {
                        return Err(error("E0222",transform.span,"datastoreUpdate transform may acquire a resource or register a callback"));
                    }
                    transform.ty = Some(bound);
                }
                self.charge_binding("GlobalDataStore", "UpdateAsync", "call", locals, span)?;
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
                self.check_handle_class(
                    sound,
                    locals,
                    |c| matches!(c, HandleClass::Sound | HandleClass::AudioPlayer),
                    "E0201",
                    "expected a Sound or AudioPlayer handle",
                )?;
                self.charge_effects(&[Effect::Writes], Context::NoYield, locals, span)?;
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
                self.check_handle_class(
                    part,
                    locals,
                    HandleClass::is_base_part,
                    "E0201",
                    "expected a BasePart, Part, or MeshPart handle",
                )?;
                self.check_arg(impulse, vec_ty, locals)?;
                self.charge_effects(&[Effect::Writes], Context::NoYield, locals, span)?;
                Type::Unit
            }
            _ => return Ok(None),
        };
        Ok(Some(result))
    }
}
