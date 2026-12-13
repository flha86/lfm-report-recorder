//! Mutex access that keeps working after a crash in another thread.

use std::sync::{Mutex, MutexGuard};

pub trait LockExt<T> {
    /// Like `lock().unwrap()`, but without a follow-up crash if another thread panicked while
    /// holding the lock (the data is still usable then).
    fn lock_ok(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn lock_ok(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}
