//! Exploration executes user functions many times. Limit the cost of each
//! call independently of the graph limits. These are deterministic work
//! counters, not a sandbox or an OS memory limit.
use super::*;

const CALL: usize = 64 << 20;
const VALUE: usize = 2 << 20;
const NODE: usize = 96;
pub(super) const EXHAUSTED: &str = "R0010";

pub(super) fn cost(value: &Value) -> Option<usize> {
    fn visit(v: &Value, depth: u8, left: &mut usize) -> Option<()> {
        let next = depth.checked_sub(1)?;
        let mut debit = |n: usize| {
            *left = left.checked_sub(n)?;
            Some(())
        };
        debit(NODE)?;
        match v {
            Value::String(s) => debit(s.len())?,
            Value::Bytes(b) => debit(b.len())?,
            Value::Array(items) => {
                for x in items {
                    visit(x, next, left)?;
                }
            }
            Value::Set(s) => {
                for x in s.members() {
                    visit(x, next, left)?;
                }
            }
            Value::Aggregate(a) => {
                debit(a.name().len() + a.tag().unwrap_or("").len())?;
                for (field, x) in a.fields() {
                    *left = left.checked_sub(field.len())?;
                    visit(x, next, left)?;
                }
            }
            Value::Map(map) => {
                for (path, x) in &map.entries {
                    for part in path {
                        let bytes = match part {
                            maps::Component::Text(s) | maps::Component::Tag(s) => s.len(),
                            maps::Component::Bytes(b) => b.len(),
                            _ => 0,
                        };
                        *left = left.checked_sub(48 + bytes)?;
                    }
                    visit(x, next, left)?;
                }
            }
            _ => (),
        }
        Some(())
    }
    let mut left = VALUE;
    visit(value, 96, &mut left)?;
    Some(VALUE - left)
}

fn exhausted(at: Span) -> Diagnostic {
    error(
        EXHAUSTED,
        at,
        "model function exceeded its evaluation budget",
    )
}

impl Module {
    pub(super) fn model_call(&self, f: &Function, args: &[Value]) -> Result<Value> {
        let prior = self.model_budget.replace(Some(CALL));
        let marks = self.profile_events.borrow().len();
        let value = self.invoke(f, args);
        self.model_budget.set(prior);
        self.profile_events.borrow_mut().truncate(marks);
        value
    }

    pub(crate) fn charge_model_work(&self, value: Option<&Value>, span: Span) -> Result<()> {
        if let Some(remaining) = self.model_budget.get() {
            let bytes = match value {
                Some(v) => cost(v).ok_or_else(|| exhausted(span))?,
                None => 0,
            };
            let next = remaining
                .checked_sub(512 + bytes)
                .ok_or_else(|| exhausted(span))?;
            self.model_budget.set(Some(next));
        }
        Ok(())
    }

    pub(crate) fn check_model_repeat(&self, v: &Value, n: usize, span: Span) -> Result<()> {
        if self.model_budget.get().is_some()
            && cost(v).is_none_or(|size| size.saturating_mul(n) > VALUE - NODE)
        {
            return Err(exhausted(span));
        }
        Ok(())
    }

    pub(crate) fn check_model_string(
        &self,
        op: strings::Op,
        args: &[Value],
        span: Span,
    ) -> Result<()> {
        if self.model_budget.get().is_none() {
            return Ok(());
        }
        // Preflight expanding operations before allocating the output. Use
        // the same per-value and per-element accounting as cost().
        use strings::Op;
        let size = match (op, args) {
            (Op::StrSplit, [Value::String(s), Value::String(sep)]) => {
                let (parts, bytes) = if sep.is_empty() {
                    (s.chars().count(), s.len())
                } else {
                    let matches = s.matches(sep).count();
                    (matches + 1, s.len() - matches * sep.len())
                };
                parts.saturating_mul(NODE).saturating_add(bytes)
            }
            (Op::StrJoin, [Value::Array(items), Value::String(sep)]) => {
                let separators = items.len().saturating_sub(1).saturating_mul(sep.len());
                items.iter().fold(separators, |size, part| {
                    let Value::String(text) = part else {
                        unreachable!("checked string array")
                    };
                    size.saturating_add(text.len())
                })
            }
            (Op::Concat, [Value::String(a), Value::String(b)]) => a.len().saturating_add(b.len()),
            (Op::BytesConcat, [Value::Bytes(a), Value::Bytes(b)]) => {
                a.len().saturating_add(b.len())
            }
            (Op::StrReplace, [Value::String(s), Value::String(from), Value::String(to)])
                if !from.is_empty() && from.len() < to.len() =>
            {
                s.len().saturating_add(
                    s.matches(from)
                        .count()
                        .saturating_mul(to.len() - from.len()),
                )
            }
            _ => 0,
        };
        if size > VALUE - NODE {
            return Err(exhausted(span));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preflight_counts_split_elements_and_joined_bytes_before_allocation() {
        let m = compile("").unwrap();
        m.model_budget.set(Some(CALL));
        let at = Span { start: 0, end: 0 };
        let empty = Value::String(String::new());
        let colon = Value::String(":".into());
        let x = Value::String("x".repeat(25_000));
        let chars = [x, empty.clone()];
        let fields = [Value::String(":".repeat(25_000)), colon.clone()];
        let strings = Value::Array(vec![Value::String("x".repeat(600_000)); 3]);
        let join = [strings.clone(), Value::String("-".repeat(200_000))];
        for (op, args) in [
            (strings::Op::StrSplit, &chars),
            (strings::Op::StrSplit, &fields),
            (strings::Op::StrJoin, &join),
        ] {
            assert_eq!(
                m.check_model_string(op, args, at).unwrap_err().code,
                EXHAUSTED
            );
        }
        m.check_model_string(strings::Op::StrJoin, &[strings, colon.clone()], at)
            .unwrap();
        // Non-ASCII characters count once. Separators don't allocate parts
        // for bytes inside a multibyte character.
        m.check_model_string(
            strings::Op::StrSplit,
            &[Value::String("海".repeat(20_000)), empty],
            at,
        )
        .unwrap();
        m.check_model_string(
            strings::Op::StrSplit,
            &[Value::String("x".repeat(VALUE - NODE * 2)), colon],
            at,
        )
        .unwrap();
    }
}
