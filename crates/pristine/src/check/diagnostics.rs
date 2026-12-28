//! Retain facts at the point of failure. Type IDs are local to the checker
//! and must be resolved before its declaration tables are dropped.
use super::*;

#[derive(Clone, Debug, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DiagnosticFacts {
    TypeMismatch {
        expected: String,
        actual: String,
    },
    #[serde(skip)]
    PendingTypes {
        expected: Type,
        actual: Type,
    },
    Ownership {
        binding: Option<String>,
        issue: &'static str,
        prior_move: Option<Span>,
    },
    Effects {
        required_effects: Vec<String>,
        declared_effects: Vec<String>,
        required_context: &'static str,
        callee_context: &'static str,
        failure_context: bool,
    },
    Capability {
        required: &'static str,
    },
}

impl Diagnostic {
    pub(crate) fn with_facts(mut self, facts: DiagnosticFacts) -> Self {
        self.facts = Some(Box::new(facts));
        self
    }

    pub(crate) fn owner(self, n: &Name, issue: &'static str, prior_move: Option<Span>) -> Self {
        self.with_facts(DiagnosticFacts::Ownership {
            binding: Some(n.text.clone()),
            issue,
            prior_move,
        })
    }

    pub(crate) fn ownership(self, issue: &'static str) -> Self {
        self.with_facts(DiagnosticFacts::Ownership {
            binding: None,
            issue,
            prior_move: None,
        })
    }

    pub(crate) fn effects(
        self,
        caller: &EffectContract,
        callee: &EffectContract,
        failure_context: bool,
    ) -> Self {
        self.with_facts(DiagnosticFacts::Effects {
            required_effects: callee.invocation.iter().map(ToString::to_string).collect(),
            declared_effects: caller.invocation.iter().map(ToString::to_string).collect(),
            required_context: caller.context.name(),
            callee_context: callee.context.name(),
            failure_context,
        })
    }
}

impl Checker {
    pub(super) fn explain(&self, mut diagnostic: Diagnostic) -> Diagnostic {
        if let Some(DiagnosticFacts::PendingTypes { expected, actual }) =
            diagnostic.facts.as_deref()
        {
            diagnostic.facts = Some(Box::new(DiagnosticFacts::TypeMismatch {
                expected: self.source_type(*expected),
                actual: self.source_type(*actual),
            }));
        }
        diagnostic
    }

    pub(super) fn source_type(&self, ty: Type) -> String {
        // Alias expansions form a DAG. Do not unfold it exponentially while
        // explaining a mismatch, even for deliberately nested tuple aliases.
        self.render_type(ty, &std::cell::Cell::new(256))
    }

    fn render_type(&self, ty: Type, budget: &std::cell::Cell<usize>) -> String {
        let Some(left) = budget.get().checked_sub(1) else {
            return "…".into();
        };
        budget.set(left);
        fn bounded(name: &str, mask: u16) -> String {
            let effects = Effect::ALL
                .iter()
                .enumerate()
                .filter(|(index, _)| mask & (1 << index) != 0)
                .map(|(_, e)| e.to_string())
                .collect::<Vec<_>>();
            if effects.is_empty() {
                name.into()
            } else {
                format!("{name}<{}>", effects.join(", "))
            }
        }
        let show = |ty| self.render_type(ty, budget);
        let list = |ts: &[Type]| ts.iter().copied().map(show).collect::<Vec<_>>().join(", ");
        match ty {
            Type::Nominal(id) => self.declarations[&id].name.text.clone(),
            Type::Applied(id) => match &self.applied[id] {
                Applied::Completion(t) => format!("Completion<{}>", show(*t)),
                Applied::Admission(t) => format!("Admission<{}>", show(*t)),
                Applied::Outcome(t) => format!("Outcome<{}>", show(*t)),
                Applied::Endpoint(kind, t, one) => {
                    let prefix = if *one { "Oneshot" } else { "" };
                    format!("{prefix}{kind:?}<{}>", show(*t))
                }
                Applied::Callable(callable) => {
                    let mut name = format!(
                        "fn({}) -> {}",
                        list(&callable.params),
                        show(callable.result)
                    );
                    if !callable.effects.invocation.is_empty() {
                        name.push_str(" uses ");
                        name.push_str(
                            &callable
                                .effects
                                .invocation
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                                .join(", "),
                        );
                    }
                    name
                }
                Applied::Map(k, v) => format!("Map<{}, {}>", show(*k), show(*v)),
                Applied::Result(ok, err) => format!("Result<{}, {}>", show(*ok), show(*err)),
                Applied::Atom(t) => format!("atom<{}>", show(*t)),
                Applied::Set(t) => format!("Set<{}>", show(*t)),
                Applied::Array(t) => format!("Array<{}>", show(*t)),
                Applied::Option(t) => format!("Option<{}>", show(*t)),
                Applied::Tuple(ts) => format!("({})", list(ts)),
            },
            Type::Engine(kind) => kind.name().into(),
            Type::Roblox(ty) => format!("Roblox.{}", ty.name()),
            Type::Asset(kind) => kind.name().into(),
            Type::Spatial(kind) => kind.name().into(),
            Type::Ui(kind) => format!("Ui{kind:?}"),
            Type::Realm(RealmType::Spawner(mask)) => bounded("Spawner", mask),
            Type::Realm(kind) => format!("{kind:?}"),
            Type::Owner(OwnerKind::Task(mask)) => bounded("TaskScope", mask),
            Type::Owner(OwnerKind::Token { .. }) => "resource".into(),
            Type::Owner(kind) => format!("{kind:?}"),
            Type::Param(index) => format!("T{index}"),
            Type::Unit => "()".into(),
            Type::Refined(bounds) => format!(
                "number where {} <= self && self <= {}",
                bounds.lower(),
                bounds.upper()
            ),
            Type::Int
            | Type::Number
            | Type::I32
            | Type::U32
            | Type::Bool
            | Type::String
            | Type::Bytes => format!("{ty:?}").to_ascii_lowercase(),
        }
    }
}
