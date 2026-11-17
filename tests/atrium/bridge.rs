//! W4 acceptance: `atrium bridge` between two real, headless sessions.
//!
//! Two sessions, A and B, each with one agent pane (a stand-in named `aider`
//! that subscribes to `handoff` and writes every line typed into it to a file).
//! Each session has an operator token file naming `bridge`; each gets an
//! `atrium bridge` child; the test is the relay, copying each bridge's stdout
//! lines to the other's stdin, as an adapter would.
//!
//! Proves (PLAN.md W4): a publish in A wakes the subscriber in B and is audited
//! there as relayed; the event in B carries origin and hop and is not sent back;
//! a relay cut (A's bridge killed) and restored (restarted with its state)
//! delivers what was published meanwhile, exactly once; a decision raised in A
//! and answered in B is answered in A.
//!
//! unix only for now: the stand-in is a shell script (the Windows variant of
//! the stand-in exists in ctl.rs and can be ported).
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ATRIUM: &str = env!("CARGO_BIN_EXE_atrium");

/// A 64-hex token per session; the test never prints one.
fn make_token(seed: u8) -> String {
    (0..32)
        .map(|i| format!("{:02x}", (i as u8).wrapping_mul(37).wrapping_add(seed)))
        .collect()
}

struct Session {
    name: &'static str,
    dir: PathBuf,
    child: pty::Pty,
    token: String,
    /// A second operator, `desk`: answers decisions and reads the audit log,
    /// as a person's tool would. Its answers are not the bridge's own.
    desk: String,
}

impl Session {
    fn start(name: &'static str, seed: u8) -> Session {
        let dir =
            std::env::temp_dir().join(format!("atrium-bridge-e2e-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        // The agent stand-in: `aider` runs the listener script with /bin/sh.
        let aider = dir.join("bin").join("aider");
        std::fs::write(&aider, "#!/bin/sh\nexec /bin/sh \"$@\"\n").unwrap();
        std::fs::set_permissions(&aider, std::fs::Permissions::from_mode(0o755)).unwrap();
        let got = dir.join("got");
        let listen = dir.join("listen.sh");
        std::fs::write(
            &listen,
            format!(
                "\"{ATRIUM}\" ctl bus sub handoff > \"{d}/sub.log\" 2>&1\n\
                 echo up > \"{d}/up\"\n\
                 printf '> '\n\
                 while IFS= read -r line; do printf '%s\\n' \"$line\" >> \"{got}\"; printf '> '; done\n",
                d = dir.display(),
                got = got.display()
            ),
        )
        .unwrap();
        let token = make_token(seed);
        let desk = make_token(seed.wrapping_add(101));
        let ops = dir.join("ops.json");
        std::fs::write(
            &ops,
            format!(
                r#"{{"operators":[
                  {{"name":"bridge","token":"{token}","verbs":["bus relay","bus resolve","bus pub"]}},
                  {{"name":"desk","token":"{desk}","verbs":["bus resolve","audit"]}}]}}"#
            ),
        )
        .unwrap();
        std::fs::set_permissions(&ops, std::fs::Permissions::from_mode(0o600)).unwrap();
        let mut path = vec![dir.join("bin")];
        path.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        let socket = dir.join("ctl.sock");
        // A top-level launch: the stand-in is the session's own command, as in
        // ctl.rs (a fleet would refuse to spawn an agent CLI it cannot cap).
        let ops_s = ops.to_string_lossy().into_owned();
        let listen_s = listen.to_string_lossy().into_owned();
        let env = [
            (
                "PATH",
                std::env::join_paths(path)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            ),
            ("ATRIUM_YES", "1".to_string()),
            ("ATRIUM_CTL_SOCKET", socket.to_string_lossy().into_owned()),
            (
                "ATRIUM_STATE_DIR",
                dir.join("state").to_string_lossy().into_owned(),
            ),
            (
                "XDG_CONFIG_HOME",
                dir.join("config").to_string_lossy().into_owned(),
            ),
            (
                "ATRIUM_MOD",
                dir.join("no-mod").to_string_lossy().into_owned(),
            ),
        ]
        .map(|(k, v)| (k.to_string(), v));
        let child = pty::Pty::spawn_full(
            ATRIUM,
            &[
                "--operator-token-file",
                &ops_s,
                "--allow-ctl",
                "aider",
                &listen_s,
            ],
            24,
            120,
            &env,
            Some(&dir.to_string_lossy()),
        )
        .unwrap();
        // Keep draining the session's screen, as a terminal would.
        let mut reader = child.reader().unwrap();
        let screen = dir.join("screen.log");
        std::thread::spawn(move || {
            let mut log = std::fs::File::create(screen).unwrap();
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let _ = log.write_all(&buf[..n]);
            }
        });
        let s = Session {
            name,
            dir,
            child,
            token,
            desk,
        };
        s.wait_for("the agent pane to subscribe", |s| s.dir.join("up").exists());
        s
    }

    fn address(&self) -> String {
        self.dir.join("ctl.sock").to_string_lossy().into_owned()
    }

    fn token_file(&self) -> PathBuf {
        self.dir.join("ops.json")
    }

    /// What the session showed on its terminal (for a failure message).
    fn stderr(&self) -> String {
        let raw = std::fs::read(self.dir.join("screen.log")).unwrap_or_default();
        String::from_utf8_lossy(&raw)
            .chars()
            .rev()
            .take(1500)
            .collect::<String>()
            .chars()
            .rev()
            .collect()
    }

    fn got(&self) -> String {
        std::fs::read_to_string(self.dir.join("got")).unwrap_or_default()
    }

    /// One ctl request, as JSON in and out (an operator's when `as_op`).
    fn ask(&self, body: &str, as_op: bool) -> json::Value {
        let line = if as_op {
            format!(r#"{{"operator_token":"{}",{body}}}"#, self.token)
        } else {
            format!("{{{body}}}")
        };
        self.send(&line)
    }

    fn ask_desk(&self, body: &str) -> json::Value {
        self.send(&format!(r#"{{"operator_token":"{}",{body}}}"#, self.desk))
    }

    fn send(&self, line: &str) -> json::Value {
        let reply = atrium::ipc::request(&self.address(), line).expect("the session answers");
        json::parse(&reply).expect("a JSON reply")
    }

    fn feed(&self) -> Vec<json::Value> {
        self.ask(r#""cmd":"bus","op":"feed","since":0"#, false)
            .get("feed")
            .and_then(json::Value::as_array)
            .map(<[json::Value]>::to_vec)
            .unwrap_or_default()
    }

    fn wait_for(&self, what: &str, done: impl Fn(&Session) -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !done(self) {
            assert!(
                Instant::now() < end,
                "session {} never showed {what}\n--- bridge logs: {}\n--- feed: {:?}\n--- got: {:?}\n--- sub: {:?}\n--- screen tail: {}",
                self.name,
                ["bra", "brb"]
                    .iter()
                    .map(|n| {
                        let d = self.dir.parent().unwrap().join(format!("atrium-bridge-e2e-{n}-{}", std::process::id()));
                        format!("[{n}] {}", std::fs::read_to_string(d.join(format!("bridge-{n}.log"))).unwrap_or_default())
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
                self.feed().iter().map(|e| e.to_string()).collect::<Vec<_>>(),
                self.got(),
                std::fs::read_to_string(self.dir.join("sub.log")).unwrap_or_default(),
                self.stderr().chars().filter(|c| !c.is_control()).collect::<String>().chars().rev().take(300).collect::<String>().chars().rev().collect::<String>()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A running `atrium bridge` for one session.
struct Bridge {
    child: Child,
}

impl Bridge {
    fn start(s: &Session, state: &Path) -> (Bridge, std::process::ChildStdout, ChildStdin) {
        let mut child = Command::new(ATRIUM)
            .args([
                "bridge",
                "--session",
                s.name,
                "--topics",
                "handoff,ops",
                "--poll-ms",
                "100",
            ])
            .arg("--operator-token-file")
            .arg(s.token_file())
            .arg("--state")
            .arg(state)
            .env("ATRIUM_CTL", s.address())
            .env_remove("ATRIUM_PANE")
            .env_remove("ATRIUM_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(s.dir.join(format!("bridge-{}.log", s.name))).unwrap())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let inp = child.stdin.take().unwrap();
        (Bridge { child }, out, inp)
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The test's relay: every line `from` writes is written to `to`, and kept.
fn pipe(
    from: std::process::ChildStdout,
    to: Arc<Mutex<Option<ChildStdin>>>,
    seen: Arc<Mutex<Vec<String>>>,
) {
    std::thread::spawn(move || {
        for line in BufReader::new(from).lines() {
            let Ok(line) = line else { break };
            seen.lock().unwrap().push(line.clone());
            if let Some(w) = to.lock().unwrap().as_mut() {
                let _ = writeln!(w, "{line}");
                let _ = w.flush();
            }
        }
    });
}

/// Wait until a bridge has said hello: it has read its starting cursor (a
/// fresh bridge starts at the present), so what is published next is sent.
fn wait_hello(seen: &Arc<Mutex<Vec<String>>>, count: usize) {
    let end = Instant::now() + Duration::from_secs(30);
    while seen
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.contains(r#""type":"hello""#))
        .count()
        < count
    {
        assert!(Instant::now() < end, "a bridge never said hello");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn publish(s: &Session, topic: &str, kind: &str, msg: &str) -> i64 {
    let v = s.ask(
        &format!(r#""cmd":"bus","op":"pub","topic":"{topic}","kind":"{kind}","fields":{{"msg":"{msg}"}},"create":true"#),
        true,
    );
    v.get("event")
        .and_then(|e| e.get("seq"))
        .and_then(json::Value::as_i64)
        .unwrap_or_else(|| panic!("publish failed: {v}"))
}

fn count(feed: &[json::Value], msg: &str) -> usize {
    feed.iter()
        .filter(|e| {
            e.get("fields")
                .and_then(|f| f.get("msg"))
                .and_then(json::Value::as_str)
                == Some(msg)
        })
        .count()
}

#[test]
fn two_sessions_bridged_relay_wake_survive_a_cut_and_answer_at_the_origin() {
    let a = Session::start("bra", 11);
    let b = Session::start("brb", 23);
    let (state_a, state_b) = (
        a.dir.join("bridge-state.json"),
        b.dir.join("bridge-state.json"),
    );

    let into_a: Arc<Mutex<Option<ChildStdin>>> = Arc::new(Mutex::new(None));
    let into_b: Arc<Mutex<Option<ChildStdin>>> = Arc::new(Mutex::new(None));
    let from_a = Arc::new(Mutex::new(Vec::new()));
    let from_b = Arc::new(Mutex::new(Vec::new()));
    let (bridge_a, out_a, in_a) = Bridge::start(&a, &state_a);
    let (bridge_b, out_b, in_b) = Bridge::start(&b, &state_b);
    *into_a.lock().unwrap() = Some(in_a);
    *into_b.lock().unwrap() = Some(in_b);
    pipe(out_a, into_b.clone(), from_a.clone());
    pipe(out_b, into_a.clone(), from_b.clone());
    wait_hello(&from_a, 1);
    wait_hello(&from_b, 1);

    // 1. A publish in A wakes B's subscriber, and is relayed, not re-sent.
    publish(&a, "handoff", "fyi", "first-handoff");
    b.wait_for("the relayed wake", |b| b.got().contains("first-handoff"));
    let woke = b.got();
    assert!(
        woke.contains(r#"from teammate "remote:bra/operator:bridge""#),
        "{woke}"
    );
    let relayed: Vec<json::Value> = b
        .feed()
        .into_iter()
        .filter(|e| {
            e.get("fields")
                .and_then(|f| f.get("msg"))
                .and_then(json::Value::as_str)
                == Some("first-handoff")
        })
        .collect();
    assert_eq!(relayed.len(), 1);
    assert_eq!(
        relayed[0].get("origin").and_then(json::Value::as_str),
        Some("bra/operator:bridge")
    );
    assert_eq!(relayed[0].get("hop").and_then(json::Value::as_i64), Some(1));
    // Audited in B as relayed: under the bridge's operator name, with the origin.
    let audit = b.ask_desk(r#""cmd":"audit""#).to_string();
    assert!(
        audit.contains("operator:bridge") && audit.contains("origin=bra/operator:bridge hop=1"),
        "{audit}"
    );
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        count(&a.feed(), "first-handoff"),
        1,
        "B's bridge never sent A's own event back"
    );

    // 2. Cut the relay (A's bridge dies), publish twice in A, restore it.
    drop(bridge_a);
    *into_a.lock().unwrap() = None;
    publish(&a, "handoff", "fyi", "during-cut-1");
    publish(&a, "handoff", "fyi", "during-cut-2");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        count(&b.feed(), "during-cut-1"),
        0,
        "nothing crosses a cut relay"
    );
    let (bridge_a, out_a, in_a) = Bridge::start(&a, &state_a);
    *into_a.lock().unwrap() = Some(in_a);
    pipe(out_a, into_b.clone(), from_a.clone());
    wait_hello(&from_a, 2);
    b.wait_for("the events published during the cut", |b| {
        count(&b.feed(), "during-cut-1") == 1 && count(&b.feed(), "during-cut-2") == 1
    });
    std::thread::sleep(Duration::from_millis(600));
    let feed_b = b.feed();
    assert_eq!(
        count(&feed_b, "during-cut-1"),
        1,
        "exactly once after the restore"
    );
    assert_eq!(
        count(&feed_b, "first-handoff"),
        1,
        "the restart did not replay old events"
    );

    // 3. A decision raised in A, answered in B, is answered in A.
    let seq_a = publish(&a, "ops", "decision_needed", "ship-it?");
    b.wait_for("the relayed decision", |b| {
        count(&b.feed(), "ship-it?") == 1
    });
    let copy = b
        .feed()
        .into_iter()
        .find(|e| {
            e.get("fields")
                .and_then(|f| f.get("msg"))
                .and_then(json::Value::as_str)
                == Some("ship-it?")
        })
        .unwrap();
    let seq_b = copy.get("seq").and_then(json::Value::as_i64).unwrap();
    let v = b.ask_desk(&format!(r#""cmd":"bus","op":"resolve","seq":{seq_b}"#));
    assert_eq!(
        v.get("resolved").and_then(json::Value::as_bool),
        Some(true),
        "{v}"
    );
    a.wait_for("the answer to arrive at the origin", |a| {
        a.feed().iter().any(|e| {
            e.get("seq").and_then(json::Value::as_i64) == Some(seq_a)
                && e.get("resolved").and_then(json::Value::as_bool) == Some(true)
        })
    });

    drop(bridge_a);
    drop(bridge_b);
}
