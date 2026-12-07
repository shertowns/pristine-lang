use super::*;

impl Parser<'_> {
    fn contract_string(&mut self, what: &str) -> Result<String> {
        let t = self.peek();
        if !t.s.starts_with('"') {
            return Err(self.expected(what));
        }
        self.at += 1;
        Ok(strings::literal(t.s, 0)?.0)
    }

    pub(super) fn content_declaration(&mut self, public: bool, keyword: &str, name: Name) -> Result<Function> {
        self.expect(":")?;
        let mut effects = EffectContract::default();
        let (result, kind, span) = match keyword {
            "scene" => {
                let t = self.name()?;
                let class = match HandleClass::named(&t.text) {
                    Some(c) if c.is_concrete_ordinary() => c,
                    _ => return Err(error(
                        "E0260",
                        t.span,
                        "scene needs a concrete reviewed ordinary class (e.g. Folder, Part, Sound, AudioPlayer)",
                    )),
                };
                self.expect("=")?;
                let span = self.peek().span;
                let path = self.contract_string("quoted service/child path")?;
                let path: Vec<_> = path.split('/').map(str::to_owned).collect();
                if path.len() < 2 || path.iter().any(|p| p.is_empty()) {
                    return Err(error(
                        "E0260",
                        span,
                        "expected Service/Child path without empty components",
                    ));
                }
                self.has_engine = true;
                effects.authority.insert(Effect::Reads);
                effects.invocation.insert(Effect::Reads);
                let result =
                    Applied::intern(&mut self.applied, Applied::Option(Type::Engine(class)));
                (
                    result,
                    ExprKind::Scene(crate::contracts::Scene {
                        path,
                        class,
                        result,
                    }),
                    span,
                )
            }
            "asset" => {
                self.has_asset_types = true;
                let kind = AssetKind::named(self.peek().s)
                    .ok_or_else(|| self.expected("ImageAsset, SoundAsset or MeshAsset"))?;
                self.at += 1;
                self.expect("=")?;
                let span = self.peek().span;
                let key = self.contract_string("quoted asset manifest name")?;
                (
                    Type::Asset(kind),
                    ExprKind::Asset(kind, key, String::new()),
                    span,
                )
            }
            _ => unreachable!(),
        };
        self.expect(";")?;
        Ok(Function {
            references: Vec::new(),
            deinit: false,
            acquires: false,
            explicit_authority: true,
            bounds: Vec::new(),
            type_params: 0,
            dense: 0,
            source: None,
            public,
            name,
            params: vec![],
            inout: vec![],
            result,
            requires: vec![],
            ensures: vec![],
            propagates: false,
            early_returns: false,
            guard_arguments: false,
            checked_entry: false,
            checked_return: false,
            snapshots: vec![],
            effects,
            body: Block {
                statements: vec![],
                value: Some(Box::new(Expr {
                    kind,
                    ty: None,
                    span,
                })),
                span,
            },
        })
    }
}
