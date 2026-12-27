//! Lower a record adapter to ordinary checked functions. Generated blocks
//! share the project's applied-type arena and diagnostic location, but have
//! a private type environment. Field types never round-trip through text.
use super::*;
use std::fmt::Write;

impl Parser<'_> {
    pub(super) fn derive_schema(
        &mut self,
        public: bool,
        declarations: &[Declaration],
        functions: &mut Vec<Function>,
    ) -> Result<()> {
        let target = self.name()?;
        let Some(decl) = declarations
            .iter()
            .find(|d| d.name.text == target.text && !d.resource)
        else {
            return Err(error(
                "E0201",
                target.span,
                "derive requires a preceding plain record",
            ));
        };
        let Shape::Record(fields) = &decl.shape else {
            return Err(error(
                "E0201",
                target.span,
                "derive requires a plain record",
            ));
        };
        self.expect("as")?;
        let prefix = self.name()?;
        self.expect("version")?;
        let version = self.peek();
        let Some(version) = version.s.parse::<u32>().ok().filter(|v| *v > 0) else {
            return Err(error(
                "E0201",
                version.span,
                "expected a positive schema version within u32",
            ));
        };
        self.at += 1;
        self.take(";");

        let target = decl.id;
        let result = |t| Applied::Result(t, Type::String);
        let text_result = Applied::intern(&mut self.applied, result(Type::String));
        let value_result = Applied::intern(&mut self.applied, result(target));
        let mut types = std::collections::HashMap::from([("T".into(), target)]);
        let mut diff = format!(
            r#"{{
            let _ = try __read(T, __save(next))
            var changes: Map<string,string> = Map.new()
            changes.set("$v", "{version}")
        "#
        );
        let mut patch = format!(
            r#"{{
            var changes = try __read(Map<string,string>, raw)
            if changes.get("$v") != Some("{version}") {{ return Err("wrong patch version") }}
            changes.remove("$v")
            var next = base
        "#
        );
        for (i, (field, ty)) in fields.iter().enumerate() {
            let name = &field.text;
            types.insert(format!("F{i}"), *ty);
            writeln!(
                diff,
                r#"if base.{name} != next.{name} {{ changes.set("{name}", __save(next.{name})) }}"#
            )
            .unwrap();
            writeln!(
                patch,
                r#"if let value = changes["{name}"] {{
                next.{name} = try __read(F{i}, value)
                changes.remove("{name}")
            }}"#
            )
            .unwrap();
        }
        diff.push_str(
            r#"
            let raw = __save(changes)
            let _ = try __read(Map<string,string>, raw)
            Ok(raw)
        }"#,
        );
        patch.push_str(
            r#"
            if changes.len() != 0 { return Err("unknown patch field") }
            __read(T, __save(next))
        }"#,
        );

        let mut generate =
            |suffix: &str, params: &[(&str, Type)], result: Type, source: &str| -> Result<()> {
                let span = prefix.span;
                let name = |s: &str| Name {
                    text: s.into(),
                    span,
                };
                let mut tokens = lex(source)?;
                for token in &mut tokens {
                    token.span = span;
                }
                let mut parser = Parser {
                    tokens,
                    derived: true,
                    module_id: self.module_id,
                    types: types.clone(),
                    applied: std::mem::take(&mut self.applied),
                    ..Default::default()
                };
                let body = parser.activation_block()?;
                self.applied = parser.applied;
                functions.push(Function {
                    public,
                    explicit_authority: true,
                    params: params.iter().map(|(n, t)| (name(n), *t)).collect(),
                    inout: vec![false; params.len()],
                    result,
                    effects: EffectContract::default(),
                    ..Function::new(name(&format!("{}_{suffix}", prefix.text)), body)
                });
                Ok(())
            };

        generate("version", &[], Type::Int, &format!("{{ {version} }}"))?;
        generate(
            "decode",
            &[("raw", Type::String)],
            value_result,
            "{ __read(T, raw) }",
        )?;
        generate(
            "encode",
            &[("value", target)],
            text_result,
            r#"{
            let raw = __save(value)
            let _ = try __read(T, raw)
            Ok(raw)
        }"#,
        )?;
        generate(
            "restore",
            &[("version", Type::Int), ("raw", Type::String)],
            text_result,
            &format!(
                r#"{{
            if version != {version} {{ return Err("unsupported schema version") }}
            let value = try __read(T, raw)
            let canonical = __save(value)
            let _ = try __read(T, canonical)
            Ok(canonical)
        }}"#
            ),
        )?;
        generate(
            "diff",
            &[("base", target), ("next", target)],
            text_result,
            &diff,
        )?;
        generate(
            "patch",
            &[("base", target), ("raw", Type::String)],
            value_result,
            &patch,
        )
    }
}
