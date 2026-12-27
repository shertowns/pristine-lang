//! Model the single-page ordered store API, including uncertain commit results.
use super::*;

impl Module {
    pub(crate) fn model_ordered(&self, args: &[Value], ty: Type) -> Value {
        use Value::*;
        let mut services = self.model_services.borrow_mut();
        let err = |why: &str| self.service_error(ty, why);
        let valid = |key: &str| (1..=50).contains(&key.len());
        let value = match args {
            [String(name), String(key), Int(score), Bool(low)] => {
                if !valid(name) || !valid(key) {
                    return err("invalid ordered store or key");
                }
                if let Some(why) = services.faults.before_write() {
                    return err(why);
                }
                let store = services.ordered.entry(name.clone()).or_default();
                if let Some(old) =
                    store
                        .get(key)
                        .filter(|old| if *low { *old <= score } else { *old >= score })
                {
                    Int(*old)
                } else {
                    store.insert(key.clone(), *score);
                    if let Some(why) = services.faults.committed() {
                        return err(why);
                    }
                    Int(*score)
                }
            }
            [String(name), Bool(low), Int(limit)] => {
                if !valid(name) || !(1..=100).contains(limit) {
                    return err("invalid ordered store or page size");
                }
                if let Some(why) = services.faults.before_read() {
                    return err(why);
                }
                let Some(Applied::Result(rows, _)) = Applied::of(ty, &self.applied) else {
                    unreachable!()
                };
                let Some(Applied::Array(row)) = Applied::of(rows, &self.applied) else {
                    unreachable!()
                };
                let mut scores = services
                    .ordered
                    .entry(name.clone())
                    .or_default()
                    .iter()
                    .collect::<Vec<_>>();
                scores.sort_by(|(a, x), (b, y)| {
                    (if *low { x.cmp(y) } else { y.cmp(x) }).then_with(|| a.cmp(b))
                });
                Array(
                    scores
                        .into_iter()
                        .take(*limit as usize)
                        .map(|(key, score)| {
                            self.tuple_value(row, vec![String(key.clone()), Int(*score)])
                        })
                        .collect(),
                )
            }
            _ => unreachable!("checked ordered store arguments"),
        };
        self.variant_value(ty, "Ok", Some(value))
    }
}
