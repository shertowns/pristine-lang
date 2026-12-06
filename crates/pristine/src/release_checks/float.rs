//! Bounds on the value of an expression when it returns normally. These bounds
//! select individual Luau instructions; they never replace expression evaluation.
use super::*;

type Interval = [f64; 2];
type Locals = HashMap<String, Interval>;
const FINITE: Interval = [-f64::MAX, f64::MAX];

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct FloatProof {
    pub left_range: [f64; 2],
    pub right_range: [f64; 2],
    pub result_range: [f64; 2],
}

#[derive(Default)]
pub(crate) struct FloatProofs(HashMap<*const Expr, FloatProof>);

impl FloatProofs {
    pub(crate) fn for_module(module: &Module) -> Self {
        let mut proofs = Self::default();
        let mut summaries = HashMap::new();
        // The checker orders direct callees before callers. A summary applies
        // only to a checked, finite argument at every by-value parameter.
        for &idx in &module.order {
            let f = &module.functions[idx];
            if f.native_client
                || f.generic
                || f.result.dimension().is_none()
                || !f.effects.invocation.is_empty()
                || f.inout.iter().any(|v| *v)
                || f.params.iter().any(|(_, t)| t.dimension().is_none())
            {
                continue;
            }
            let mut locals = Locals::new();
            for (name, ty) in &f.params {
                let range = match ty {
                    Type::Refined(bounds) if f.guard_arguments => [bounds.lower(), bounds.upper()],
                    _ => FINITE,
                };
                locals.insert(name.text.clone(), range);
            }
            let mut analysis = Analysis {
                summaries: &summaries,
                sites: f.guard_arguments.then_some(&mut proofs.0),
            };
            let result = analysis.block(&f.body, locals);
            if let Some(range) = result {
                summaries.insert(f.name.text.clone(), range);
            }
        }
        proofs
    }

    pub(crate) fn get(&self, expr: &Expr) -> Option<FloatProof> {
        self.0.get(&std::ptr::from_ref(expr)).copied()
    }
}

struct Analysis<'a> {
    summaries: &'a HashMap<String, Interval>,
    sites: Option<&'a mut HashMap<*const Expr, FloatProof>>,
}

impl Analysis<'_> {
    fn block(&mut self, block: &Block, mut locals: Locals) -> Option<Interval> {
        for stmt in &block.statements {
            let Statement::Let(name, _, value) = stmt else {
                return None;
            };
            let value = self.expr(value, &locals);
            locals.remove(&name.text);
            if let Some(range) = value {
                locals.insert(name.text.clone(), range);
            }
        }
        self.expr(block.value.as_deref()?, &locals)
    }

    fn expr(&mut self, e: &Expr, locals: &Locals) -> Option<Interval> {
        match &e.kind {
            ExprKind::Number(n) => Some([*n; 2]),
            ExprKind::Int(n) => Some([*n as f64; 2]),
            ExprKind::Name(n) => locals.get(&n.text).copied(),
            ExprKind::Neg(x) if e.ty?.dimension().is_some() => {
                let [lo, hi] = self.expr(x, locals)?;
                Some([-hi, -lo])
            }
            ExprKind::Block(b) => self.block(b, locals.clone()),
            ExprKind::Call(name, args) => {
                for arg in args {
                    self.expr(arg, locals)?;
                }
                self.summaries.get(&name.text).copied()
            }
            ExprKind::Default(value, fallback)
                if matches!(value.kind, ExprKind::Primitive(failure::Primitive::Pow, _)) =>
            {
                // numeric.pow checks finiteness. Its fallback must also be
                // finite before this expression can contribute a bound.
                self.expr(fallback, locals)?;
                Some(FINITE)
            }
            ExprKind::If(condition, yes, no) => {
                let mut a = locals.clone();
                let mut b = locals.clone();
                narrow(condition, true, &mut a);
                narrow(condition, false, &mut b);
                let yes = self.block(yes, a);
                let no = self.block(no, b);
                let (yes, no) = (yes?, no?);
                Some([yes[0].min(no[0]), yes[1].max(no[1])])
            }
            ExprKind::Bin(op @ (Op::Add | Op::Sub | Op::Mul | Op::Div), a, b)
                if e.ty?.dimension().is_some() =>
            {
                let a = self.expr(a, locals);
                let b = self.expr(b, locals);
                // When a proof fails this operation keeps its runtime check.
                // An enclosing expression may use its finite normal result.
                let (Some(a), Some(b)) = (a, b) else {
                    return Some(FINITE);
                };
                let Some(result) = numeric::finite_range(*op, a, b) else {
                    return Some(FINITE);
                };
                if let Some(sites) = &mut self.sites {
                    sites.insert(
                        e,
                        FloatProof {
                            left_range: a,
                            right_range: b,
                            result_range: result,
                        },
                    );
                }
                Some(result)
            }
            _ => None,
        }
    }
}

// Keep endpoints inclusive even for strict comparisons. This can retain an
// unnecessary check, but lets both signed zeros share one interval endpoint.
fn narrow(condition: &Expr, truth: bool, locals: &mut Locals) {
    let ExprKind::Bin(op, left, right) = &condition.kind else {
        return;
    };
    if matches!((op, truth), (Op::And, true) | (Op::Or, false)) {
        narrow(left, truth, locals);
        narrow(right, truth, locals);
        return;
    }
    let ExprKind::Name(n) = &left.kind else {
        return;
    };
    if right.ty.and_then(Type::dimension).is_none() {
        return;
    }
    let Some(bound) = check::literal_number(right) else {
        return;
    };
    let Some(range) = locals.get_mut(&n.text) else {
        return;
    };
    match (op, truth) {
        (Op::Lt | Op::Le, true) | (Op::Gt | Op::Ge, false) => range[1] = range[1].min(bound),
        (Op::Gt | Op::Ge, true) | (Op::Lt | Op::Le, false) => range[0] = range[0].max(bound),
        _ => (),
    }
    if range[0] > range[1] {
        locals.remove(&n.text);
    }
}
