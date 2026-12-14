use super::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Atom {
    pub(super) ty: Type,
    pub(super) module: Arc<()>,
    value: Rc<RefCell<Value>>,
    #[cfg(test)]
    publications: Rc<std::cell::Cell<usize>>,
}
impl Atom {
    fn publish(&self, next: Value) {
        self.value.replace(next);
        #[cfg(test)]
        self.publications.set(self.publications.get() + 1);
    }
}
impl PartialEq for Atom {
    fn eq(&self, rhs: &Self) -> bool {
        Rc::ptr_eq(&self.value, &rhs.value)
    }
}

#[derive(Clone, Debug)]
pub struct Set {
    pub(super) ty: Type,
    pub(super) module: Arc<()>,
    items: Rc<Vec<Value>>,
}
impl Set {
    pub(crate) fn members(&self) -> &[Value] {
        &self.items
    }
    pub(super) fn len(&self) -> usize {
        self.items.len()
    }
}
impl PartialEq for Set {
    fn eq(&self, rhs: &Self) -> bool {
        self.ty == rhs.ty
            && Arc::ptr_eq(&self.module, &rhs.module)
            && self.len() == rhs.len()
            && self.items.iter().all(|v| rhs.items.contains(v))
    }
}

impl Module {
    pub(super) fn atom(&self, ty: Type, value: Value) -> Value {
        Value::Atom(Atom {
            ty,
            module: self.identity.clone(),
            value: Rc::new(RefCell::new(value)),
            #[cfg(test)]
            publications: Rc::default(),
        })
    }

    pub(super) fn empty_set(&self, ty: Type) -> Value {
        self.set_value(ty, Vec::new())
    }

    pub(crate) fn set_value(&self, ty: Type, items: Vec<Value>) -> Value {
        Value::Set(Set {
            ty,
            module: self.identity.clone(),
            items: Rc::new(items),
        })
    }

    async fn inout_transform(
        &self,
        name: &Name,
        value: Value,
        request: Option<Value>,
        env: &Env,
    ) -> Eval<(Value, Value)> {
        let function = self
            .functions
            .iter()
            .find(|f| f.name.text == name.text)
            .expect("checked inout transformation");
        let draft = Slot::new(value);
        let mut frame = env.callee();
        frame
            .slots
            .insert(function.params[0].0.text.clone(), draft.clone());
        if let Some(request) = request {
            frame.insert(function.params[1].0.text.clone(), request);
        }
        let result = self.call_env(function, frame).await?;
        Ok((draft.read(), result))
    }

    async fn transform(&self, transform: &Expr, value: Value, env: &Env) -> Eval<Value> {
        if let ExprKind::InoutTransform(name) = &transform.kind {
            let (next, _) = self.inout_transform(name, value, None, env).await?;
            return Ok(next);
        }
        let ExprKind::Transform(param, body) = &transform.kind else {
            unreachable!()
        };
        let mut frame = env.clone();
        frame.insert(param.text.clone(), value);
        self.eval(body, &frame).await
    }

    pub(super) async fn shared_method(
        &self,
        base: &Expr,
        op: &Name,
        args: &[Expr],
        env: &Env,
    ) -> Eval<Value> {
        match self.eval(base, env).await? {
            Value::Atom(atom) => {
                if op.text == "get" {
                    return Ok(atom.value.borrow().clone());
                }
                if op.text == "transact" {
                    let ExprKind::InoutTransform(name) = &args[0].kind else {
                        unreachable!()
                    };
                    let request = match args.get(1) {
                        Some(arg) => Some(self.eval(arg, env).await?),
                        None => None,
                    };
                    let snapshot = atom.value.borrow().clone();
                    let (draft, result) =
                        self.inout_transform(name, snapshot, request, env).await?;
                    if matches!(&result, Value::Aggregate(v) if v.tag.as_deref() == Some("Ok")) {
                        atom.publish(draft);
                    }
                    return Ok(result);
                }
                let next = if op.text == "update" {
                    let before = atom.value.borrow().clone();
                    self.transform(&args[0], before, env).await?
                } else {
                    self.eval(&args[0], env).await?
                };
                atom.publish(next);
                Ok(Value::Unit)
            }
            Value::Set(mut set) => {
                if op.text == "len" {
                    return Ok(Value::Int(set.len() as i64));
                }
                if op.text == "filter" {
                    let mut retained = Vec::new();
                    for key in set.items.iter() {
                        if self.transform(&args[0], key.clone(), env).await? == Value::Bool(true) {
                            retained.push(key.clone());
                        }
                    }
                    set.items = Rc::new(retained);
                } else {
                    let item = self.eval(&args[0], env).await?;
                    match op.text.as_str() {
                        "contains" => return Ok(Value::Bool(set.items.contains(&item))),
                        "insert" if !set.items.contains(&item) => {
                            Rc::make_mut(&mut set.items).push(item)
                        }
                        "insert" => (),
                        "remove" => Rc::make_mut(&mut set.items).retain(|v| *v != item),
                        "remove_all" => {
                            let Value::Set(gone) = item else {
                                unreachable!()
                            };
                            Rc::make_mut(&mut set.items).retain(|v| !gone.items.contains(v));
                        }
                        _ => unreachable!(),
                    }
                }
                Ok(Value::Set(set))
            }
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purchase_publications() {
        let module = crate::compile(include_str!(
            "../../tests/fixtures/transactions/purchase.pr"
        ))
        .unwrap();
        let shop = module.run("open_shop", &[]).unwrap();
        let Value::Atom(handle) = &shop else {
            unreachable!()
        };
        let snapshot = || module.run("snapshot", std::slice::from_ref(&shop)).unwrap();
        let buy = |buyer, item, id| {
            module.run(
                "buy",
                &[
                    shop.clone(),
                    Value::Int(buyer),
                    Value::Int(item),
                    Value::Int(id),
                ],
            )
        };
        let before = snapshot();
        let denied = module
            .run("discarded", std::slice::from_ref(&shop))
            .unwrap();
        assert!(denied.to_string().starts_with("Err("));
        assert_eq!(snapshot(), before);
        assert_eq!(handle.publications.get(), 0);
        let panic = buy(2, 10, 5).unwrap_err();
        assert!(panic.message.contains("overflow"), "{panic:?}");
        assert_eq!(snapshot(), before);
        assert_eq!(handle.publications.get(), 0);
        assert_eq!(buy(1, 10, 5).unwrap().to_string(), "Ok(true)");
        assert_eq!(handle.publications.get(), 1);
        let bought = snapshot();
        assert!(buy(1, 10, 5).unwrap().to_string().starts_with("Err("));
        assert_eq!(snapshot(), bought);
        assert_eq!(handle.publications.get(), 1);
        assert_eq!(buy(2, 11, 5).unwrap().to_string(), "Ok(true)");
        assert_eq!(handle.publications.get(), 2);
    }
}
