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
            merge_into: None,
            wait_for_review: false,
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
            ready: None,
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
fn a_status_that_says_not_done_is_not_done() {
    for word in [
        "incomplete",
        "undone",
        "not done",
        "NOT-DONE",
        "unshipped",
        "almost done",
        "shipping",
    ] {
        assert!(!crate::proof::reads_done(word), "{word}");
        let mut t = T::new();
        t.set(&format!("status={word} commit=a")).unwrap();
        assert_ne!(t.at("status"), CHECKING, "{word}");
    }
    for word in [
        "done",
        "DONE",
        "Shipped",
        "complete",
        "Completed",
        "ok",
        "all-done!",
        "done: tests green",
    ] {
        assert!(crate::proof::reads_done(word), "{word}");
    }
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
        ready: None,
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

/// Passed before there was a branch to merge into, or into another: not there yet.
#[test]
fn a_recovered_item_that_did_not_land_on_the_branch_is_checked_again() {
    let mut t = T::new();
    let mut check = t.p.check().cloned().unwrap();
    check.merge_into = Some("next".to_string());
    for (end, again) in [
        ("in 2s", true),
        ("in 2s; merged into nex as 012", true),
        ("in 2s; merged into next as 012", false),
    ] {
        let said = passed_text(A, end);
        let fields = [("status", DONE), ("commit", A), ("check", &said)];
        let fields: Fields = fields.iter().map(|(k, v)| field(k, v)).collect();
        t.b.set("m1", &fields, Some("dev"), 1);
        let mut p = Proofs::new(Some(check.clone()));
        assert_eq!(!p.restore(&t.b.list(), &resolve).is_empty(), again, "{end}");
    }
}

/// A session that merges only what was reviewed.
struct R(T);

impl R {
    fn new() -> R {
        let mut t = T::new();
        t.p = Proofs::new(Some(Check {
            merge_into: Some("next".to_string()),
            wait_for_review: true,
            ..t.p.check().cloned().unwrap()
        }));
        R(t)
    }

    fn by(&mut self, by: &str, line: &str) -> Result<(), String> {
        let fields: Fields = line
            .split(' ')
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| field(k, v))
            .collect();
        let cur = self.0.b.get("m1");
        let out = self.0.p.set("m1", &fields, cur, by, &resolve)?;
        self.0.b.set("m1", &out, Some(by), 1);
        Ok(())
    }

    /// The check that is next passes: as the runs do, merged only when approved.
    fn pass(&mut self) -> Option<Job> {
        let job = self.0.p.next().expect("a check").clone();
        let ready = Ready {
            tip: "t".to_string(),
            merged: "m".to_string(),
            how: "in 2s".to_string(),
        };
        let v = match job.approved {
            true => Verdict {
                passed: true,
                how: "in 2s; merged into next as m".to_string(),
                last: String::new(),
                ready: None,
            },
            false => Verdict {
                passed: true,
                how: "in 2s".to_string(),
                last: String::new(),
                ready: Some(ready),
            },
        };
        let (job, fields) = self.0.p.settle(job.ticket, &v)?;
        self.0.b.set("m1", &fields, Some("atrium"), 2);
        Some(job)
    }

    fn at(&self) -> (&str, &str) {
        (self.0.at("status"), self.0.at("review"))
    }
}

#[test]
fn what_passed_lands_once_somebody_else_reviewed_that_commit() {
    let mut r = R::new();
    assert!(r.by("rev", "review=pass commit=a").is_err(), "nothing yet");
    r.by("dev", "status=DONE commit=a").unwrap();
    assert_eq!((r.at(), r.0.at("author")), ((CHECKING, "pending"), "dev"));
    r.pass();
    assert_eq!(r.at(), (IN_REVIEW, "pending"));
    assert!(r.0.at("check").ends_with(WAITS) && r.0.p.next().is_none());
    for (by, line, why) in [
        ("dev", "review=pass commit=a", "somebody else"),
        ("dev", "status=DONE review=pass commit=a", "somebody else"),
        ("rev", "review=pass", "say which commit"),
        ("rev", "review=pass commit=b", "another commit"),
        ("dev", "author=rev", "atrium's"),
    ] {
        let was = r.0.b.get("m1").cloned();
        assert!(r.by(by, line).unwrap_err().contains(why), "{by}: {line}");
        assert_eq!(r.0.b.get("m1").cloned(), was, "{by}: {line}");
    }
    // Said again it waits on, and whoever repeats it did not do it.
    r.by("lead", "status=DONE commit=a").unwrap();
    assert_eq!((r.at(), r.0.at("author")), ((IN_REVIEW, "pending"), "dev"));
    // It may be claimed by who reviews it.
    assert!(!r.0.p.holds("m1") && r.0.p.claimed(r.0.b.get("m1")).is_none());
    r.by("rev", "review=pass commit=a").unwrap();
    assert_eq!(r.at(), (CHECKING, "pass"));
    let job = r.0.p.next().unwrap();
    assert!(job.approved && job.by == "dev" && job.ready.is_some());
    r.pass();
    assert_eq!(r.at(), (DONE, "pass"));
    // Another commit starts without, whatever its author says of it.
    assert!(r.by("dev", "status=DONE commit=b review=pass").is_err());
    r.by("dev", "status=DONE commit=b").unwrap();
    assert_eq!(r.at(), (CHECKING, "pending"));
    assert!(!r.0.p.next().unwrap().approved);
}

#[test]
fn work_that_is_sent_back_is_told_to_its_author_and_needs_a_new_commit() {
    let mut r = R::new();
    r.by("dev", "status=DONE commit=a").unwrap();
    r.pass();
    r.by("rev", "review=fail commit=a findings=leaks").unwrap();
    assert_eq!(r.at(), (REVIEW_FAILED, "fail"));
    let back = r.0.p.returned();
    assert_eq!(back.len(), 1);
    assert_eq!(
        (
            back[0].job.by.as_str(),
            back[0].by.as_str(),
            back[0].findings.as_str()
        ),
        ("dev", "rev", "leaks")
    );
    assert!(r.0.p.next().is_none() && r.0.p.returned().is_empty());
    // The same commit asks for another look; it does not land.
    r.by("dev", "status=DONE commit=a").unwrap();
    assert_eq!(r.at(), (IN_REVIEW, "pending"));
    // While it is checked, too: the check is not worth going on with.
    r.by("dev", "status=DONE commit=b").unwrap();
    let ticket = r.0.p.next().unwrap().ticket;
    r.by("rev", "review=fail commit=b").unwrap();
    assert!(!r.0.p.wants(ticket) && r.at() == (REVIEW_FAILED, "fail"));
    // A reviewer who changed their mind: checked from the start, and lands.
    r.by("rev", "review=pass commit=b").unwrap();
    r.pass();
    assert_eq!(r.at(), (DONE, "pass"));
}

#[test]
fn a_review_that_comes_first_is_kept_while_the_check_runs_and_when_it_could_not() {
    let mut r = R::new();
    r.by("dev", "status=DONE commit=a").unwrap();
    let running = r.0.p.next().unwrap().clone();
    r.by("rev", "review=pass commit=a").unwrap();
    assert_eq!(
        (r.at(), r.0.p.next().unwrap().ticket),
        ((CHECKING, "pass"), running.ticket)
    );
    // The run began before: it did not merge. It is taken up again, and does.
    let v = Verdict {
        passed: true,
        how: "in 2s".to_string(),
        last: String::new(),
        ready: Some(Ready {
            tip: "t".to_string(),
            merged: "m".to_string(),
            how: "in 2s".to_string(),
        }),
    };
    assert_eq!(r.0.p.settle(running.ticket, &v), None);
    assert!(r.0.p.next().unwrap().ready.is_some());
    // That time the branch is checked out somewhere: no second review for it.
    let v = Verdict {
        passed: false,
        how: "next is checked out".to_string(),
        last: String::new(),
        ready: None,
    };
    let (_, fields) = r.0.p.settle(running.ticket, &v).unwrap();
    r.0.b.set("m1", &fields, Some("atrium"), 2);
    assert_eq!(r.at(), (FAILED, "pass"));
    r.by("dev", "status=DONE commit=a review=pending").unwrap();
    assert_eq!(r.at(), (CHECKING, "pass"));
    r.pass();
    assert_eq!(r.at(), (DONE, "pass"));
}

/// The human is nobody's author: what they hand in they may also approve.
#[test]
fn the_human_can_approve_what_they_hand_in() {
    for by in ["operator", "operator:me"] {
        let mut r = R::new();
        r.by(by, "status=DONE commit=a review=pass").unwrap();
        assert_eq!(r.at(), (CHECKING, "pass"));
        r.pass();
        assert_eq!(r.at(), (DONE, "pass"));
        r.by(by, "status=DONE commit=b").unwrap();
        r.pass();
        r.by(by, "review=pass commit=b").unwrap();
        r.pass();
        assert_eq!(r.at(), (DONE, "pass"));
    }
}

#[test]
fn a_recovered_review_is_waited_for_or_acted_on() {
    let again = |r: &R| {
        let mut p = Proofs::new(r.0.p.check().cloned());
        let out = p.restore(&r.0.b.list(), &resolve);
        (p, out)
    };
    let mut r = R::new();
    r.by("dev", "status=DONE commit=a").unwrap();
    // Under way: checked again, and not merged without a review.
    let (p, _) = again(&r);
    assert!(!p.next().unwrap().approved);
    r.pass();
    let (p, out) = again(&r);
    assert!(out.is_empty() && p.next().is_none());
    // Still the author's to leave alone, and a pass still lands it.
    r.0.p = p;
    assert!(r.by("dev", "review=pass commit=a").is_err());
    r.by("rev", "review=pass commit=a").unwrap();
    let (p, out) = again(&r);
    let job = p.next().unwrap();
    assert!(job.approved && job.by == "dev" && out.len() == 1);
    r.pass();
    let (p, out) = again(&r);
    assert!(out.is_empty() && p.next().is_none());
}

/// The pass was for the commit before: neither now nor after a recovery is it one
/// for work that got another commit without being called done.
#[test]
fn a_pass_does_not_go_over_to_another_commit_of_unfinished_work() {
    for (line, status) in [("status=WIP commit=B", "WIP"), ("commit=B open=x", FAILED)] {
        let mut r = R::new();
        r.by("dev", "status=DONE commit=a").unwrap();
        let ticket = r.0.p.next().unwrap().ticket;
        r.by("rev", "review=pass commit=a").unwrap();
        let v = Verdict {
            passed: false,
            how: "exit 1 after 2s".to_string(),
            last: String::new(),
            ready: None,
        };
        let (_, fields) = r.0.p.settle(ticket, &v).unwrap();
        r.0.b.set("m1", &fields, Some("atrium"), 2);
        assert_eq!(r.at(), (FAILED, "pass"));
        r.by("dev", &line.replace('B', B)).unwrap();
        assert_eq!(r.at(), (status, ""), "{line}");
        r.0.p = Proofs::new(r.0.p.check().cloned());
        r.0.p.restore(&r.0.b.list(), &resolve);
        r.by("dev", "status=DONE commit=b").unwrap();
        assert!(!r.0.p.next().unwrap().approved, "{line}");
    }
}

/// Without it a review is a note, by anybody and of anything.
#[test]
fn a_review_means_nothing_to_the_check_unless_it_is_waited_for() {
    let mut t = T::new();
    t.set("review=pass").unwrap();
    t.set("status=IN-REVIEW author=x").unwrap();
    t.set("status=DONE commit=a review=pass").unwrap();
    assert!(!t.p.next().unwrap().approved && t.at("author") == "x");
    t.end(true);
    t.set("review=fail").unwrap();
    assert_eq!((t.at("status"), t.at("review")), (DONE, "fail"));
    assert!(t.p.returned().is_empty());
}

#[test]
fn a_damaged_record_is_no_check_at_all() {
    let mut c = T::new().p.check().cloned().unwrap();
    assert_eq!(Check::from_json(&c.to_json()), Some(c.clone()));
    c.merge_into = Some("next".to_string());
    c.wait_for_review = true;
    assert_eq!(Check::from_json(&c.to_json()), Some(c.clone()));
    for bad in [
        r#"{"command":"","minutes":1,"base":"/w"}"#,
        r#"{"command":"t","minutes":0,"base":"/w"}"#,
        r#"{"command":"t","base":"/w"}"#,
        r#"{"command":"t","minutes":1,"base":"/w","merge_into":"-f"}"#,
        "true",
    ] {
        assert_eq!(Check::from_json(&json::parse(bad).unwrap()), None, "{bad}");
    }
}

/// The runs themselves, against a real repository.
#[cfg(unix)]
mod runs {
    use super::super::run::{merge, prepare, resolve, sweep, Running};
    use super::super::Ready;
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
                merge_into: None,
                wait_for_review: false,
            }
        }
        fn start(&self, command: &str, sha: &str) -> Running {
            self.start_with(&self.check(command), sha)
        }
        fn start_with(&self, check: &Check, sha: &str) -> Running {
            let job = Job {
                ticket: 1,
                key: "m1".to_string(),
                sha: sha.to_string(),
                by: String::new(),
                ..Job::default()
            };
            Running::start(check, &job, &self.dir()).unwrap()
        }
        fn run(&self, command: &str, sha: &str) -> Verdict {
            self.end(self.start(command, sha))
        }
        fn merge(&self, command: &str, sha: &str) -> Verdict {
            let check = Check {
                merge_into: Some("next".to_string()),
                ..self.check(command)
            };
            self.end(self.start_with(&check, sha))
        }
        /// A commit off `from` on no branch that is checked out.
        fn aside(&self, from: &str, file: &str, text: &str) -> String {
            let back = self.git(&["branch", "--show-current"]);
            self.git(&["checkout", "-q", "--detach", from]);
            let sha = self.commit(file, text);
            self.git(&["checkout", "-q", &back]);
            sha
        }
        fn end(&self, r: Running) -> Verdict {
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

    /// Two pieces of work that pass alone and not together: the second does not
    /// land, and the branch still passes.
    #[test]
    fn work_lands_on_what_landed_before_it_and_only_when_both_pass() {
        let r = Repo::new("land");
        let base = r.commit("f", "x");
        assert_eq!(prepare(&r.dir(), "next"), Ok(None));
        let next = || r.git(&["rev-parse", "next"]);
        assert_eq!(next(), base, "made where the human is");
        let one = r.aside(&base, "one", "");
        let two = r.aside(&base, "two", "");
        let three = r.aside(&base, "three", "");
        let not_both = "! test -e one || ! test -e two";
        let v = r.merge(not_both, &one);
        let landed = next();
        assert!(
            v.passed
                && r.git(&["show", "--format=%s", "-s", "next"])
                    .starts_with("Merge m1 (")
        );
        let tail = format!("s; merged into next as {}", &landed[..12]);
        assert!(v.how.ends_with(&tail), "{v:?}");
        assert!(r.run(not_both, &two).passed, "alone it is fine");
        let v = r.merge(not_both, &two);
        assert_eq!((v.kind(), next()), ("CheckFailed", landed.clone()));
        assert!(r.merge(not_both, &three).passed);
        assert_eq!(r.git(&["rev-parse", "next^"]), landed);
        // What is in it already is checked and changes nothing.
        let landed = next();
        assert!(r.merge(not_both, &one).passed && next() == landed);
        assert!(r.dir().join("f").exists() && !r.dir().join("one").exists());
    }

    #[test]
    fn a_conflict_names_the_files_and_changes_nothing() {
        let r = Repo::new("conflict");
        let base = r.commit("f", "x");
        prepare(&r.dir(), "next").unwrap();
        let (a, b) = (r.aside(&base, "f", "a"), r.aside(&base, "f", "b"));
        assert!(r.merge("true", &a).passed);
        let was = r.git(&["rev-parse", "next"]);
        let v = r.merge("true", &b);
        assert_eq!(
            (v.kind(), v.how.as_str(), v.last.as_str()),
            ("MergeConflict", "conflicts with next", "f")
        );
        assert_eq!(r.git(&["rev-parse", "next"]), was);
    }

    #[test]
    fn a_branch_somebody_is_on_or_that_is_gone_is_left_alone() {
        let r = Repo::new("branch");
        let base = r.commit("f", "x");
        let work = r.aside(&base, "g", "");
        let v = r.merge("true", &work);
        assert_eq!(v.kind(), "CheckNotRun");
        assert!(v.how.contains("no branch next"), "{v:?}");
        r.git(&["checkout", "-qb", "next"]);
        assert!(prepare(&r.dir(), "next")
            .unwrap_err()
            .contains("checked out in"));
        let v = r.merge("true", &work);
        assert_eq!(v.kind(), "CheckNotRun");
        assert!(v.how.contains("checked out in"), "{v:?}");
        assert_eq!(r.git(&["rev-parse", "next"]), base);
        // Taken up while the check runs: seen before it is moved.
        r.git(&["checkout", "-q", "--detach"]);
        let v = r.merge(
            &format!("git -C {} checkout -q next", r.dir().display()),
            &work,
        );
        assert!(!v.passed && v.how.contains("checked out in"), "{v:?}");
        assert_eq!(r.git(&["rev-parse", "next"]), base);
        for bad in ["a..b", "a b", "x.lock", "@{-1}"] {
            assert!(prepare(&r.dir(), bad).is_err(), "{bad}");
        }
    }

    /// Somebody else's commit on the branch while a check ran is kept, and what
    /// lands was checked with it.
    #[test]
    fn a_branch_that_moved_is_checked_again_and_nothing_on_it_is_lost() {
        let r = Repo::new("moved");
        let base = r.commit("f", "x");
        prepare(&r.dir(), "next").unwrap();
        let theirs = r.aside(&base, "theirs", "");
        let work = r.aside(&base, "g", "");
        let runs = r.0.join("runs");
        let command = format!(
            "ls >> {0}; git -C {1} update-ref refs/heads/next {theirs}; echo - >> {0}",
            runs.display(),
            r.dir().display(),
        );
        // The first run moves it. The second starts from there, moves nothing.
        let v = r.merge(&command, &work);
        assert!(v.passed, "{v:?}");
        let runs = std::fs::read_to_string(runs).unwrap();
        let each: Vec<bool> = runs
            .split_terminator("-\n")
            .map(|x| x.contains("theirs"))
            .collect();
        assert_eq!(each, [false, true]);
        r.git(&["merge-base", "--is-ancestor", &theirs, "next"]);
        r.git(&["merge-base", "--is-ancestor", &work, "next"]);
        // One that is moved every time is given up on.
        let endless = format!(
            "git -C {} update-ref refs/heads/next $(git commit-tree -p next -m y next^{{tree}})",
            r.dir().display()
        );
        r.git(&["config", "user.name", "t"]);
        r.git(&["config", "user.email", "t@example.invalid"]);
        let v = r.merge(&endless, &r.aside(&base, "h", ""));
        assert!(!v.passed && v.how.contains("kept changing"), "{v:?}");
    }

    #[test]
    fn a_merge_whose_checkout_is_gone_is_not_made_in_the_repository_around_it() {
        let r = Repo::new("gone");
        let base = r.commit("f", "x");
        let sha = r.aside(&base, "g", "");
        let dir = r.dir().join("wt/tree");
        std::fs::create_dir_all(&dir).unwrap();
        let job = Job {
            ticket: 1,
            key: "m1".to_string(),
            sha,
            by: String::new(),
            ..Job::default()
        };
        let until = Instant::now() + Duration::from_secs(20);
        assert!(merge(&dir, "next", &job, until, &Default::default()).is_err());
        assert_eq!(r.git(&["rev-parse", "HEAD"]), base);
    }

    /// Checked once, merged when it was reviewed, and checked again only if
    /// something else landed in between.
    #[test]
    fn what_waits_is_merged_as_it_was_checked_unless_the_branch_moved() {
        let r = Repo::new("waits");
        let base = r.commit("f", "x");
        prepare(&r.dir(), "next").unwrap();
        let runs = r.0.join("runs");
        let check = Check {
            merge_into: Some("next".to_string()),
            wait_for_review: true,
            ..r.check(&format!("echo x >> {}", runs.display()))
        };
        let go = |sha: &str, approved: bool, ready: Option<Ready>| {
            let job = Job {
                ticket: 1,
                key: "m1".to_string(),
                sha: sha.to_string(),
                approved,
                ready,
                ..Job::default()
            };
            r.end(Running::start(&check, &job, &r.dir()).unwrap())
        };
        let ran = || std::fs::read_to_string(&runs).unwrap().len() / 2;
        let next = || r.git(&["rev-parse", "next"]);
        let (one, two) = (r.aside(&base, "one", ""), r.aside(&base, "two", ""));
        let (a, b) = (go(&one, false, None), go(&two, false, None));
        assert!(a.passed && b.passed && a.ready.is_some());
        assert_eq!((next(), ran()), (base.clone(), 2), "nothing landed");
        let v = go(&one, true, a.ready.clone());
        assert!(v.passed && v.how.contains("merged into next"), "{v:?}");
        assert_eq!((next(), ran()), (a.ready.unwrap().merged, 2), "as checked");
        let was = b.ready.clone().unwrap().merged;
        let v = go(&two, true, b.ready);
        assert!(v.passed && v.ready.is_none(), "{v:?}");
        assert_eq!(ran(), 3, "with what landed before it");
        assert_ne!(next(), was);
        assert_eq!(r.git(&["ls-tree", "--name-only", "next"]), "f\none\ntwo");
    }

    #[test]
    fn a_branch_from_before_is_used_and_what_is_new_on_it_is_said() {
        let r = Repo::new("before");
        let base = r.commit("f", "x");
        prepare(&r.dir(), "next").unwrap();
        assert_eq!(prepare(&r.dir(), "next"), Ok(None));
        assert!(r.merge("true", &r.aside(&base, "g", "")).passed);
        let note = prepare(&r.dir(), "next").unwrap().unwrap();
        assert!(note.contains("2 commit(s)"), "{note}");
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
