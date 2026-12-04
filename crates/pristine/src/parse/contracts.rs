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

    pub(super) fn content_declaration(&mut self, public: bool) -> Result<Function> {
        let keyword = self.peek().s;
        self.at += 1;
        let name = self.name()?;
        self.expect(":")?;
        let mut config = None;
        let mut effects = EffectContract::default();
        let type_span = self.peek().span;
        let (result, kind, span) = match keyword {
            "scene" => {
                let t = self.name()?;
                let class = match HandleClass::named(&t.text) {
                    Some(c @ (HandleClass::Folder | HandleClass::AudioPlayer)) => c,
                    _ => return Err(error(
                        "E0260",
                        t.span,
                        "scene needs a concrete reviewed ordinary class (Folder or AudioPlayer)",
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
            "config" => {
                let result = self.ty()?;
                if !matches!(result, Type::Measured(_)) {
                    return Err(error(
                        "E0262",
                        type_span,
                        "config requires a measured number type",
                    ));
                }
                if self.peek().s != "where" {
                    return Err(self.expected("where refinement range"));
                }
                let Type::Refined(bounds) = self.inline_refinement(Type::Number)? else {
                    unreachable!()
                };
                self.expect("=")?;
                let span = self.peek().span;
                let value = self.interval_endpoint()?;
                if !bounds.contains(value) {
                    return Err(error(
                        "E0262",
                        span,
                        format!("config literal {value} outside range {bounds:?}"),
                    ));
                }
                let unit_span = self.peek().span;
                if self.peek().s != "<" {
                    return Err(self.expected("explicit <units> on config literal"));
                }
                if self.number_type()? != result {
                    return Err(error(
                        "E0262",
                        unit_span,
                        "config literal units differ from declared units",
                    ));
                }
                self.expect("doc")?;
                let doc_span = self.peek().span;
                let doc = self.contract_string("quoted config documentation line")?;
                if doc.trim().is_empty() || doc.contains(['\n', '\r']) {
                    return Err(error(
                        "E0262",
                        doc_span,
                        "config requires one nonempty documentation line",
                    ));
                }
                config = Some((doc, bounds));
                (result, ExprKind::Number(value), span)
            }
            _ => unreachable!(),
        };
        self.expect(";")?;
        Ok(Function {
            references: Vec::new(),
            config,
            signature_end: self.tokens[self.at - 1].span.end,
            native: false,
            native_net: None, native_client: false,
            native_wait: false,
            deinit: false,
            acquires: false,
            explicit_authority: true,
            bound: None,
            generic: false,
            dense: false,
            source: None,
            public,
            name,
            params: vec![],
            inout: vec![],
            result,
            requires: vec![],
            ensures: vec![],
            propagates: false,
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
