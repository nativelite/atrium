//! The helper programs atrium runs for itself: `git`, a done check's shell, a
//! codex probe. Never a pane's program, which gets a pseudo-terminal (`pty`).
//!
//! On Windows a console program started by a process that has no console is
//! given a new one, window and all. atrium has none when it runs headless under
//! a service manager or a job runner, or was started detached, so every helper
//! put a terminal window on the desktop for as long as it ran. A helper's
//! console therefore never has a window, whether atrium has a console or not.

use std::ffi::OsStr;
use std::process::Command;

/// `CREATE_NO_WINDOW`: a console of its own, with no window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A [`Command`] for a helper whose output atrium reads or drops: as
/// `Command::new`, and on Windows it never opens a window. Redirect its
/// streams; what it writes to a console nobody sees.
pub fn helper(program: impl AsRef<OsStr>) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut, reason = "only Windows sets flags"))]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[cfg(windows)]
#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleCP() -> u32;
        fn GetConsoleWindow() -> *mut c_void;
    }
    #[link(name = "user32")]
    extern "system" {
        fn IsWindowVisible(window: *mut c_void) -> i32;
    }

    const STAGE: &str = "ATRIUM_TEST_PROC_STAGE";
    const DETACHED_PROCESS: u32 = 0x0000_0008;

    /// This test again in `cmd`, a process made for this binary; its exit code.
    fn again(mut cmd: Command, stage: &str) -> Option<i32> {
        cmd.args([
            "--exact",
            "proc::tests::a_helper_of_an_atrium_with_no_console_opens_no_window",
        ])
        .env(STAGE, stage)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .code()
    }

    /// Three processes, each this binary: the test starts one with no console
    /// (a headless atrium under a service manager), which starts a helper,
    /// which says what console it got.
    #[test]
    fn a_helper_of_an_atrium_with_no_console_opens_no_window() {
        let exe = std::env::current_exe().unwrap();
        match std::env::var(STAGE).as_deref() {
            Ok("atrium") => {
                // SAFETY: no arguments.
                if unsafe { GetConsoleCP() } != 0 {
                    std::process::exit(40);
                }
                std::process::exit(again(helper(exe), "helper").unwrap_or(41));
            }
            Ok("helper") => {
                // SAFETY: no arguments; a null window is not asked about.
                let (console, visible) = unsafe {
                    let window = GetConsoleWindow();
                    let visible = !window.is_null() && IsWindowVisible(window) != 0;
                    (GetConsoleCP() != 0, visible)
                };
                std::process::exit(match (console, visible) {
                    (true, false) => 42,
                    (true, true) => 43,
                    (false, _) => 44,
                });
            }
            _ => {
                let mut atrium = Command::new(exe);
                atrium.creation_flags(DETACHED_PROCESS);
                // 42: a console, and no window. 43: a window on the desktop.
                assert_eq!(again(atrium, "atrium"), Some(42));
            }
        }
    }
}
