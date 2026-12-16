//! How long a launch takes to its first drawn frame, for the log.
//!
//! `begin` is called first thing in `main`; each later phase is measured from
//! there. The phases go to the log at debug level (`--verbose`), and the
//! first frame at info level, so every bug report carries the launch time.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();
static FIRST_FRAME: AtomicBool = AtomicBool::new(false);

/// Marks the start of the process. Only the first call counts.
pub fn begin() {
    START.get_or_init(Instant::now);
}

/// Time since [`begin`], or zero when it was never called.
pub fn elapsed() -> Duration {
    START.get().map_or(Duration::ZERO, Instant::elapsed)
}

/// Logs that a phase of the launch is done.
pub fn mark(phase: &str) {
    log::debug!("startup: {phase} after {} ms", elapsed().as_millis());
}

/// Logs the first drawn frame, once per process. Returns whether this call
/// was the first.
pub fn first_frame() -> bool {
    if FIRST_FRAME.swap(true, Ordering::Relaxed) {
        return false;
    }
    log::info!("first frame after {} ms", elapsed().as_millis());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_frame_is_reported() {
        begin();
        // Another test in this process may have drawn first; either way a
        // later frame is never reported again.
        first_frame();
        assert!(!first_frame(), "a later frame is not the first");
    }

    #[test]
    fn time_runs_from_the_first_begin() {
        begin();
        let before = elapsed();
        begin();
        assert!(elapsed() >= before, "a second begin does not restart it");
    }
}
