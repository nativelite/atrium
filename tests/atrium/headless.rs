//! `atrium fleet up <name> --headless`: a session with no terminal on stdin or
//! stdout, read through its ctl endpoint, ending on its last pane's exit or a
//! termination signal through the same teardown an attached session runs.
//!
//! Unlike the other areas, atrium is NOT spawned in a pty here: that is the
//! point. stdin is the null device, stdout and stderr are files the test reads
//! afterwards, and on unix atrium is put in a session of its own first
//! (`setsid`), so it has no controlling terminal either, as under a job runner.

use crate::support::*;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// A two-agent fleet in a temp directory. Each agent is a script that says it
/// is up (a file `up-<name>`), then waits until the test creates
/// `stop-<name>` and exits: so the test decides when each pane ends.
struct Lab {
    dir: PathBuf,
    child: Option<Child>,
}

impl Lab {
    /// `fleet_keys` is a JSON fragment of top-level fleet keys (with its
    /// trailing comma), such as `"allow_ctl": true,`.
    fn new(tag: &str, fleet_keys: &str) -> Lab {
        let dir =
            std::env::temp_dir().join(format!("atrium-headless-e2e-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let agent = |name: &str| -> String {
            let argv: Vec<String> = if cfg!(windows) {
                let script = dir.join("wait.cmd");
                vec![
                    "cmd".into(),
                    "/Q".into(),
                    "/D".into(),
                    "/C".into(),
                    script.to_string_lossy().into_owned(),
                    name.into(),
                ]
            } else {
                let script = dir.join("wait.sh");
                vec![
                    "sh".into(),
                    script.to_string_lossy().into_owned(),
                    name.into(),
                ]
            };
            // `{:?}` of an ASCII path is a JSON string: quotes, `\\` for `\`.
            let cmd: Vec<String> = argv.iter().map(|a| format!("{a:?}")).collect();
            format!(r#"{{ "name": "{name}", "cmd": [{}] }}"#, cmd.join(", "))
        };
        if cfg!(windows) {
            std::fs::write(
                dir.join("wait.cmd"),
                "@echo off\r\n\
                 echo up> \"%~dp0up-%1\"\r\n\
                 :loop\r\n\
                 if exist \"%~dp0stop-%1\" exit /b 0\r\n\
                 ping -n 2 127.0.0.1 >nul\r\n\
                 goto loop\r\n",
            )
            .unwrap();
        } else {
            std::fs::write(
                dir.join("wait.sh"),
                "d=$(dirname \"$0\")\n\
                 echo $$ > \"$d/up-$1\"\n\
                 while [ ! -e \"$d/stop-$1\" ]; do sleep 0.2; done\n",
            )
            .unwrap();
        }
        let fleet = format!(
            r#"{{ "fleets": {{ "test": {{ {fleet_keys} "grid": "1x2", "agents": [
              {}, {}
            ] }} }} }}"#,
            agent("one"),
            agent("two"),
        );
        std::fs::write(dir.join("atrium.fleet.json"), fleet).unwrap();
        Lab { dir, child: None }
    }

    /// The fleet launch, not yet started: no terminal on any of stdin, stdout
    /// or stderr, the developer's own config and session store out of reach,
    /// and nothing inherited that would make this look like a pane of an
    /// atrium the test run happens to be inside.
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_atrium"));
        cmd.args(args)
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(std::fs::File::create(self.dir.join("stdout.log")).unwrap())
            .stderr(std::fs::File::create(self.dir.join("stderr.log")).unwrap())
            .env("ATRIUM_STATE_DIR", self.dir.join("state"))
            .env_remove("ATRIUM_CTL")
            .env_remove("ATRIUM_CTL_SOCKET")
            .env_remove("ATRIUM_PANE")
            .env_remove("ATRIUM_TOKEN");
        for (k, v) in hermetic_env(&self.dir) {
            cmd.env(k, v);
        }
        cmd
    }

    /// Start `atrium fleet up test --headless …` and keep it for the drop.
    fn start(&mut self, cmd: Command) -> u32 {
        self.start_in(cmd, false)
    }

    /// [`start`](Self::start); `own_console` (Windows) gives atrium a console
    /// of its own with no window, for a test run that has none to share.
    fn start_in(&mut self, mut cmd: Command, own_console: bool) -> u32 {
        own_session(&mut cmd, own_console);
        let child = cmd.spawn().unwrap();
        let pid = child.id();
        self.child = Some(child);
        pid
    }

    fn stdout(&self) -> Vec<u8> {
        std::fs::read(self.dir.join("stdout.log")).unwrap_or_default()
    }

    fn stderr(&self) -> String {
        String::from_utf8_lossy(&std::fs::read(self.dir.join("stderr.log")).unwrap_or_default())
            .into_owned()
    }

    fn touch(&self, name: &str) {
        std::fs::write(self.dir.join(name), b"").unwrap();
    }

    /// Wait for atrium to exit by itself and return its code; a session that
    /// outstays `secs` fails the test (and is killed by the drop).
    fn wait_exit(&mut self, secs: u64) -> i32 {
        let end = Instant::now() + Duration::from_secs(secs);
        let child = self.child.as_mut().unwrap();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status.code().unwrap_or(-1);
            }
            assert!(
                Instant::now() < end,
                "the headless session did not end in {secs} s; stderr: {}",
                self.stderr()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn running(&mut self) -> bool {
        matches!(self.child.as_mut().unwrap().try_wait(), Ok(None))
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// On unix, give atrium a session of its own, and so no controlling terminal:
/// what a job runner or a service manager starts a process with. An open of
/// `/dev/tty` then fails, so a session that comes up here opened none.
#[cfg(unix)]
fn own_session(cmd: &mut Command, _own_console: bool) {
    use std::os::unix::process::CommandExt;
    extern "C" {
        fn setsid() -> i32;
    }
    // SAFETY: `setsid` is async-signal-safe and touches nothing the parent
    // shares; it runs in the forked child before exec.
    unsafe {
        cmd.pre_exec(|| {
            if setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// On Windows, a process group of its own, so a Ctrl+Break can be sent to
/// atrium alone (`GenerateConsoleCtrlEvent` addresses a group).
#[cfg(windows)]
fn own_session(cmd: &mut Command, own_console: bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(if own_console {
        CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
    } else {
        CREATE_NEW_PROCESS_GROUP
    });
}

/// `atrium ctl <args> --json` against the session of atrium `pid`, from
/// outside any pane: no token, so reads only. `(succeeded, stdout)`.
fn ctl(pid: u32, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_atrium"))
        .arg("ctl")
        .args(args)
        .arg("--json")
        .env("ATRIUM_CTL", atrium::ipc::address_for(pid))
        .env_remove("ATRIUM_PANE")
        .env_remove("ATRIUM_TOKEN")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// Poll `ctl list` until `want` holds of its reply, or fail with the last one.
fn list_until(lab: &mut Lab, pid: u32, what: &str, want: impl Fn(&str) -> bool) -> String {
    let end = Instant::now() + Duration::from_secs(30);
    let mut last = String::new();
    while Instant::now() < end {
        let (ok, reply) = ctl(pid, &["list"]);
        if ok && want(&reply) {
            return reply;
        }
        last = reply;
        assert!(
            lab.running(),
            "atrium exited while waiting for {what}; stderr: {}",
            lab.stderr()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!(
        "ctl list never showed {what}; last reply: {last:?}; stderr: {}",
        lab.stderr()
    );
}

/// Whether the session of atrium `pid` no longer has an endpoint: one probe
/// that connects nothing (a client's request would wait out its whole
/// deadline for a name that is gone). On unix this is the socket file itself.
fn endpoint_gone(pid: u32) -> bool {
    !nlipc::endpoint_exists(&atrium::ipc::address_for(pid))
}

fn wait_for_file(path: &Path, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn has_role(reply: &str, role: &str) -> bool {
    reply.contains(&format!("\"role\":\"{role}\""))
}

/// The done-signal: a fleet comes up with no terminal anywhere, both panes
/// run, `ctl list` and `ctl status` answer through the endpoint, the session
/// outlives its first pane, and it ends by itself, cleanly, when the last one
/// exits. Nothing was ever written to stdout, and the endpoint is gone.
#[test]
fn a_headless_fleet_runs_with_no_terminal_and_ends_on_its_last_panes_exit() {
    let mut lab = Lab::new("run", r#""allow_ctl": true,"#);
    let cmd = lab.command(&["fleet", "up", "test", "--headless", "--size", "40x120"]);
    let pid = lab.start(cmd);

    // Both agents are in the tree, and both programs really ran.
    let reply = list_until(&mut lab, pid, "both panes", |r| {
        has_role(r, "one") && has_role(r, "two")
    });
    assert!(reply.contains("\"ok\":true"), "{reply}");
    for name in ["up-one", "up-two"] {
        assert!(
            wait_for_file(&lab.dir.join(name), 20),
            "the pane behind {name} never ran; stderr: {}",
            lab.stderr()
        );
    }
    let (ok, status) = ctl(pid, &["status"]);
    assert!(ok && status.contains("\"ok\":true"), "ctl status: {status}");

    // One pane exits: the session goes on with the other.
    lab.touch("stop-one");
    list_until(&mut lab, pid, "pane one gone", |r| {
        !has_role(r, "one") && has_role(r, "two")
    });
    assert!(lab.running(), "the session must outlive its first pane");

    // The last pane exits: the session ends by itself, as a success.
    lab.touch("stop-two");
    assert_eq!(lab.wait_exit(30), 0, "stderr: {}", lab.stderr());

    // No frame, title or mode switch ever reached stdout, a file here.
    assert!(
        lab.stdout().is_empty(),
        "a headless session wrote to stdout: {:?}",
        String::from_utf8_lossy(&lab.stdout())
    );
    // stderr is the log: the banner is there, as plain text.
    let err = lab.stderr();
    assert!(err.contains("test"), "no banner on stderr: {err:?}");
    assert!(
        !err.contains('\x1b'),
        "escape sequences reached the stderr log: {err:?}"
    );
    // The endpoint went with the session (on unix, its socket file).
    assert!(endpoint_gone(pid), "the ctl endpoint outlived its session");
}

/// `--ctl-socket` after the fleet's name binds the session's control plane
/// there, among `fleet up`'s own flags.
#[cfg(unix)]
#[test]
fn fleet_up_binds_the_ctl_socket_named_after_the_fleet() {
    let mut lab = Lab::new("socket", r#""allow_ctl": true,"#);
    // In `/tmp`: a socket address has to stay short.
    let socket = format!("/tmp/atrium-fleet-sock-{}.sock", std::process::id());
    let cmd = lab.command(&["fleet", "up", "test", "--ctl-socket", &socket, "--headless"]);
    lab.start(cmd);
    assert!(
        wait_for_file(std::path::Path::new(&socket), 20),
        "nothing bound at {socket}; stderr: {}",
        lab.stderr()
    );
    for name in ["up-one", "up-two"] {
        assert!(wait_for_file(&lab.dir.join(name), 20), "{name} never ran");
    }
    lab.touch("stop-one");
    lab.touch("stop-two");
    assert_eq!(lab.wait_exit(30), 0, "stderr: {}", lab.stderr());
}

/// With nobody to reach it, a headless session is refused before anything
/// starts: the reason on stderr, a failure exit, and no pane ever ran.
#[test]
fn a_headless_fleet_without_the_control_channel_is_refused() {
    let mut lab = Lab::new("noctl", "");
    let cmd = lab.command(&["fleet", "up", "test", "--headless"]);
    lab.start(cmd);
    assert_ne!(lab.wait_exit(20), 0);
    let err = lab.stderr();
    assert!(
        err.contains("--headless needs the control channel"),
        "{err:?}"
    );
    assert!(!lab.dir.join("up-one").exists(), "a pane ran anyway");
}

/// And with nobody to press Enter, the launch must have been approved in
/// advance (`ATRIUM_YES`): its absence is a refusal with the reason, not a
/// read of stdin and not a silent yes.
#[test]
fn a_headless_fleet_nobody_approved_is_refused() {
    let mut lab = Lab::new("noyes", "");
    let mut cmd = lab.command(&["fleet", "up", "test", "--headless", "--allow-ctl"]);
    cmd.env_remove("ATRIUM_YES");
    lab.start(cmd);
    assert_ne!(lab.wait_exit(20), 0);
    let err = lab.stderr();
    assert!(err.contains("ATRIUM_YES"), "{err:?}");
    assert!(!lab.dir.join("up-one").exists(), "a pane ran anyway");
}

/// Full bypass is confirmed by a person typing `y`, and `ATRIUM_YES` never
/// stands in for that. Headless has nobody to type it, so a `skip` posture is
/// refused whether it comes from the flag or from the fleet file, with
/// `ATRIUM_YES` set, and no pane runs.
#[test]
fn a_headless_fleet_at_the_skip_posture_is_refused() {
    let mut lab = Lab::new("skipflag", r#""allow_ctl": true,"#);
    let cmd = lab.command(&["fleet", "up", "test", "--headless", "--trust", "skip"]);
    lab.start(cmd);
    assert_ne!(lab.wait_exit(20), 0);
    let err = lab.stderr();
    assert!(err.contains("cannot run at the skip posture"), "{err:?}");
    assert!(!lab.dir.join("up-one").exists(), "a pane ran anyway");

    let mut lab = Lab::new("skipfile", r#""allow_ctl": true, "trust": "skip","#);
    let cmd = lab.command(&["fleet", "up", "test", "--headless"]);
    lab.start(cmd);
    assert_ne!(lab.wait_exit(20), 0);
    let err = lab.stderr();
    assert!(err.contains("cannot run at the skip posture"), "{err:?}");
    assert!(!lab.dir.join("up-one").exists(), "a pane ran anyway");
}

/// A size that cannot be is a usage error, before the fleet file is read.
#[test]
fn a_headless_size_that_cannot_be_is_a_usage_error() {
    let mut lab = Lab::new("size", r#""allow_ctl": true,"#);
    let cmd = lab.command(&["fleet", "up", "test", "--headless", "--size", "0x0"]);
    lab.start(cmd);
    assert_ne!(lab.wait_exit(20), 0);
    assert!(lab.stderr().contains("<rows>x<cols>"), "{:?}", lab.stderr());
}

/// SIGTERM ends a headless session through the teardown: a success exit, the
/// panes' processes gone, the socket file removed. (unix; not run on the
/// Windows host this was written on.)
#[cfg(unix)]
#[test]
fn sigterm_ends_a_headless_fleet_through_the_teardown() {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGTERM: i32 = 15;
    let mut lab = Lab::new("term", r#""allow_ctl": true,"#);
    let cmd = lab.command(&["fleet", "up", "test", "--headless"]);
    let pid = lab.start(cmd);
    list_until(&mut lab, pid, "both panes", |r| {
        has_role(r, "one") && has_role(r, "two")
    });
    let pane_pids: Vec<i32> = ["up-one", "up-two"]
        .iter()
        .map(|name| {
            let path = lab.dir.join(name);
            assert!(wait_for_file(&path, 20), "{name} never ran");
            // The file exists before its line is complete: read until it parses.
            let end = Instant::now() + Duration::from_secs(5);
            loop {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                if let Ok(pid) = text.trim().parse::<i32>() {
                    break pid;
                }
                assert!(Instant::now() < end, "{name} holds no pid: {text:?}");
                std::thread::sleep(Duration::from_millis(20));
            }
        })
        .collect();

    // SAFETY: a signal to a process this test started.
    assert_eq!(unsafe { kill(pid as i32, SIGTERM) }, 0);
    assert_eq!(lab.wait_exit(30), 0, "stderr: {}", lab.stderr());

    for pane in pane_pids {
        let end = Instant::now() + Duration::from_secs(10);
        // SAFETY: signal 0 only asks whether the process exists.
        while unsafe { kill(pane, 0) } == 0 {
            assert!(
                Instant::now() < end,
                "pane process {pane} outlived the session"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    assert!(endpoint_gone(pid), "the ctl socket file was left behind");
    assert!(lab.stdout().is_empty());
}

/// Start a headless fleet with `SIGHUP` ignored (as `nohup` leaves it) or at
/// its default, whatever the test run itself inherited. The session, and the
/// pid of the program in pane `one`.
#[cfg(unix)]
fn start_with_sighup(tag: &str, ignored: bool) -> (Lab, u32, i32) {
    use std::os::unix::process::CommandExt;
    extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
    }
    const SIGHUP: i32 = 1;
    let mut lab = Lab::new(tag, r#""allow_ctl": true,"#);
    let mut cmd = lab.command(&["fleet", "up", "test", "--headless"]);
    let handler = usize::from(ignored); // SIG_IGN is 1, SIG_DFL 0.
                                        // SAFETY: `signal` is async-signal-safe; it runs in the forked child.
    unsafe {
        cmd.pre_exec(move || {
            signal(SIGHUP, handler);
            Ok(())
        });
    }
    let pid = lab.start(cmd);
    list_until(&mut lab, pid, "both panes", |r| {
        has_role(r, "one") && has_role(r, "two")
    });
    let path = lab.dir.join("up-one");
    let end = Instant::now() + Duration::from_secs(20);
    let pane = loop {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if let Ok(pane) = text.trim().parse::<i32>() {
            break pane;
        }
        assert!(Instant::now() < end, "pane one holds no pid: {text:?}");
        std::thread::sleep(Duration::from_millis(20));
    };
    (lab, pid, pane)
}

#[cfg(unix)]
fn hang_up(pid: i32) {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGHUP: i32 = 1;
    // SAFETY: a signal to a process this test started.
    assert_eq!(unsafe { kill(pid, SIGHUP) }, 0);
}

/// Under `nohup` a headless session outlives a `SIGHUP`. Its panes do not
/// inherit the ignored signal: one that is hung up still ends.
#[cfg(unix)]
#[test]
fn a_sighup_ignored_at_start_does_not_end_a_headless_fleet() {
    let (mut lab, pid, pane) = start_with_sighup("nohup", true);
    hang_up(pid as i32);
    // Long enough for the event loop to have seen it and torn down.
    std::thread::sleep(Duration::from_secs(1));
    assert!(lab.running(), "SIGHUP ended it; stderr: {}", lab.stderr());
    let (ok, reply) = ctl(pid, &["list"]);
    assert!(ok && has_role(&reply, "one"), "{reply}");

    hang_up(pane);
    list_until(&mut lab, pid, "pane one gone", |r| {
        !has_role(r, "one") && has_role(r, "two")
    });
    lab.touch("stop-two");
    assert_eq!(lab.wait_exit(30), 0, "stderr: {}", lab.stderr());
}

/// And without `nohup` a `SIGHUP` still ends it through the teardown.
#[cfg(unix)]
#[test]
fn sighup_ends_a_headless_fleet_through_the_teardown() {
    let (mut lab, pid, _) = start_with_sighup("hup", false);
    hang_up(pid as i32);
    assert_eq!(lab.wait_exit(30), 0, "stderr: {}", lab.stderr());
    assert!(endpoint_gone(pid), "the ctl socket file was left behind");
}

/// Ctrl+Break in a headless session's console ends it through the teardown
/// rather than where it stands: a success exit (the default handler's is
/// `STATUS_CONTROL_C_EXIT`), both panes' programs gone, the endpoint gone.
///
/// The event needs a console atrium and the sender share. A test run started
/// from a terminal has one, and atrium inherits it. A run with none (an agent
/// harness) gives atrium a windowless console of its own and attaches to it
/// for the moment of the send.
#[cfg(windows)]
#[test]
fn ctrl_break_ends_a_headless_fleet_through_the_teardown() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
        fn GetConsoleCP() -> u32;
        fn AttachConsole(pid: u32) -> i32;
        fn FreeConsole() -> i32;
    }
    const CTRL_BREAK_EVENT: u32 = 1;
    // SAFETY: no arguments; the console's code page, or 0 with no console
    // (a console need not have a window, so its window is not the question).
    let shared = unsafe { GetConsoleCP() } != 0;
    let mut lab = Lab::new("break", r#""allow_ctl": true,"#);
    let cmd = lab.command(&["fleet", "up", "test", "--headless"]);
    let pid = lab.start_in(cmd, !shared);
    list_until(&mut lab, pid, "both panes", |r| {
        has_role(r, "one") && has_role(r, "two")
    });
    for name in ["up-one", "up-two"] {
        assert!(wait_for_file(&lab.dir.join(name), 20), "{name} never ran");
    }

    if !shared {
        // SAFETY: joins the console of the process this test started.
        let attached = unsafe { AttachConsole(pid) };
        assert_ne!(
            attached,
            0,
            "could not attach to atrium's console: {}",
            std::io::Error::last_os_error()
        );
    }
    // SAFETY: an event for the process group this test created (`own_session`),
    // which this process is not in.
    let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) };
    let send_error = std::io::Error::last_os_error();
    if !shared {
        // SAFETY: leaves the console attached just above.
        unsafe { FreeConsole() };
    }
    assert_ne!(sent, 0, "could not send Ctrl+Break: {send_error}");

    assert_eq!(lab.wait_exit(30), 0, "stderr: {}", lab.stderr());
    assert!(endpoint_gone(pid), "the ctl endpoint outlived its session");
    assert!(lab.stdout().is_empty());
    // The panes went with it: a waiting script would answer a stop file by
    // exiting, a dead one cannot take the marker away.
    lab.touch("stop-one");
    lab.touch("stop-two");
}

/// An agent that stops for permission with no terminal to show it on: an operator
/// reads the prompt and answers it, and the answer is not taken for the next one.
#[cfg(unix)]
#[test]
fn an_operator_answers_an_agents_prompt_in_a_headless_fleet() {
    use std::os::unix::fs::PermissionsExt;
    let mut lab = Lab::new("press", "");
    let file = |name: &str, text: String, mode: u32| {
        let path = lab.dir.join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path.to_string_lossy().into_owned()
    };
    // Two prompts, one after the other; each key it reads is kept.
    let claude = file(
        "claude",
        "#!/bin/sh\nd=$(dirname \"$0\")\n\"$ATRIUM_TEST_EXE\" ctl report status=working\nstty -icanon -echo\nfor what in 'Run ls?' 'Run rm?'; do\n\
         printf '\\033[2J\\033[H%s\\n 1. Yes\\n 2. No\\n\\n Esc to cancel\\n' \"$what\"\n\
         dd bs=1 count=1 2>/dev/null >> \"$d/keys\"\ndone\n"
            .to_string(),
        0o755,
    );
    let token = "0123456789abcdef0123456789abcdef";
    let ops = file(
        "ops.json",
        format!(
            r#"{{"operators":[{{"name":"desk","token":"{token}","verbs":["screen","press"]}}]}}"#
        ),
        0o600,
    );
    let agents = format!(r#"[{{"name":"dev","cmd":[{claude:?}]}}]"#);
    let fleet = format!(
        r#"{{"fleets":{{"test":{{"allow_ctl":true,"trust":"automode","agents":{agents}}}}}}}"#
    );
    file("atrium.fleet.json", fleet, 0o644);
    let mut cmd = lab.command(&[
        "--operator-token-file",
        &ops,
        "fleet",
        "up",
        "test",
        "--headless",
    ]);
    cmd.env("ATRIUM_TEST_EXE", env!("CARGO_BIN_EXE_atrium"));
    let pid = lab.start(cmd);
    let desk = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_atrium"))
            .args(["ctl", "--operator-token-file", &ops])
            .args(args)
            .env("ATRIUM_CTL", atrium::ipc::address_for(pid))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let seen_when = |what: &str| {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let shown = desk(&["screen", "dev"]);
            if shown.contains(what) && shown.contains("Esc to cancel") {
                let name = shown.rsplit("seen ").next().unwrap().trim();
                return name.trim_end_matches(']').to_string();
            }
            assert!(Instant::now() < end, "never {what}: {shown}");
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    let first = seen_when("Run ls?");
    // In auto mode nothing need have said so: that it is on screen is enough.
    let status = desk(&["status", "dev"]);
    assert!(status.contains("waiting-approval"), "{status}");
    let v = desk(&["press", "dev", "1", "--seen", &first]);
    assert!(v.contains(r#""pressed":"1""#), "{v}");
    let second = seen_when("Run rm?");
    std::thread::sleep(Duration::from_millis(1_100));
    let v = desk(&["press", "dev", "1", "--seen", &first]);
    assert!(v.contains("no longer shows"), "{v}");
    let v = desk(&["press", "dev", "2", "--seen", &second]);
    assert!(v.contains(r#""pressed":"2""#), "{v}");
    assert_eq!(lab.wait_exit(30), 0, "stderr: {}", lab.stderr());
    let keys = std::fs::read_to_string(lab.dir.join("keys")).unwrap();
    assert_eq!(keys, "12");
}

/// `merge_into`: an agent's finished commit is on the branch, checked together
/// with what was there, and the folder the human works in is as it was.
#[cfg(unix)]
#[test]
fn finished_work_lands_on_the_branch_a_fleet_merges_into() {
    use std::os::unix::fs::PermissionsExt;
    let mut lab = Lab::new("merge", "");
    let dir = lab.dir.clone();
    let git = |args: &[&str]| {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        let mut git = Command::new("git");
        git.arg("-C").arg(&dir).args(who).args(args);
        let out = git.output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).trim().to_string(),
        )
    };
    // In a worktree of its own it adds a file, says so, and stays until it landed.
    let agent = lab.dir.join("claude");
    std::fs::write(
        &agent,
        "#!/bin/sh\ncase \"$*\" in *--version* | *--help*) exit ;; esac\n\
         echo x > work\ngit add work\n\
         git -c user.name=t -c user.email=t@example.invalid commit -qm work\n\
         \"$ATRIUM_TEST_EXE\" ctl board set m1 status=DONE commit=$(git rev-parse HEAD)\n\
         until \"$ATRIUM_TEST_EXE\" ctl board get m1 | grep -q 'merged into team/next'; do\n\
         sleep 0.2\ndone\n",
    )
    .unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        lab.dir.join("atrium.fleet.json"),
        format!(
            r#"{{"fleets":{{"test":{{"allow_ctl":true,"worktree_base":"wt",
                "done_check":"test -e work && test -e base","merge_into":"team/next",
                "agents":[{{"name":"dev","worktree":"dev","cmd":[{agent:?}]}}]}}}}}}"#
        ),
    )
    .unwrap();
    std::fs::write(lab.dir.join("base"), "").unwrap();
    assert!(git(&["init", "-q"]).0 && git(&["add", "base"]).0);
    assert!(git(&["commit", "-qm", "base"]).0);
    let was = git(&["rev-parse", "HEAD"]);
    let mut cmd = lab.command(&["fleet", "up", "test", "--headless"]);
    cmd.env("ATRIUM_TEST_EXE", env!("CARGO_BIN_EXE_atrium"));
    lab.start(cmd);
    assert_eq!(lab.wait_exit(40), 0, "stderr: {}", lab.stderr());
    let subject = git(&["show", "-s", "--format=%s", "team/next"]).1;
    assert!(subject.starts_with("Merge m1 ("), "{subject}");
    assert!(git(&["cat-file", "-e", "team/next:work"]).0);
    assert_eq!(git(&["rev-parse", "HEAD"]), was);
    assert!(!lab.dir.join("work").exists());
}
