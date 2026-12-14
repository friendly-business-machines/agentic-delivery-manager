//! A stop fence shared by polling and durable activation acceptance.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub(crate) const STOPPED: &str = "foreground controller is stopping";

#[derive(Default)]
struct State {
    requested: AtomicBool,
    acceptance: Mutex<()>,
}

/// Cloneable session-local stop authority. Unlike a raw flag, stopping and
/// activation commits share one serialization point. An already-committing
/// transaction finishes before `request_stop` returns; later acceptance rolls back.
/// This fence is not a native quiescence or clean-shutdown acknowledgement.
#[derive(Clone, Default)]
pub struct StopHandle(Arc<State>);
impl StopHandle {
    pub fn request_stop(&self) {
        let _guard = self.0.acceptance.lock().unwrap_or_else(|e| e.into_inner());
        self.0.requested.store(true, Ordering::SeqCst);
    }
    pub fn is_requested(&self) -> bool {
        self.0.requested.load(Ordering::SeqCst)
    }
    pub(crate) fn flag(&self) -> &AtomicBool {
        &self.0.requested
    }
    pub(crate) fn commit<T>(
        &self,
        commit: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let _guard = self
            .0
            .acceptance
            .lock()
            .map_err(|_| "activation stop fence is poisoned")?;
        if self.is_requested() {
            return Err(STOPPED.into());
        }
        commit()
    }
}
