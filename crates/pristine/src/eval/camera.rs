//! Deterministic reference host for the client camera override.
use super::*;
use crate::spatial::Pose;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct ModelCamera(Rc<RefCell<(String, Pose)>>);
impl ModelCamera {
    pub fn new(mode: &str, pose: Pose) -> Self {
        Self(Rc::new(RefCell::new((mode.to_owned(), pose))))
    }
    pub fn snapshot(&self) -> (String, Pose) {
        self.0.borrow().clone()
    }
    fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Default)]
pub(super) struct Sessions {
    pub(super) current: Option<ModelCamera>,
    layers: BTreeMap<usize, Option<Pose>>,
    baseline: Option<(ModelCamera, (String, Pose))>,
}

impl Sessions {
    pub(super) fn insert(&mut self, id: usize) {
        self.layers.insert(id, None);
    }
    fn restore(&mut self) {
        if let Some((camera, state)) = self.baseline.take() {
            *camera.0.borrow_mut() = state;
        }
    }
    fn top(&self, id: usize) -> bool {
        self.layers.keys().next_back() == Some(&id)
    }
    pub(super) fn sample(&mut self, id: usize) -> Option<ModelCamera> {
        if !self.top(id) {
            return None;
        }
        if self
            .baseline
            .as_ref()
            .is_some_and(|(saved, _)| !self.current.as_ref().is_some_and(|now| now.same(saved)))
        {
            self.restore();
        }
        self.current.clone()
    }
    fn show(&mut self, pose: Option<Pose>) {
        let Some(camera) = self.current.clone() else {
            self.restore();
            return;
        };
        let Some(pose) = pose else {
            self.restore();
            return;
        };
        if self
            .baseline
            .as_ref()
            .is_some_and(|(saved, _)| !camera.same(saved))
        {
            self.restore();
        }
        self.baseline
            .get_or_insert_with(|| (camera.clone(), camera.snapshot()));
        *camera.0.borrow_mut() = ("Scriptable".into(), pose);
    }
    pub(super) fn apply(&mut self, id: usize, camera: &ModelCamera, pose: Pose) {
        if self.top(id) && self.current.as_ref().is_some_and(|now| now.same(camera)) {
            self.layers.insert(id, Some(pose));
            self.show(Some(pose));
        }
    }
    pub(super) fn remove(&mut self, id: usize) {
        let was_top = self.top(id);
        self.layers.remove(&id);
        if was_top {
            self.show(self.layers.values().next_back().copied().flatten());
        }
    }
}

impl Module {
    pub fn set_model_camera(&self, camera: Option<ModelCamera>) {
        self.player_handlers.borrow_mut().camera.current = camera;
    }
}
