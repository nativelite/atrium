use super::*;
use crate::board::Board;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn resolve(c: &str) -> Result<String, String> {
    match c {
        "a" | A => Ok(A.to_string()),
        "b" | B => Ok(B.to_string()),
        _ => Err(format!("there is no commit {c}")),
    }
}

struct T {
    p: Proofs,
    b: Board,
}

impl T {
    fn new() -> T {
        let check = Check {
            command: "t".to_string(),
            minutes: 1,
            base: "/w".to_string(),
        };
        T {
            p: Proofs::new(Some(check)),
            b: Board::new(),
        }
    }

    fn set(&mut self, line: &str) -> Result<(), String> {
        let fields: Fields = line
            .split(' ')
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| field(k, v))
            .collect();
        let out = self
            .p
            .set("m1", &fields, self.b.get("m1"), "dev", &resolve)?;
        self.b.set("m1", &out, Some("dev"), 1);
        Ok(())
    }

    fn at(&self, k: &str) -> &str {
        of(self.b.get("m1"), k)
    }

    fn end(&mut self, passed: bool) {
        let ticket = self.p.next().expect("a check").ticket;
        let v = Verdict {
            passed,
            how: "in 2s".to_string(),
            last: String::new(),
        };
        let (_, fields) = self.p.settle(ticket, &v).unwrap();
        self.b.set("m1", &fields, Some("atrium"), 2);
    }
}

#[test]
fn without_a_check_nothing_changes() {
    let mut p = Proofs::default();
    let f = vec![
        field("status", "DONE"),
        field("check", "x"),
        field("status", CHECKING),
    ];
    let never = |_: &str| -> Result<String, String> { panic!("not asked") };
    assert_eq!(p.set("k", &f, None, "dev", &never).unwrap(), f);
    let mut b = Board::new();
    b.set("k", &f[..1], None, 1);
    assert_eq!(p.claimed(b.get("k")), None);
    assert!(p.next().is_none() && !p.holds("k"));
}

#[test]
fn done_waits_for_the_check_and_only_atrium_says_it() {
    let mut t = T::new();
    t.set("status=WIP owner=dev").unwrap();
    assert_eq!(t.at("status"), "WIP");
    t.set("status=DONE commit=a open=x").unwrap();
    assert_eq!(
        (t.at("status"), t.at("commit"), t.at("open")),
        (CHECKING, A, "x")
    );
    // Nothing an agent writes gets it there sooner.
    assert!(t.set("check=passed").is_err());
    t.set("open=y").unwrap();
    t.set("status=DONE").unwrap();
    t.set("status=CHECKING").unwrap();
    assert_eq!(t.at("status"), CHECKING);
    assert_eq!(t.p.next().unwrap().ticket, 1, "still the one check");
    t.end(true);
    assert_eq!(
        (t.at("status"), t.at("check")),
        (DONE, "passed aaaaaaaaaaaa in 2s")
    );
    assert!(t.p.next().is_none());
}

#[test]
fn every_word_the_board_shows_as_done_is_checked() {
    for word in ["done", "Shipped", "COMPLETE", "ok", "all-done!"] {
        let mut t = T::new();
        assert!(t
            .set(&format!("status={word}"))
            .unwrap_err()
            .contains("commit"));
        t.set(&format!("status={word} commit=a")).unwrap();
        assert_eq!(t.at("status"), CHECKING, "{word}");
    }
    let mut t = T::new();
    assert!(t
        .set("status=checking")
        .unwrap_err()
        .contains("status=DONE"));
    // The last of two is what the board keeps, and what is judged.
    t.set("status=WIP status=DONE commit=zz commit=a").unwrap();
    assert_eq!((t.at("status"), t.at("commit")), (CHECKING, A));
}

#[test]
fn a_failure_can_be_tried_again_and_a_pass_is_not_repeated() {
    let mut t = T::new();
    t.set("status=DONE commit=a").unwrap();
    t.end(false);
    assert_eq!((t.at("status"), t.at("check")), (FAILED, "failed: in 2s"));
    t.set("status=DONE").unwrap();
    assert_eq!(t.at("status"), CHECKING);
    t.end(true);
    t.set("status=WIP").unwrap();
    assert_eq!(t.at("check"), "", "an old result does not stay on it");
    t.set("status=DONE commit=a").unwrap();
    assert_eq!((t.at("status"), t.p.next()), (DONE, None));
}

#[test]
fn another_commit_status_or_claim_voids_a_result() {
    let mut t = T::new();
    t.set("status=DONE commit=a").unwrap();
    let old = t.p.next().unwrap().ticket;
    t.set("commit=b").unwrap();
    assert!(!t.p.wants(old));
    let v = Verdict {
        passed: true,
        how: String::new(),
        last: String::new(),
    };
    assert_eq!(t.p.settle(old, &v), None, "a late pass counts for nothing");
    t.end(true);
    assert_eq!((t.at("status"), t.at("commit")), (DONE, B));
    t.set("commit=a").unwrap();
    assert_eq!(t.at("status"), CHECKING);
    t.set("status=WIP").unwrap();
    assert!(t.p.next().is_none());
    t.set("status=DONE commit=b").unwrap();
    let reopened = t.p.claimed(t.b.get("m1")).unwrap();
    assert_eq!(reopened, vec![field("status", "WIP"), field("check", "")]);
    // A DONE item cannot lose the commit it was checked on.
    assert!(t.set("commit=").is_err() && t.set("commit=nope").is_err());
    assert_eq!((t.at("status"), t.at("commit")), (DONE, B));
}

#[test]
fn a_recovered_board_keeps_what_passed_and_checks_the_rest() {
    let mut t = T::new();
    t.set("status=DONE commit=a").unwrap();
    t.end(true);
    let raw = |b: &mut Board, k: &str, fields: &[(&str, &str)]| {
        let f: Fields = fields.iter().map(|(k, v)| field(k, v)).collect();
        b.set(k, &f, Some("dev"), 1);
    };
    raw(&mut t.b, "m2", &[("status", CHECKING), ("commit", B)]);
    raw(&mut t.b, "m3", &[("status", "DONE"), ("commit", "a")]);
    raw(&mut t.b, "m4", &[("status", "DONE")]);
    raw(&mut t.b, "m5", &[("status", "WIP")]);
    // Passed on one commit, naming another.
    raw(
        &mut t.b,
        "m6",
        &[
            ("status", "DONE"),
            ("commit", B),
            ("check", "passed aaaaaaaaaaaa "),
        ],
    );
    let mut p = Proofs::new(t.p.check().cloned());
    let out = p.restore(&t.b.list(), &resolve);
    let status = |k: &str| {
        out.iter()
            .find(|(o, _)| o == k)
            .map(|(_, f)| f[0].1.as_str())
    };
    assert_eq!(status("m1"), None);
    assert_eq!(status("m2"), Some(CHECKING));
    assert_eq!(status("m3"), Some(CHECKING));
    assert_eq!(status("m4"), Some(FAILED));
    assert_eq!(status("m5"), None);
    assert_eq!(status("m6"), Some(CHECKING));
    let first = p.next().unwrap();
    assert_eq!((first.key.as_str(), first.by.as_str()), ("m2", "dev"));
}

#[test]
fn a_damaged_record_is_no_check_at_all() {
    let c = T::new().p.check().cloned().unwrap();
    assert_eq!(Check::from_json(&c.to_json()), Some(c.clone()));
    for bad in [
        r#"{"command":"","minutes":1,"base":"/w"}"#,
        r#"{"command":"t","minutes":0,"base":"/w"}"#,
        r#"{"command":"t","base":"/w"}"#,
        "true",
    ] {
        assert_eq!(Check::from_json(&json::parse(bad).unwrap()), None, "{bad}");
    }
}

/// The runs themselves, against a real repository.
#[cfg(unix)]
mod runs {
    use super::super::run::{resolve, sweep, Running};
    use super::{Check, Job, Verdict};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};

    struct Repo(PathBuf);

    impl Repo {
        fn new(tag: &str) -> Repo {
            let root =
                std::env::temp_dir().join(format!("atrium-proof-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("proj")).unwrap();
            let r = Repo(root);
            r.git(&["init", "-q"]);
            r
        }
        fn dir(&self) -> PathBuf {
            self.0.join("proj")
        }
        fn git(&self, args: &[&str]) -> String {
            let out = Command::new("git")
                .arg("-C")
                .arg(self.dir())
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }
        fn commit(&self, file: &str, text: &str) -> String {
            std::fs::write(self.dir().join(file), text).unwrap();
            self.git(&["add", "-A"]);
            self.git(&["commit", "-qm", "x"]);
            self.git(&["rev-parse", "HEAD"])
        }
        fn check(&self, command: &str) -> Check {
            Check {
                command: command.to_string(),
                minutes: 1,
                base: self.0.join("wt").to_string_lossy().into_owned(),
            }
        }
        fn start(&self, command: &str, sha: &str) -> Running {
            let job = Job {
                ticket: 1,
                key: "m1".to_string(),
                sha: sha.to_string(),
                by: String::new(),
            };
            Running::start(&self.check(command), &job, &self.dir()).unwrap()
        }
        fn run(&self, command: &str, sha: &str) -> Verdict {
            let r = self.start(command, sha);
            let by = Instant::now() + Duration::from_secs(20);
            loop {
                if let Some(v) = r.poll() {
                    assert!(!self.0.join("wt/.checks").exists(), "left its checkout");
                    assert_eq!(self.git(&["worktree", "list"]).lines().count(), 1);
                    return v;
                }
                assert!(Instant::now() < by, "never ended");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn it_runs_on_the_commit_and_never_on_what_is_not_in_it() {
        let r = Repo::new("commit");
        let bad = r.commit("f", "bad");
        let good = r.commit("f", "good");
        std::fs::write(r.dir().join("f"), "bad").unwrap();
        std::fs::write(r.dir().join("extra"), "").unwrap();
        let check = "grep -q good f && test ! -e extra && test \"$ATRIUM_ITEM $ATRIUM_COMMIT\" = \"m1 $(git rev-parse HEAD)\"";
        assert!(r.run(check, &good).passed);
        std::fs::write(r.dir().join("f"), "good").unwrap();
        let v = r.run(check, &bad);
        assert!(!v.passed && v.how.starts_with("exit 1 after"), "{v:?}");
    }

    #[test]
    fn its_output_is_the_end_of_it_on_one_plain_line() {
        let r = Repo::new("output");
        let sha = r.commit("f", "x");
        let v = r.run(
            "yes filler | head -c 3000000; printf '\\033[31mred\\033[0m\\n\\n'; echo two >&2; sleep 0.1; echo end; exit 3",
            &sha,
        );
        assert!(v.how.starts_with("exit 3"), "{v:?}");
        assert!(v.last.contains("red") && v.last.ends_with("end"), "{v:?}");
        assert!(v.last.chars().count() <= 440 && !v.last.contains(char::is_control));
    }

    #[test]
    fn a_stopped_check_takes_its_processes_with_it() {
        let r = Repo::new("stop");
        let sha = r.commit("f", "x");
        let mark = r.0.join("pid");
        let line = format!(
            "trap '' TERM; sleep 60 & echo $! > {}; wait; sleep 60",
            mark.display()
        );
        let running = r.start(&line, &sha);
        let by = Instant::now() + Duration::from_secs(20);
        let pid = loop {
            let read = std::fs::read_to_string(&mark).unwrap_or_default();
            if let Ok(pid) = read.trim().parse::<u32>() {
                break pid;
            }
            assert!(Instant::now() < by);
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(running.pid().is_some());
        drop(running);
        assert!(!crate::reap::pid_running(pid), "a child outlived the check");
        assert!(!r.0.join("wt/.checks").exists());
        // One that passed leaves nothing running either.
        let v = r.run(&format!("sleep 60 & echo $! > {}", mark.display()), &sha);
        assert!(v.passed);
        let pid = std::fs::read_to_string(&mark)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(!crate::reap::pid_running(pid));
    }

    #[test]
    fn only_a_commit_of_this_repository_will_do() {
        let r = Repo::new("resolve");
        let sha = r.commit("f", "x");
        assert_eq!(resolve(&r.dir(), &sha[..8]), Ok(sha.clone()));
        assert_eq!(resolve(&r.dir(), &sha.to_uppercase()), Ok(sha.clone()));
        let tree = r.git(&["rev-parse", "HEAD^{tree}"]);
        for bad in [
            "HEAD",
            "master",
            "",
            "abc",
            "--all",
            "deadbeefdeadbeef",
            &tree,
        ] {
            assert!(resolve(&r.dir(), bad).is_err(), "{bad}");
        }
        // A branch named like an id is not one.
        r.git(&["branch", "abcdef1"]);
        assert!(resolve(&r.dir(), "abcdef1").is_err());
        assert!(resolve(Path::new("/"), &sha).is_err());
    }

    #[test]
    fn a_session_that_is_gone_is_swept_and_a_live_one_is_not() {
        let r = Repo::new("sweep");
        r.commit("f", "x");
        let base = r.0.join("wt");
        let mut gone = Command::new("true").spawn().unwrap();
        let dead = gone.id();
        gone.wait().unwrap();
        for name in [
            dead.to_string(),
            std::process::id().to_string(),
            "1x".to_string(),
        ] {
            std::fs::create_dir_all(base.join(".checks").join(name).join("t")).unwrap();
        }
        sweep(&base, &r.dir());
        let left = std::fs::read_dir(base.join(".checks")).unwrap().count();
        assert_eq!(left, 2);
    }
}
