//! Termination-signal disposition — so a terminal that goes away does not
//! orphan the agents.
//!
//! atrium already tears its panes down correctly: when the event loop exits, it
//! kills every pane's pty. The problem was that only a *graceful* exit reached
//! that code. A closed terminal window sends `SIGHUP`, whose default action
//! terminates the process outright — the loop never unwinds, the teardown never
//! runs, and every hosted agent is reparented to `init` and keeps running.
//!
//! Observed live on macOS 26.6.2: ten Claude agents still resident, 1.5 GB, 19
//! minutes after the operator closed the window. Invisible, and billable.
//!
//! The fix is deliberately minimal. The handler does exactly one thing — a
//! relaxed atomic store — which is async-signal-safe; it emphatically does not
//! allocate, lock, or write to the terminal. The event loop polls stdin on a
//! 20 ms timeout, so it observes the flag almost immediately and then leaves
//! through its **normal** path, meaning the existing teardown does the work. No
//! second cleanup path to keep in sync with the first.

use std::sync::atomic::{AtomicBool, Ordering};

/// Set from the signal handler; read by the event loop.
static TERMINATING: AtomicBool = AtomicBool::new(false);

/// Has a termination signal arrived? The event loop breaks when this is true.
pub fn terminating() -> bool {
    TERMINATING.load(Ordering::Relaxed)
}

/// Install handlers for the signals that mean "the session is over".
///
/// Idempotent, and safe to call before the terminal is put in raw mode.
///
/// A `SIGHUP` that was already ignored (`nohup`) does not end the session: that
/// is what the person who started it asked for.
pub fn install() {
    sys::install();
}

#[cfg(unix)]
mod sys {
    use super::{Ordering, TERMINATING};

    /// Controlling terminal went away — a closed window or tab. This is the one
    /// that bit us.
    const SIGHUP: i32 = 1;
    /// Interrupt. In raw mode `ISIG` is off, so Ctrl+C reaches the focused pane
    /// as a byte and never becomes a signal here; this covers an interrupt sent
    /// from outside (`kill -INT`).
    const SIGINT: i32 = 2;
    /// Polite termination — what `kill` sends by default.
    const SIGTERM: i32 = 15;

    extern "C" {
        /// `sighandler_t signal(int signum, sighandler_t handler)`. Both the
        /// handler and the return are function pointers, carried as `usize`.
        fn signal(signum: i32, handler: usize) -> usize;
    }

    /// The whole handler: one relaxed store. Nothing here allocates, locks, or
    /// touches the terminal, so it is safe in async-signal context.
    extern "C" fn on_term(_signum: i32) {
        TERMINATING.store(true, Ordering::Relaxed);
    }

    /// Stands in for an inherited `SIG_IGN`: atrium disregards the signal, and,
    /// unlike `SIG_IGN`, a handler is reset to the default by `exec`, so panes
    /// still die when their own terminal hangs up.
    extern "C" fn on_ignored(_signum: i32) {}

    /// `SIG_IGN` is `(void *) 1`.
    const SIG_IGN: usize = 1;

    /// `signal()` reports failure as `SIG_ERR`, which is `(void *) -1`.
    const SIG_ERR: usize = usize::MAX;

    pub fn install() {
        let term = on_term as extern "C" fn(i32) as usize;
        let ignored = on_ignored as extern "C" fn(i32) as usize;
        for sig in [SIGHUP, SIGINT, SIGTERM] {
            let mut h = term;
            if sig == SIGHUP {
                // `signal()` only reports the old disposition by replacing it.
                // SAFETY: setting a disposition to SIG_IGN.
                let before = unsafe { signal(sig, SIG_IGN) };
                // `ignored`: an earlier `install()` already found it ignored.
                if before == SIG_IGN || before == ignored {
                    h = ignored;
                }
            }
            // SAFETY: both handlers are async-signal-safe: one stores to a
            // static atomic, the other does nothing.
            let prev = unsafe { signal(sig, h) };
            if prev == SIG_ERR {
                // Do not swallow this. A failed install leaves the disposition at
                // SIG_DFL, so the process dies where it stands and every agent is
                // orphaned — silently reintroducing the exact bug this module
                // exists to fix. Warn on stderr: `install()` runs at the top of
                // main, before raw mode, so the line is readable.
                eprintln!(
                    "atrium: warning: could not install a handler for signal {sig}; \
                     agents may survive if this session is terminated"
                );
            }
        }
    }
}

#[cfg(not(unix))]
mod sys {
    /// Windows has no SIGHUP, and console-close notification arrives through
    /// `SetConsoleCtrlHandler` instead. The durable answer there is a Job
    /// Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, which the kernel
    /// honours however the process dies — a stronger guarantee than this, and
    /// tracked separately. No-op until then; Windows teardown is unchanged.
    pub fn install() {}
}
