//! A plugin's state, shared between the plugin and its handlers.

use std::sync::{Arc, Mutex};

/// `Arc<Mutex<P>>` with a closure accessor. Every call happens on the sim
/// thread, so the lock is never contended.
pub struct Shared<P>(Arc<Mutex<P>>);

impl<P> Clone for Shared<P> {
    fn clone(&self) -> Self {
        Shared(Arc::clone(&self.0))
    }
}

impl<P> Shared<P> {
    pub fn new(value: P) -> Self {
        Shared(Arc::new(Mutex::new(value)))
    }

    /// Runs `f` on the state. A poisoned lock is read anyway: a handler that
    /// panicked has not left the state in a form the next call cannot use.
    pub fn with<R>(&self, f: impl FnOnce(&mut P) -> R) -> R {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }
}
