use super::*;

impl Checker {
    pub(super) fn check_serve(
        &self,
        binding: &crate::serve::Binding,
        prefix: &str,
        caps: Option<&Effects>,
    ) -> Result<()> {
        use crate::serve::Backend;
        let span = binding.endpoint.span;
        if self.realm != packages::Realm::Server || !prefix.is_empty() || caps.is_none() {
            return Err(error(
                "E0251",
                span,
                "serve belongs in a server root package",
            ));
        }
        let mut effects = Effects::from([Effect::Io("remotes")]);
        let callback = |name: &Name, allowed: Effects, context: Context| -> Result<&Signature> {
            let f = self
                .functions
                .get(&name.text)
                .ok_or_else(|| error("E0251", name.span, "unknown serve callback"))?;
            if f.generic || f.native || f.acquires || f.symbol != name.text {
                return Err(error(
                    "E0251",
                    name.span,
                    "serve requires a concrete local source function",
                ));
            }
            f.effects
                .fits(&EffectContract {
                    invocation: allowed.clone(),
                    authority: allowed,
                    context,
                })
                .map_err(|why| error("E0251", name.span, why))?;
            Ok(f)
        };
        let (state, authorize, commit) = match &binding.backend {
            Backend::Atom {
                state,
                authorize,
                commit,
            } => (state, authorize, commit),
            Backend::Store { transition, .. } => {
                effects.extend([Effect::Io("datastore"), Effect::Yields]);
                check_capabilities(&effects, caps, span)?;
                let transform = callback(transition, Effects::new(), Context::NoYield)?;
                if transform.params.get(1) != Some(&binding.request) {
                    return Err(error(
                        "E0251",
                        transition.span,
                        "store transition requires this remote's request type",
                    ));
                }
                self.check_data(transform.result, span, true)?;
                return Ok(());
            }
        };
        effects.insert(Effect::Writes);
        check_capabilities(&effects, caps, span)?;
        let open = callback(state, Effects::from([Effect::Writes]), Context::Serial)?;
        let Some(Applied::Atom(snapshot)) = Applied::of(open.result, &self.applied) else {
            return Err(error(
                "E0251",
                state.span,
                "state initializer must return an atom",
            ));
        };
        if !open.params.is_empty() {
            return Err(error(
                "E0251",
                state.span,
                "state initializer takes no arguments",
            ));
        }
        let auth = callback(authorize, Effects::new(), Context::NoYield)?;
        let Some(Applied::Result(grant, deny)) = Applied::of(auth.result, &self.applied) else {
            return Err(error(
                "E0251",
                authorize.span,
                "authorize must return Result<Grant, Denial>",
            ));
        };
        if auth.params != [Type::Int, binding.request, snapshot]
            || auth.inout.contains(&true)
            || !matches!(grant, Type::Nominal(id) if id >= self.first_local_declaration)
        {
            return Err(error("E0251", authorize.span, "expected authorize(sender: int, request: Remote.Request, state: State) returning a server-local nominal grant"));
        }
        self.check_data(grant, span, true)?;
        for ty in [snapshot, deny] {
            self.check_data(ty, span, true)?;
            self.check_grant_scope(ty, span)?;
        }
        let apply = callback(commit, Effects::new(), Context::NoYield)?;
        if apply.params != [grant, snapshot]
            || apply.inout != [false, true]
            || apply.result != Type::Unit
        {
            return Err(error(
                "E0251",
                commit.span,
                "expected commit(grant: Grant, state: inout State)",
            ));
        }
        Ok(())
    }
}

/// Only the generated transaction holds these function references. Each callback
/// can work with its own grant type while its body is checked.
#[derive(Default)]
pub(super) struct GrantScope {
    callbacks: HashMap<String, Option<usize>>,
    grants: HashSet<usize>,
    active: Option<usize>,
    generated_grant: Option<usize>,
}

impl GrantScope {
    pub(super) fn from_module(module: &Module) -> Result<Self> {
        let mut scope = Self::default();
        for binding in &module.serves {
            let crate::serve::Backend::Atom {
                authorize, commit, ..
            } = &binding.backend
            else {
                continue;
            };
            let auth = module
                .functions
                .iter()
                .find(|f| f.name.text == authorize.text);
            let grant = auth.and_then(|f| match Applied::of(f.result, &module.applied) {
                Some(Applied::Result(Type::Nominal(id), _)) => Some(id),
                _ => None,
            });
            for name in [authorize, commit] {
                if module
                    .functions
                    .iter()
                    .any(|f| f.name.text == name.text && f.public)
                {
                    return Err(error("E0251", name.span, "serve callback must be private"));
                }
                if let Some(previous) = scope.callbacks.insert(name.text.clone(), grant) {
                    if previous != grant {
                        return Err(error(
                            "E0251",
                            name.span,
                            "serve callback cannot handle different grant types",
                        ));
                    }
                }
            }
            scope.grants.extend(grant);
        }
        Ok(scope)
    }

    pub(super) fn reserved(&self, name: &Name) -> bool {
        self.callbacks.contains_key(&name.text)
    }

    pub(super) fn enter(&mut self, name: &str) {
        self.active = self.callbacks.get(name).copied().flatten();
    }

    pub(super) fn enter_generated_body(&mut self) {
        if let Some(grant) = self.generated_grant {
            self.active = Some(grant);
        }
    }

    pub(super) fn leave(&mut self) {
        self.active = None;
    }
}

impl Checker {
    pub(super) fn check_grant_scope(&self, ty: Type, span: Span) -> Result<()> {
        if self.serve_scope.grants.is_empty() {
            return Ok(());
        }
        fn escapes(c: &Checker, ty: Type, seen: &mut Vec<Type>) -> bool {
            if seen.contains(&ty) {
                return false;
            }
            seen.push(ty);
            let mut visit = |child| escapes(c, child, seen);
            match ty {
                Type::Nominal(id) => {
                    if c.serve_scope.grants.contains(&id) && c.serve_scope.active != Some(id) {
                        return true;
                    }
                    match &c.declarations[&id].shape {
                        Shape::Record(fields) => fields.iter().any(|(_, t)| visit(*t)),
                        Shape::Enum(variants) => variants
                            .iter()
                            .flat_map(|(_, fields)| fields)
                            .any(|(_, t)| visit(*t)),
                    }
                }
                Type::Applied(id) => match &c.applied[id] {
                    Applied::Completion(t)
                    | Applied::Admission(t)
                    | Applied::Outcome(t)
                    | Applied::Endpoint(_, t, _)
                    | Applied::Deque(t)
                    | Applied::Atom(t)
                    | Applied::Set(t)
                    | Applied::Array(t)
                    | Applied::Option(t) => visit(*t),
                    Applied::Map(k, v) | Applied::Result(k, v) => visit(*k) || visit(*v),
                    Applied::Tuple(ts) => ts.iter().copied().any(visit),
                    Applied::Callable(f) => f.params.iter().copied().chain([f.result]).any(visit),
                },
                _ => false,
            }
        }
        if escapes(self, ty, &mut Vec::new()) {
            return Err(error(
                "E0251",
                span,
                "serve grant may only appear inside its private authorize and commit callbacks",
            ));
        }
        Ok(())
    }
}

impl Checker {
    /// Build the same private function that the linked receiver passes to transact.
    pub(super) fn serve_transition(
        &mut self,
        b: &crate::serve::Binding,
    ) -> Result<Option<Function>> {
        let Some(symbol) = b.transition() else {
            return Ok(None);
        };
        let crate::serve::Backend::Atom {
            authorize, commit, ..
        } = &b.backend
        else {
            unreachable!()
        };
        let auth = &self.functions[&authorize.text];
        let state = auth.params[2];
        let Some(Applied::Result(_, deny)) = Applied::of(auth.result, &self.applied) else {
            unreachable!()
        };
        let result = Applied::intern(&mut self.applied, Applied::Result(Type::Bool, deny));
        let span = b.endpoint.span;
        let name = |s: &str| Name {
            text: s.into(),
            span,
        };
        let expr = |kind| Expr {
            kind,
            span,
            ty: None,
        };
        let var = |s| expr(ExprKind::Name(name(s)));
        // Synthetic names cannot be shadowed by a source parameter or local.
        // Ordinary call checking resolves them back to the actual bound symbols.
        let mut alias = |callback: &Name, symbol: &str| {
            self.functions
                .insert(symbol.into(), self.functions[&callback.text].clone());
            Name {
                text: symbol.into(),
                span: callback.span,
            }
        };
        let auth_call = alias(authorize, "00_authorize");
        let commit_call = alias(commit, "00_commit");
        let decision = expr(ExprKind::Call(
            auth_call,
            vec![var("sender"), var("req"), var("state")],
        ));
        let draft = expr(ExprKind::Inout(Place {
            root: name("state"),
            fields: vec![],
        }));
        let body = Block {
            span,
            statements: vec![
                Statement::Let(name("grant"), None, expr(ExprKind::Try(Box::new(decision)))),
                Statement::Discard(expr(ExprKind::Call(commit_call, vec![var("grant"), draft]))),
            ],
            value: Some(Box::new(expr(ExprKind::Variant(
                name("Ok"),
                vec![expr(ExprKind::Bool(true))],
            )))),
        };
        let mut f = Function {
            references: Vec::new(),
            config: None,
            signature_end: span.end,
            native: false,
            native_wait: false,
            native_net: None, native_client: false,
            deinit: false,
            acquires: false,
            explicit_authority: false,
            bound: None,
            generic: false,
            dense: false,
            source: None,
            public: false,
            name: name(&symbol),
            params: vec![
                (name("state"), state),
                (name("sender"), Type::Int),
                (name("req"), b.request),
            ],
            inout: vec![true, false, false],
            result,
            requires: b.requires.clone(),
            ensures: b.ensures.clone(),
            propagates: false,
            guard_arguments: false,
            checked_entry: false,
            checked_return: false,
            snapshots: vec![],
            effects: EffectContract::default(),
            body,
        };
        self.authority.clear();
        self.acquires = false;
        self.dense = false;
        self.propagates = false;
        self.enclosing_result = None;
        self.serve_scope.generated_grant = self.serve_scope.callbacks[&authorize.text];
        self.check_function(&mut f)?;
        self.functions.remove("00_authorize");
        self.functions.remove("00_commit");
        self.serve_scope.generated_grant = None;
        self.serve_scope.leave();
        Ok(Some(f))
    }
}
