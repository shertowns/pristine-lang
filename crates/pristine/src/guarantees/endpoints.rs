use super::*;
use std::fmt::Write;

#[derive(Debug, Serialize, Deserialize)]
pub struct Endpoint {
    pub source: Source,
    pub schema: Clause,
    pub backend: String,
    pub callback_types: BTreeMap<String, serde_json::Value>,
    pub callbacks: BTreeMap<String, Clause>,
    pub transition_status: String,
    pub clause_helpers: BTreeMap<String, Clause>,
    pub requires: Vec<Clause>,
    pub ensures: Vec<Clause>,
    pub sender_identity: String,
    pub publication: String,
}

impl Endpoint {
    pub(crate) fn from_binding(
        m: &Module,
        b: &serve::Binding,
        transition: Option<&Function>,
        status: &str,
    ) -> Self {
        // Serve declarations and their checked callbacks are restricted to the server root.
        let file = "src/lib.pr";
        let remote = m
            .remotes
            .iter()
            .find(|r| r.request == b.request)
            .expect("linked remote schema");
        let schema_src = remote.source.as_ref().expect("server imports its remote");
        let schema = clause(
            schema_src,
            &m.source_routes[&schema_src.path],
            remote.declaration,
            "linked remote request schema",
        );
        // The serve checker admits only concrete data in these signatures.
        let types = types::TypeSources {
            nominal_files: m.serve_type_sources.clone(),
            packages: vec![],
        };
        let mut callback_types = BTreeMap::new();
        let mut callbacks = BTreeMap::new();
        let mut callback = |role: &str, name: &Name| {
            let f = m
                .functions
                .iter()
                .find(|f| f.name.text == name.text)
                .unwrap();
            callback_types.insert(role.into(), types.signature(m, f));
            callbacks.insert(
                role.into(),
                Clause {
                    text: name.text.clone(),
                    evidence: "linked source body".into(),
                    source: location(
                        file,
                        Span {
                            start: f.name.span.start,
                            end: f.body.span.end,
                        },
                    ),
                },
            );
        };
        let (backend, publication) = match &b.backend {
            serve::Backend::Atom {
                state,
                authorize,
                commit,
            } => {
                callback("state", state);
                callback("authorize", authorize);
                callback("commit", commit);
                (
                    "atom".into(),
                    "trusted atom runtime: one publication on Ok; draft discarded on Err or panic",
                )
            }
            serve::Backend::Store { store, transition } => {
                callback("transition", transition);
                (format!("store {}", store.text), "trusted DataStore UpdateAsync host semantics; acknowledgement only after Confirmed and while the same player is connected")
            }
        };
        let mut clause_helpers = BTreeMap::new();
        let mut requires = vec![];
        let mut ensures = vec![];
        if let Some(f) = transition {
            let mut work: Vec<_> = f
                .references
                .iter()
                .filter(|(site, _)| {
                    f.requires
                        .iter()
                        .chain(&f.ensures)
                        .any(|e| e.span.start <= site.start && site.end <= e.span.end)
                })
                .map(|(_, name)| name)
                .collect();
            while let Some(symbol) = work.pop() {
                let helper = m.functions.iter().find(|f| f.name.text == *symbol).unwrap();
                let src = helper.source.as_ref().unwrap();
                let file = &m.source_routes[&src.path];
                let key = format!(
                    "{file}::{}",
                    &src.text[helper.name.span.start..helper.name.span.end]
                );
                if clause_helpers.contains_key(&key) {
                    continue;
                }
                let span = Span {
                    start: helper.name.span.start,
                    end: helper.body.span.end,
                };
                clause_helpers.insert(
                    key,
                    clause(src, file, span, "source definition used by clause"),
                );
                work.extend(helper.references.iter().map(|(_, name)| name));
            }
            let src = f.source.as_ref().unwrap();
            requires.extend(
                f.requires
                    .iter()
                    .map(|e| clause(src, file, e.span, "transition proof precondition")),
            );
            let post_evidence = if status == "proved" {
                "proved"
            } else {
                "unestablished"
            };
            ensures.extend(
                f.ensures
                    .iter()
                    .map(|e| clause(src, file, e.span, post_evidence)),
            );
        }
        Self {
            schema,
            source: location(file, b.endpoint.span),
            backend,
            callbacks,
            callback_types,
            clause_helpers,
            transition_status: status.into(),
            requires,
            ensures,
            sender_identity: "trusted Roblox OnServerEvent Player.UserId".into(),
            publication: publication.into(),
        }
    }

    pub(crate) fn readable(&self, name: &str) -> String {
        let mut s = format!(
            "serve {name} [{} bytes {}..{}], {} transition: {}\n",
            self.source.file,
            self.source.start,
            self.source.end,
            self.backend,
            self.transition_status
        );
        writeln!(
            s,
            "  schema [{} bytes {}..{}]",
            self.schema.source.file, self.schema.source.start, self.schema.source.end
        )
        .unwrap();
        for (role, c) in &self.callbacks {
            writeln!(
                s,
                "  {role} {} [{} bytes {}..{}]",
                c.text, c.source.file, c.source.start, c.source.end
            )
            .unwrap();
        }
        for (label, clauses) in [("requires", &self.requires), ("ensures", &self.ensures)] {
            for c in clauses {
                writeln!(
                    s,
                    "  {label} {} [{} at {} bytes {}..{}]",
                    c.text, c.evidence, c.source.file, c.source.start, c.source.end
                )
                .unwrap();
            }
        }
        for (name, c) in &self.clause_helpers {
            writeln!(
                s,
                "  clause helper {name} [{} bytes {}..{}]",
                c.source.file, c.source.start, c.source.end
            )
            .unwrap();
        }
        writeln!(s, "  {}\n  {}", self.sender_identity, self.publication).unwrap();
        s
    }
}
