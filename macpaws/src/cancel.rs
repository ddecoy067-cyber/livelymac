//! One flag that says "stop the line that is running".
//!
//! The command panel runs a line on a worker thread. The user can stop it from
//! the panel, which sets this flag; the worker checks it between commands, and
//! the shell and plugin runners check it while they wait for a child. Anything
//! still blocked in a system call ends when that call does, and the panel no
//! longer waits for it.

use std::sync::atomic::{AtomicBool, Ordering};

static CANCELLED: AtomicBool = AtomicBool::new(false);

/// Clears the flag before a new line starts.
pub fn reset() {
    CANCELLED.store(false, Ordering::SeqCst);
}

/// Asks the running line to stop.
pub fn request() {
    CANCELLED.store(true, Ordering::SeqCst);
}

/// True once the running line has been asked to stop.
pub fn requested() -> bool {
    CANCELLED.load(Ordering::SeqCst)
}
