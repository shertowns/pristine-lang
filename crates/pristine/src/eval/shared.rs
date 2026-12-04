use super::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Atom {
    pub(super) ty: Type,
    pub(super) module: Arc<()>,
    value: Rc<RefCell<Value>>,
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
        })
    }

    pub(super) fn empty_set(&self, ty: Type) -> Value {
        Value::Set(Set {
            ty,
            module: self.identity.clone(),
            items: Rc::default(),
        })
    }

    async fn transform(&self, transform: &Expr, value: Value, env: &Env) -> Eval<Value> {
        if let ExprKind::InoutTransform(name) = &transform.kind {
            let function = self
                .functions
                .iter()
                .find(|f| f.name.text == name.text)
                .expect("checked function");
            let slot = Slot::new(value);
            let mut frame = env.callee();
            frame
                .slots
                .insert(function.params[0].0.text.clone(), slot.clone());
            self.call_env(function, frame).await?;
            return Ok(slot.read());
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
                let next = if op.text == "update" {
                    let before = atom.value.borrow().clone();
                    self.transform(&args[0], before, env).await?
                } else {
                    self.eval(&args[0], env).await?
                };
                atom.value.replace(next);
                Ok(Value::Unit)
            }
            Value::Set(mut set) => {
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
