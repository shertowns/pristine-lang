//! Deterministic engine tree for reference evaluation. Lookup observes the
//! current tree immediately. The engine host controls real suspension.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

#[derive(Clone, Debug)]
pub struct ModelInstance(Arc<Node>);

#[derive(Debug)]
struct Node {
    class: String,
    name: RwLock<String>,
    children: Vec<ModelInstance>,
    playing: bool,
    archivable: bool,
    disposed: AtomicBool,
    owned: bool,
}

impl PartialEq for ModelInstance {
    fn eq(&self, rhs: &Self) -> bool {
        Arc::ptr_eq(&self.0, &rhs.0)
    }
}

impl ModelInstance {
    pub fn new(
        class: &str,
        name: &str,
        children: Vec<Self>,
        playing: bool,
        archivable: bool,
    ) -> Self {
        Self(Arc::new(Node {
            class: class.into(),
            name: RwLock::new(name.into()),
            children,
            playing,
            archivable,
            disposed: AtomicBool::new(false),
            owned: false,
        }))
    }

    pub(crate) fn valid(&self, class: HandleClass) -> bool {
        !self.0.disposed.load(Ordering::Relaxed)
            && !self.0.owned
            && matches!(self.0.class.as_str(), "Folder" | "AudioPlayer")
            && (class == HandleClass::Instance || self.0.class == class.name())
    }

    fn clone_owned(&self) -> Self {
        let copy = Node {
            class: self.0.class.clone(),
            name: RwLock::new(self.0.name.read().unwrap().clone()),
            children: self.0.children.clone(),
            playing: self.0.playing,
            archivable: self.0.archivable,
            owned: true,
            disposed: AtomicBool::new(false),
        };
        Self(Arc::new(copy))
    }
}

impl Module {
    pub(crate) fn model_operation(
        &self,
        op: engine::Operation,
        args: &[Value],
        ty: Type,
        span: Span,
    ) -> Result<Value> {
        use engine::Operation::*;
        let [Value::Engine(receiver), rest @ ..] = args else {
            return Err(error("E0301", span, "expected an engine handle"));
        };
        let node = &receiver.0;
        if op == Dispose {
            if !node.owned || node.disposed.swap(true, Ordering::Relaxed) {
                return Err(error("E0301", span, "invalid clone owner"));
            }
            return Ok(Value::Bool(true));
        }
        let class = if op == IsPlaying {
            HandleClass::AudioPlayer
        } else {
            HandleClass::Instance
        };
        if !receiver.valid(class) {
            return Err(error("E0301", span, "invalid or protected engine receiver"));
        }
        Ok(match op {
            WaitForChild => {
                let [Value::String(name), Value::Number(timeout)] = rest else {
                    unreachable!()
                };
                if !timeout.is_finite() || *timeout <= 0.0 {
                    return Err(error("E0301", span, "timeout must be finite and positive"));
                }
                let child = node
                    .children
                    .iter()
                    .find(|child| *child.0.name.read().unwrap() == *name)
                    .filter(|child| child.valid(HandleClass::Instance));
                self.option_value(ty, child.cloned().map(Value::Engine))
            }
            Clone => self.option_value(
                ty,
                node.archivable
                    .then(|| Value::Engine(receiver.clone_owned())),
            ),
            AsInstance => args[0].clone(),
            Name => Value::String(node.name.read().unwrap().clone()),
            SetName => {
                let [Value::String(name)] = rest else {
                    unreachable!()
                };
                node.name.write().unwrap().clone_from(name);
                Value::Unit
            }
            ClassName => Value::String(node.class.clone()),
            IsAudioPlayer => Value::Bool(node.class == "AudioPlayer"),
            IsPlaying => Value::Bool(node.playing),
            SetIsPlaying | SetClassName | Dispose => unreachable!(),
        })
    }
}
