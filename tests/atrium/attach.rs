//! W5 acceptance: `atrium attach` on a `fleet up --headless --attachable`
//! session.
//!
//! The session runs as a job runner would start it (no terminal, a session of
//! its own). The test attaches through a pty, as a person's terminal would:
//! types into the pane and sees it echo; resizes and sees the pane follow;
//! detaches with `Ctrl+A d` and finds the session still running; is refused a
//! second attach while one is open, with who and since when; attaches again
//! and sees the current screen without typing; and ends the session with
//! `Ctrl+A q`, which asks first.
//!
//! unix only: the attach socket is (see `atrium::attach`).
#![cfg(unix)]

use crate::support::*;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ATRIUM: &str = env!("CARGO_BIN_EXE_atrium");

struct Lab {
    dir: PathBuf,
    session: Option<Child>,
}

impl Lab {
    fn new() -> Lab {
        let dir = std::env::temp_dir().join(format!("atrium-attach-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The pane: echoes each line, records it, and answers `size` with
        // its terminal's size.
        let script = dir.join("echo.sh");
        std::fs::write(
            &script,
            "d=$(dirname \"$0\")\n\
             printf 'ready\\n'\n\
             while IFS= read -r l; do\n\
               printf '%s\\n' \"$l\" >> \"$d/got\"\n\
               if [ \"$l\" = size ]; then printf 'size:%s\\n' \"$(stty size)\"; \
               else printf 'echo:%s\\n' \"$l\"; fi\n\
             done\n",
        )
        .unwrap();
        let fleet = format!(
            r#"{{ "fleets": {{ "test": {{ "allow_ctl": true, "agents": [
              {{ "name": "one", "cmd": ["sh", {:?}] }}
            ] }} }} }}"#,
            script.to_string_lossy()
        );
        std::fs::write(dir.join("atrium.fleet.json"), fleet).unwrap();
        let token: String = (0..32u8)
            .map(|i| format!("{:02x}", i.wrapping_mul(53).wrapping_add(7)))
            .collect();
        let ops = dir.join("ops.json");
        std::fs::write(
            &ops,
            format!(r#"{{"operators":[{{"name":"desk","token":"{token}","verbs":["attach"]}}]}}"#),
        )
        .unwrap();
        std::fs::set_permissions(&ops, std::fs::Permissions::from_mode(0o600)).unwrap();
        Lab { dir, session: None }
    }

    fn ops(&self) -> String {
        self.dir.join("ops.json").to_string_lossy().into_owned()
    }

    fn env(&self) -> Vec<(String, String)> {
        let mut env = hermetic_env(&self.dir);
        env.push((
            "ATRIUM_STATE_DIR".into(),
            self.dir.join("state").to_string_lossy().into_owned(),
        ));
        env.push(("ATRIUM_YES".into(), "1".into()));
        env
    }

    /// `atrium --operator-token-file ops.json fleet up test --headless
    /// --attachable --size 30x100`, with no terminal and a session of its own.
    fn start(&mut self) -> u32 {
        let mut cmd = Command::new(ATRIUM);
        cmd.args(["--operator-token-file", &self.ops()])
            .args([
                "fleet",
                "up",
                "test",
                "--headless",
                "--attachable",
                "--size",
                "30x100",
            ])
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(std::fs::File::create(self.dir.join("stdout.log")).unwrap())
            .stderr(std::fs::File::create(self.dir.join("stderr.log")).unwrap())
            .env_remove("ATRIUM_CTL")
            .env_remove("ATRIUM_CTL_SOCKET")
            .env_remove("ATRIUM_PANE")
            .env_remove("ATRIUM_TOKEN");
        for (k, v) in self.env() {
            cmd.env(k, v);
        }
        {
            use std::os::unix::process::CommandExt;
            extern "C" {
                fn setsid() -> i32;
            }
            // SAFETY: async-signal-safe, in the forked child before exec.
            unsafe {
                cmd.pre_exec(|| {
                    if setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let child = cmd.spawn().unwrap();
        let pid = child.id();
        self.session = Some(child);
        pid
    }

    fn stderr(&self) -> String {
        std::fs::read_to_string(self.dir.join("stderr.log")).unwrap_or_default()
    }

    fn got(&self) -> String {
        std::fs::read_to_string(self.dir.join("got")).unwrap_or_default()
    }

    fn running(&mut self) -> bool {
        matches!(self.session.as_mut().unwrap().try_wait(), Ok(None))
    }

    /// `atrium attach` in a pty of `rows` x `cols`, its screen kept.
    fn attach(&self, ctl: &str, rows: u16, cols: u16) -> Term {
        let pty = pty::Pty::spawn_full(
            ATRIUM,
            &[
                "attach",
                "--operator-token-file",
                &self.ops(),
                "--socket",
                ctl,
            ],
            rows,
            cols,
            &self.env(),
            Some(&self.dir.to_string_lossy()),
        )
        .unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut reader = pty.reader().unwrap();
        let into = seen.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                into.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        Term { pty, seen }
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(mut c) = self.session.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// One attached terminal.
struct Term {
    pty: pty::Pty,
    seen: Arc<Mutex<Vec<u8>>>,
}

impl Term {
    /// What the terminal was shown, escape sequences taken out.
    fn text(&self) -> String {
        plain(&self.seen.lock().unwrap())
    }

    fn type_in(&mut self, bytes: &[u8]) {
        let mut left = bytes;
        while !left.is_empty() {
            let n = self.pty.write(left).unwrap();
            left = &left[n..];
        }
    }

    fn wait_text(&self, what: &str, lab: &mut Lab) {
        let end = Instant::now() + Duration::from_secs(20);
        while !self.text().contains(what) {
            assert!(
                Instant::now() < end && lab.running(),
                "the attached terminal never showed {what:?}\n--- shown: {:?}\n--- got: {:?}\n--- stderr: {}",
                tail(&self.text()),
                lab.got(),
                lab.stderr()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Wait for the client to exit; its exit code.
    fn wait_exit(&mut self) -> i32 {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(code) = self.pty.try_wait().unwrap() {
                return code;
            }
            assert!(
                Instant::now() < end,
                "atrium attach did not exit: {:?}",
                tail(&self.text())
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        let _ = self.pty.kill();
        let _ = self.pty.wait();
    }
}

fn tail(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    chars[chars.len().saturating_sub(600)..].iter().collect()
}

/// `bytes` as text with CSI / OSC sequences and other controls removed, so a
/// run of characters drawn by the renderer can be searched for.
fn plain(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\x1b' => match it.next() {
                Some('[') => {
                    for c in it.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = it.next() {
                        if c == '\x07' || (c == '\x1b' && it.peek() == Some(&'\\')) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\n' => out.push('\n'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn wait_for(what: &str, secs: u64, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !done() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn ping(ctl: &str) -> bool {
    Command::new(ATRIUM)
        .args(["ctl", "ping"])
        .env("ATRIUM_CTL", ctl)
        .env_remove("ATRIUM_PANE")
        .env_remove("ATRIUM_TOKEN")
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success())
}

/// The size the pane reported last, `(rows, cols)`.
fn last_size(text: &str) -> Option<(u16, u16)> {
    let at = text.rfind("size:")?;
    let mut nums = text[at + 5..]
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty());
    Some((nums.next()?.parse().ok()?, nums.next()?.parse().ok()?))
}

#[test]
fn attach_types_resizes_detaches_refuses_a_second_and_ends_on_a_confirmed_quit() {
    let mut lab = Lab::new();
    let pid = lab.start();
    let ctl = atrium::ipc::address_for(pid);
    let socket = format!("{ctl}.attach");
    wait_for("the attach socket", 30, || Path::new(&socket).exists());
    let mode = std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "owner-only");
    assert!(lab.stderr().contains("attachable"), "{}", lab.stderr());

    // 1. Attach, and see the pane that has been running with nobody watching.
    let mut t = lab.attach(&ctl, 24, 80);
    t.wait_text("ready", &mut lab);

    // 2. Type into the pane and see it echo.
    t.type_in(b"hello-attach\r");
    t.wait_text("echo:hello-attach", &mut lab);
    assert!(lab.got().contains("hello-attach"));

    // 3. Resize: the pane follows the attached terminal.
    t.type_in(b"size\r");
    t.wait_text("size:", &mut lab);
    let before = last_size(&t.text()).expect("a size");
    t.pty.resize(40, 120).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let after = loop {
        std::thread::sleep(Duration::from_millis(400));
        t.type_in(b"size\r");
        std::thread::sleep(Duration::from_millis(300));
        let now = last_size(&t.text()).expect("a size");
        if now != before {
            break now;
        }
        assert!(
            Instant::now() < end,
            "the pane never followed the resize from {before:?}"
        );
    };
    assert!(
        after.0 > before.0 && after.1 > before.1,
        "{before:?} -> {after:?}"
    );

    // 4. A second attach while this one is open: refused, saying who and when.
    let second = Command::new(ATRIUM)
        .args([
            "attach",
            "--operator-token-file",
            &lab.ops(),
            "--socket",
            &ctl,
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!second.status.success());
    let why = String::from_utf8_lossy(&second.stderr);
    assert!(
        why.contains("already attached") && why.contains("operator:desk") && why.contains("ago"),
        "{why}"
    );

    // 5. Detach with Ctrl+A d: the client leaves, the session runs on.
    t.type_in(b"\x01d");
    assert_eq!(t.wait_exit(), 0);
    assert!(t.text().contains("detached"), "{:?}", tail(&t.text()));
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        lab.running(),
        "detaching ended the session: {}",
        lab.stderr()
    );
    assert!(ping(&ctl), "the session answers after the detach");
    drop(t);

    // 6. Attach again: the current screen is drawn without a key typed.
    let mut t = lab.attach(&ctl, 24, 80);
    t.wait_text("echo:hello-attach", &mut lab);

    // 7. Ctrl+A q asks first; the second ends the session for everyone.
    t.type_in(b"\x01q");
    t.wait_text("ends this session for everyone", &mut lab);
    std::thread::sleep(Duration::from_millis(300));
    assert!(lab.running(), "one Ctrl+A q only asks");
    t.type_in(b"\x01q");
    t.wait_exit();
    wait_for("the session to end", 20, || !lab.running());
    assert!(
        !Path::new(&socket).exists(),
        "the attach socket goes with the session"
    );
}
