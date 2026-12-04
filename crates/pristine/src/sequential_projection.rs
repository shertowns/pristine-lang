//! Projection of a deliberately closed subset of a standalone, checked module.
use super::*;
use serde_json::{json, Value as Json};

fn unsupported(span: Span, reason: &str) -> Diagnostic {
    error("UNSUPPORTED", span, reason)
}

fn expression(e: &Expr) -> Result<Json> {
    match (&e.kind, e.ty) {
        (ExprKind::Int(n), Some(Type::Int)) => Ok(json!(["int", n])),
        (ExprKind::Bool(b), Some(Type::Bool)) => Ok(json!(["bool", b])),
        (ExprKind::Bin(Op::Add, a, b), Some(Type::Int)) => {
            Ok(json!(["add", expression(a)?, expression(b)?]))
        }
        (ExprKind::Bin(Op::Eq, a, b), Some(Type::Bool)) if a.ty == Some(Type::Int) => {
            Ok(json!(["eq", expression(a)?, expression(b)?]))
        }
        _ => Err(unsupported(
            e.span,
            "expected closed bool, int, int addition or int equality",
        )),
    }
}

fn effect_names(effects: &Effects, span: Span) -> Result<Vec<&'static str>> {
    effects
        .iter()
        .map(|e| match e {
            Effect::Reads | Effect::Writes | Effect::Yields => Ok(e.capability_name()),
            _ => Err(unsupported(span, "unrepresented declared effect")),
        })
        .collect()
}

#[derive(Clone, Default)]
struct Owners<'a> {
    scope: Option<&'a str>,
    local: Option<&'a str>,
}

impl Module {
    pub fn sequential_program(&self, name: &str) -> Result<Json> {
        let f = self
            .functions
            .iter()
            .find(|f| f.name.text == name)
            .ok_or_else(|| unsupported(Span { start: 0, end: 0 }, "unknown function"))?;
        if !f.public {
            return Err(unsupported(f.name.span, "replay requires a public entry"));
        }
        if self.project
            || f.native
            || f.generic
            || f.deinit
            || !f.params.is_empty()
            || f.result != Type::Unit
            || !f.requires.is_empty()
            || !f.ensures.is_empty()
        {
            return Err(unsupported(
                f.name.span,
                "expected standalone parameterless unit function without contracts",
            ));
        }
        let effects = effect_names(&f.effects.invocation, f.name.span)?;
        let authority = effect_names(&f.effects.authority, f.name.span)?;
        if effects != authority {
            return Err(unsupported(
                f.name.span,
                "separate latent authority exceeds the single kernel budget",
            ));
        }
        Ok(
            json!({"version": 1, "effects": effects, "authority": authority,
            "context": f.effects.context.name(), "code": self.project_block(&f.body, Owners::default())?}),
        )
    }

    fn destructor(&self, name: &Name) -> Result<(&'static str, Option<String>)> {
        let f = self
            .functions
            .iter()
            .find(|f| f.name.text == name.text && f.deinit)
            .ok_or_else(|| unsupported(name.span, "expected a resolved synchronous destructor"))?;
        if f.effects.context != Context::Frame {
            return Err(unsupported(
                name.span,
                "kernel cleanup has no destructor context bound",
            ));
        }
        let effects = effect_names(&f.effects.authority, name.span)?;
        let class = match effects.as_slice() {
            [] => "pure",
            ["reads"] => "reads",
            ["writes"] => "writes",
            _ => {
                return Err(unsupported(
                    name.span,
                    "destructor requires multiple or suspending effects",
                ))
            }
        };
        if !f.params.is_empty()
            || f.body.value.is_some()
            || f.effects.invocation != f.effects.authority
        {
            return Err(unsupported(
                name.span,
                "unsupported destructor signature or result",
            ));
        }
        let fault = match f.body.statements.as_slice() {
            [] => None,
            [Statement::Assert(e)] => match e.kind {
                ExprKind::Bool(true) => None,
                ExprKind::Bool(false) => Some(format!("assert@{}", e.span.start)),
                _ => {
                    return Err(unsupported(
                        e.span,
                        "destructor assertion requires a literal bool",
                    ))
                }
            },
            _ => {
                return Err(unsupported(
                    f.body.span,
                    "destructor requires an empty body or a single literal assertion",
                ))
            }
        };
        Ok((class, fault))
    }

    fn project_block<'a>(&self, b: &'a Block, mut owners: Owners<'a>) -> Result<Json> {
        if let Some(e) = &b.value {
            if !matches!(e.kind, ExprKind::Unit) {
                return Err(unsupported(e.span, "unsupported block result"));
            }
        }
        let mut prefix = Vec::new();
        let mut tail = json!(["ret"]);
        for (i, stmt) in b.statements.iter().enumerate() {
            let last = i + 1 == b.statements.len();
            match stmt {
                Statement::OpenScope(n, OwnerKind::Scope, None)
                    if i == 0 && owners.scope.is_none() && owners.local.is_none() =>
                {
                    owners.scope = Some(&n.text)
                }
                Statement::OpenScope(
                    n,
                    OwnerKind::Token {
                        asynchronous: false,
                        ..
                    },
                    Some((d, args)),
                ) if args.is_empty() => {
                    if owners.local.is_some() {
                        return Err(unsupported(
                            n.span,
                            "overlapping named owners exceed the kernel's single local slot",
                        ));
                    }
                    let (class, fault) = self.destructor(d)?;
                    prefix.push(vec![json!("acquire"), json!(class), json!(fault)]);
                    owners.local = Some(&n.text);
                }
                Statement::Own(parent, child)
                    if owners.scope == Some(&parent.text) && owners.local == Some(&child.text) =>
                {
                    owners.local = None;
                    prefix.push(vec![json!("own")]);
                }
                Statement::PassOwner(op, n)
                    if op.text == "dispose" && owners.local == Some(&n.text) =>
                {
                    owners.local = None;
                    prefix.push(vec![json!("dispose")]);
                }
                Statement::PassOwner(op, n)
                    if op.text == "dispose"
                        && owners.scope == Some(&n.text)
                        && owners.local.is_none()
                        && last =>
                {
                    owners.scope = None;
                }
                Statement::Assert(e) => prefix.push(vec![
                    json!("assert"),
                    expression(e)?,
                    json!(format!("assert@{}", e.span.start)),
                ]),
                Statement::If(None, e, yes, no) if last => {
                    tail = json!([
                        "branch",
                        expression(e)?,
                        self.project_block(yes, owners.clone())?,
                        self.project_block(no, owners.clone())?
                    ]);
                    owners = Owners::default();
                }
                _ => {
                    return Err(unsupported(
                        b.span,
                        "unsupported statement, owner operation, or non-tail control flow",
                    ))
                }
            }
        }
        if owners.scope.is_some() || owners.local.is_some() {
            return Err(unsupported(
                b.span,
                "normal path requires explicit disposal of all named owners",
            ));
        }
        for mut instruction in prefix.into_iter().rev() {
            if instruction[0] == "assert" {
                tail = json!(["branch", instruction[1], tail, ["panic", instruction[2]]]);
            } else {
                instruction.push(tail);
                tail = Json::Array(instruction);
            }
        }
        Ok(tail)
    }
}
