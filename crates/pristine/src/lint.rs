//! Source metrics for a checked root package. Count original declarations, even
//! when the runtime representation drops a generic or emits several instances.
use super::*;
use project::InputError;
use serde::Serialize;
use std::path::Path;

mod liveness;

#[derive(Debug, Serialize)]
pub struct File {
    pub file: String,
    pub lines: usize,
    pub loc: usize,
    pub comments: usize,
    pub blank: usize,
    pub functions: Vec<Routine>,
}

#[derive(Debug, Serialize)]
pub struct Routine {
    pub kind: &'static str,
    pub name: String,
    pub span: Location,
    pub start_line: usize,
    pub end_line: usize,
    pub loc: usize,
    pub cc: usize,
    pub nesting: usize,
    pub params: usize,
}

#[derive(Debug, Serialize)]
pub struct Location {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug)]
pub struct StaleUse {
    pub file: String,
    pub span: Location,
    pub binding: String,
    pub suspension: Location,
    pub guard: String,
}

struct Lines {
    starts: Vec<usize>,
    // LOC in the first i physical lines, including a zero before line 1.
    prefix: Vec<usize>,
}

impl Lines {
    fn new(file: String, text: &str) -> (Self, File) {
        let mut starts = Vec::new();
        let mut prefix = vec![0];
        let (mut loc, mut comments, mut blank, mut offset) = (0, 0, 0, 0);
        // Strings cannot span lines, and // is the only comment syntax.
        for line in text.split_inclusive('\n') {
            starts.push(offset);
            offset += line.len();
            match line.trim_start() {
                "" => blank += 1,
                s if s.starts_with("//") => comments += 1,
                _ => loc += 1,
            }
            prefix.push(loc);
        }
        let lines = starts.len();
        (
            Self { starts, prefix },
            File {
                file,
                lines,
                loc,
                comments,
                blank,
                functions: vec![],
            },
        )
    }

    fn line(&self, byte: usize) -> usize {
        self.starts.partition_point(|start| *start <= byte)
    }

    fn location(&self, text: &str, span: Span) -> Location {
        let line = self.line(span.start);
        Location {
            start: span.start,
            end: span.end,
            line,
            column: text[self.starts[line - 1]..span.start].chars().count() + 1,
        }
    }
}

#[derive(Default)]
struct Complexity<'a> {
    source: &'a str,
    decisions: usize,
    nesting: usize,
}

impl Complexity<'_> {
    fn block(&mut self, block: &Block, depth: usize) {
        self.nesting = self.nesting.max(depth);
        for statement in &block.statements {
            use Statement::*;
            if let If(_, condition, yes, no) = statement {
                self.conditional(condition, yes, no, depth);
                continue;
            }
            let branch = matches!(
                statement,
                ForArray(..)
                    | ForSet(..)
                    | ForMap(..)
                    | ForRange(..)
                    | ForReceiver(..)
                    | ForDrained(..)
                    | ForOwnerMap(..)
                    | WhileBounded(..)
            );
            self.decisions += usize::from(branch);
            statement.for_each_child(|child| self.child(child, depth, branch));
        }
        if let Some(value) = &block.value {
            self.expr(value, depth);
        }
    }

    fn expr(&mut self, expr: &Expr, depth: usize) {
        use ExprKind::*;
        let (decisions, branch) = match &expr.kind {
            If(c, yes, no) | IfLet(_, c, yes, no) => return self.conditional(c, yes, no, depth),
            Match(_, arms) => (arms.len().saturating_sub(1), true),
            Bin(Op::And | Op::Or, ..) | Default(..) | Try(_) => (1, false),
            _ => (0, false),
        };
        self.decisions += decisions;
        expr.for_each_child(|child| self.child(child, depth, branch));
    }

    fn conditional(&mut self, condition: &Expr, yes: &Block, no: &Block, depth: usize) {
        self.decisions += 1;
        self.expr(condition, depth);
        self.block(yes, depth + 1);
        // Only parse_if's synthetic else block represents a flat chain.
        // Statement lowering preserves its span but discards the tail value.
        let nested_if = match (no.statements.as_slice(), no.value.as_deref()) {
            ([Statement::If(..)], None) => true,
            ([], Some(e)) => matches!(e.kind, ExprKind::If(..) | ExprKind::IfLet(..)),
            _ => false,
        };
        let chain = nested_if && self.source.as_bytes().get(no.span.start) == Some(&b'i');
        self.block(no, depth + usize::from(!chain));
    }

    fn child(&mut self, child: AstChild<'_>, depth: usize, branch: bool) {
        match child {
            AstChild::Expr(e) => self.expr(e, depth),
            AstChild::Block(b) => self.block(b, depth + usize::from(branch)),
        }
    }
}

/// Check and measure only the input's own source tree. No filesystem reads
/// occur after checking, so locations and measurements refer to one snapshot.
pub fn measure(path: &Path, include_tests: bool) -> std::result::Result<Vec<File>, InputError> {
    inspect(path, include_tests, false).map(|(files, _)| files)
}

/// Run metrics and optional liveness diagnostics on the same typed snapshot.
pub fn inspect(
    path: &Path,
    include_tests: bool,
    check_liveness: bool,
) -> std::result::Result<(Vec<File>, Vec<StaleUse>), InputError> {
    let module = project::inspect_input(path)?;
    let root = module
        .root_source()
        .expect("checked inputs have a root file");
    let (lines, mut files): (Vec<_>, Vec<_>) = if root.originals.is_empty() {
        let route = if module.project {
            "src/lib.pr".to_owned()
        } else {
            root.path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        std::iter::once(Lines::new(route, &root.text)).unzip()
    } else {
        root.originals
            .iter()
            .map(|(route, file)| Lines::new(route.clone(), &file.text))
            .unzip()
    };
    let tokens =
        parse::lex(&root.text).map_err(|d| InputError::Source(d.at(&Some(root.clone()))))?;
    let mut analysis = check_liveness.then(|| liveness::Analysis::new(&module));
    let mut stale = Vec::new();
    let mut record = |name: &Name, params: &[(Name, Type)], body: &Block| {
        // Find the declaration keyword and optional visibility token. The
        // lexer already skips comments between tokens in multiline signatures.
        let index = tokens.partition_point(|t| t.span.start < name.span.start);
        let Some(mut first) = index.checked_sub(1) else {
            return;
        };
        let kind = match tokens[first].s {
            "fn" => "fn",
            "test" => "test",
            "property" => "property",
            "resource" => "resource",
            "record" if first > 0 && tokens[first - 1].s == "resource" => {
                first -= 1;
                "resource"
            }
            _ => return, // compiler-generated accessors for asset/scene declarations
        };
        if first > 0 && tokens[first - 1].s == "pub" {
            first -= 1;
        }
        let id = root.file_id_at(name.span.start);
        let lines = &lines[id];
        let (file, local) = root
            .resolve(name.span)
            .unwrap_or_else(|| (root.clone(), name.span));
        let start = local.start - (name.span.start - tokens[first].span.start);
        let end = local.start + (body.span.end - name.span.start);
        let start_line = lines.line(start);
        let end_line = lines.line(end - 1);
        if let Some(analysis) = &mut analysis {
            let location = |span| {
                let local = root.resolve(span).map_or(span, |(_, local)| local);
                lines.location(&file.text, local)
            };
            for warning in analysis.check(params, body) {
                stale.push(StaleUse {
                    file: files[id].file.clone(),
                    span: location(warning.binding.span),
                    binding: warning.binding.text,
                    suspension: location(warning.suspension),
                    guard: warning.guard,
                });
            }
        }
        let mut complexity = Complexity {
            source: &root.text,
            ..Default::default()
        };
        complexity.block(body, 0);
        files[id].functions.push(Routine {
            kind,
            name: if matches!(kind, "test" | "property") {
                name.text.clone()
            } else {
                file.text[local.start..local.end].into()
            },
            span: lines.location(&file.text, local),
            start_line,
            end_line,
            loc: lines.prefix[end_line] - lines.prefix[start_line - 1],
            cc: 1 + complexity.decisions,
            nesting: complexity.nesting,
            params: params.len(),
        });
    };
    let own =
        |source: &Option<Arc<SourceFile>>| source.as_ref().is_some_and(|s| Arc::ptr_eq(s, root));
    for f in module.source_functions().filter(|f| own(&f.source)) {
        record(&f.name, &f.params, &f.body);
    }
    if include_tests {
        for t in module.tests.iter().filter(|t| own(&t.source)) {
            record(&t.name, t.params.as_deref().unwrap_or_default(), &t.body);
        }
    }
    for file in &mut files {
        file.functions.sort_by_key(|r| r.span.start);
    }
    files.sort_by(|a, b| a.file.cmp(&b.file));
    stale.sort_by(|a, b| (&a.file, a.span.start).cmp(&(&b.file, b.span.start)));
    Ok((files, stale))
}
