//! Evidence for removing a particular checked operation from typed Luau.
use super::*;
use std::collections::HashMap;
use std::path::PathBuf;
mod float;
pub use float::FloatProof;
pub(crate) use float::FloatProofs;

#[derive(Clone, Debug, serde::Serialize)]
pub struct Premise {
    pub kind: &'static str,
    pub span: Span,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct RangeProof {
    pub input: String,
    pub input_range: [i64; 2],
    pub result_range: [i64; 2],
    pub premises: Vec<Premise>,
}

#[derive(Debug, serde::Serialize)]
pub struct CheckSite {
    pub function: String,
    pub file: Option<PathBuf>,
    pub span: Span,
    pub operation: &'static str,
    pub status: &'static str,
    pub proof: Option<RangeProof>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub float_proof: Option<FloatProof>,
}

#[derive(Clone)]
struct Range {
    lo: i64,
    hi: i64,
    premises: Vec<Premise>,
}
type Facts = HashMap<String, Range>;

// Key by typed node identity. Lowering may give distinct expressions the same span.
#[derive(Default)]
pub(crate) struct Proofs(HashMap<*const Expr, RangeProof>);

impl Proofs {
    pub(crate) fn for_body(f: &Function) -> Self {
        let mut proofs = Self::default();
        let mut facts = Facts::new();
        if f.public {
            for ((n, ty), inout) in f.params.iter().zip(&f.inout) {
                if *ty == Type::Int && !inout {
                    facts.insert(
                        n.text.clone(),
                        Range {
                            lo: -MAX_INT,
                            hi: MAX_INT,
                            premises: vec![Premise {
                                kind: "entry-int",
                                span: n.span,
                            }],
                        },
                    );
                }
            }
        }
        if facts.is_empty() {
            return proofs;
        }
        if f.checked_entry {
            for pre in &f.requires {
                narrow(&mut facts, pre, true, "checked-requires");
            }
        }
        proofs.block(&f.body, &facts);
        proofs
    }

    pub(crate) fn get(&self, expr: &Expr) -> Option<&RangeProof> {
        self.0.get(&std::ptr::from_ref(expr))
    }

    fn block(&mut self, b: &Block, facts: &Facts) {
        // Stop at statements that can introduce a binding, write, or invoke code.
        // Never export branch facts to the join.
        if let Some(stmt) = b.statements.first() {
            match stmt {
                Statement::If(None, c, a, b) => self.branches(c, a, b, facts),
                Statement::Let(_, _, e)
                | Statement::LetTuple(_, e)
                | Statement::Var(_, _, e)
                | Statement::Discard(e) => {
                    self.expr(e, facts);
                }
                _ => {}
            }
            return;
        }
        if let Some(value) = &b.value {
            self.expr(value, facts);
        }
    }

    fn branches(&mut self, c: &Expr, yes: &Block, no: &Block, facts: &Facts) {
        for (body, truth, kind) in [(yes, true, "guard-true"), (no, false, "guard-false")] {
            let mut arm = facts.clone();
            narrow(&mut arm, c, truth, kind);
            self.block(body, &arm);
        }
    }

    fn expr(&mut self, e: &Expr, facts: &Facts) {
        match &e.kind {
            ExprKind::If(c, a, b) => self.branches(c, a, b, facts),
            ExprKind::Block(b) => self.block(b, facts),
            ExprKind::Bin(op @ (Op::Add | Op::Sub), a, b) if e.ty == Some(Type::Int) => {
                let (ExprKind::Name(n), ExprKind::Int(delta)) = (&a.kind, &b.kind) else {
                    return;
                };
                let Some(range) = facts.get(&n.text) else {
                    return;
                };
                let delta = if matches!(op, Op::Sub) {
                    -*delta
                } else {
                    *delta
                };
                // Source int endpoints and the offset are 53-bit, so i64 is ample.
                let lo = range.lo + delta;
                let hi = range.hi + delta;
                if range.lo <= range.hi && lo >= -MAX_INT && hi <= MAX_INT {
                    self.0.insert(
                        e,
                        RangeProof {
                            input: n.text.clone(),
                            input_range: [range.lo, range.hi],
                            result_range: [lo, hi],
                            premises: range.premises.clone(),
                        },
                    );
                }
            }
            _ => {}
        }
    }
}

fn narrow(facts: &mut Facts, c: &Expr, truth: bool, kind: &'static str) {
    let ExprKind::Bin(op, a, b) = &c.kind else {
        return;
    };
    let (ExprKind::Name(n), ExprKind::Int(limit)) = (&a.kind, &b.kind) else {
        return;
    };
    let Some(range) = facts.get_mut(&n.text) else {
        return;
    };
    match (op, truth) {
        (Op::Lt, true) | (Op::Ge, false) => range.hi = range.hi.min(limit - 1),
        (Op::Le, true) | (Op::Gt, false) => range.hi = range.hi.min(*limit),
        (Op::Ge, true) | (Op::Lt, false) => range.lo = range.lo.max(*limit),
        (Op::Gt, true) | (Op::Le, false) => range.lo = range.lo.max(limit + 1),
        _ => return,
    }
    range.premises.push(Premise { kind, span: c.span });
}
