//! Mutex-Zugriff, der nach einem Absturz in einem anderen Thread weiterarbeitet.

use std::sync::{Mutex, MutexGuard};

pub trait LockExt<T> {
    /// Wie `lock().unwrap()`, aber ohne Folgeabsturz, falls ein anderer Thread beim Halten
    /// der Sperre abgestürzt ist (die Daten sind dann trotzdem brauchbar).
    fn lock_ok(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn lock_ok(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}
