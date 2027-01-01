use super::read::{change_of, write};
use super::*;
use crate::proof::Verdict;

fn entry(fields: &[(&str, &str)], held: Option<&str>) -> Entry {
    Entry {
        fields: fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        claimed_by: held.map(str::to_string),
        ..Entry::default()
    }
}

/// A recorder that has seen `lead` and `dev`.
fn recorder() -> Recorder {
    let mut r = Recorder::new(Some(Book::new("r1".to_string())));
    r.seen("lead", "claude", None, 1_000);
    r.seen("dev", "claude", Some("s-dev"), 1_000);
    r
}

fn claims(r: &mut Recorder) -> Vec<Claim> {
    r.take().claims
}

#[test]
fn off_it_keeps_nothing() {
    let mut r = Recorder::new(None);
    r.seen("dev", "claude", None, 1);
    let done = entry(&[("status", "DONE")], None);
    r.took_up("m", "dev", 1);
    r.wrote("m", (None, &done), "dev", false, 2);
    r.verdict("m", "accept", "", "atrium", 3);
    r.rest(4);
    assert!(r.take().is_empty());
}

#[test]
fn a_claim_is_kept_once_with_who_did_it_how_long_and_what_it_was() {
    let mut r = recorder();
    let todo = entry(&[("status", "TODO"), ("kind", "Fix "), ("size", "S")], None);
    r.wrote("m", (None, &todo), "lead", false, 2_000);
    r.took_up("m", "dev", 5_000);
    r.took_up("n", "dev", 6_000);
    let mut done = entry(
        &[("status", "DONE"), ("kind", "Fix "), ("size", "S")],
        Some("dev"),
    );
    // The lead ticks it off; it is dev's work all the same.
    r.wrote("m", (Some(&todo), &done), "lead", false, 65_000);
    let c = claims(&mut r).remove(0);
    assert_eq!((c.agent.as_str(), c.attempt, c.also_open), ("dev", 1, 1));
    assert_eq!((c.took_ms, c.checked), (Some(60_000), false));
    let f = |k: &str| c.facets[k].as_str();
    assert_eq!((f("task_kind"), f("size_band")), ("fix", "small"));
    assert_eq!((f("attempt"), f("prior_rejection")), ("first", "none"));
    // Said again, or remarked on: not a second one.
    let was = done.clone();
    done.fields.insert("open".to_string(), "x".to_string());
    r.wrote("m", (Some(&was), &done), "dev", false, 66_000);
    assert!(claims(&mut r).is_empty());
    // A human ticking off what no agent held is nobody's.
    let human = entry(&[("status", "DONE")], None);
    r.wrote("h", (None, &human), "operator", false, 66_000);
    assert!(claims(&mut r).is_empty());
}

/// Reviewed work goes back to CHECKING to be merged: still the one attempt.
#[test]
fn a_review_that_lets_work_land_is_not_another_attempt() {
    let mut r = recorder();
    let at = |status: &str, review: &str| {
        entry(
            &[("status", status), ("commit", "aa"), ("review", review)],
            None,
        )
    };
    let steps = [
        (at("CHECKING", "pending"), "dev"),
        (at("REVIEW-FAILED", "fail"), "lead"),
        (at("IN-REVIEW", "pending"), "dev"),
        (at("CHECKING", "pass"), "lead"),
    ];
    let mut was = entry(&[("status", "WIP")], None);
    for (n, (is, by)) in steps.iter().enumerate() {
        r.wrote("m", (Some(&was), is), by, true, 1000 * (n as u64 + 1));
        was = is.clone();
    }
    let p = r.take();
    assert_eq!(p.claims.len(), 1);
    let said: Vec<_> = p
        .said
        .iter()
        .map(|s| (s.verdict.as_str(), s.attempt))
        .collect();
    assert_eq!(said, [("ReviewFailed", 1), ("accept", 1)]);
}

#[test]
fn under_a_check_an_attempt_is_a_commit_atrium_is_checking() {
    let mut r = recorder();
    let wip = entry(&[("status", "WIP")], None);
    let first = entry(&[("status", "CHECKING"), ("commit", "aa")], None);
    r.wrote("m", (None, &wip), "dev", true, 10_000);
    r.wrote("m", (Some(&wip), &first), "dev", true, 20_000);
    r.wrote("m", (Some(&first), &first), "dev", true, 21_000);
    let c = claims(&mut r);
    assert_eq!(
        (c.len(), c[0].took_ms, c[0].checked),
        (1, Some(10_000), true)
    );
    let failed = Verdict {
        passed: false,
        how: "exit 1 after 4s".to_string(),
        last: String::new(),
        ready: None,
    };
    r.verdict("m", failed.kind(), &failed.how, "atrium", 30_000);
    // A reviewer cannot make it one that passed.
    let bad = entry(&[("status", "CHECK-FAILED"), ("commit", "aa")], None);
    let mut nice = bad.clone();
    nice.fields.insert("review".to_string(), "pass".to_string());
    r.wrote("m", (Some(&bad), &nice), "lead", true, 31_000);
    let said = r.take().said;
    assert_eq!(said.len(), 1);
    assert_eq!(
        (said[0].verdict.as_str(), said[0].attempt),
        ("CheckFailed", 1)
    );
    // The fix is a second attempt, from where the first ended.
    let second = entry(&[("status", "CHECKING"), ("commit", "bb")], None);
    r.wrote("m", (Some(&nice), &second), "dev", true, 50_000);
    let c = claims(&mut r).remove(0);
    assert_eq!((c.attempt, c.took_ms), (2, Some(30_000)));
    assert_eq!(c.facets["attempt"], "retry");
    assert_eq!(c.facets["prior_rejection"], "CheckFailed");
    // DONE for a commit that had passed before is no new attempt.
    let done = entry(&[("status", "DONE"), ("commit", "bb")], None);
    r.wrote("m", (Some(&wip), &done), "dev", true, 60_000);
    assert!(claims(&mut r).is_empty());
}

#[test]
fn a_verdict_of_nothing_recorded_is_dropped_and_a_review_counts() {
    let mut r = recorder();
    r.verdict("m", "accept", "", "atrium", 1);
    let done = entry(&[("status", "DONE")], None);
    let fail = entry(&[("status", "DONE"), ("review", "FAIL")], None);
    r.wrote("m", (None, &done), "dev", false, 2);
    r.wrote("m", (Some(&done), &fail), "lead", false, 3);
    let said = r.take().said;
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].verdict, "ReviewFailed");
}

#[test]
fn an_item_taken_off_and_put_back_goes_on_counting_with_a_clean_slate() {
    let mut r = recorder();
    let done = entry(&[("status", "DONE")], None);
    for verdict in ["ReviewFailed", "CheckNotRun"] {
        r.wrote("m", (None, &done), "dev", false, 2);
        r.verdict("m", verdict, "could not open /home/me/x", "atrium", 3);
        let Pending { claims, said, .. } = r.take();
        assert_eq!(claims[0].facets["prior_rejection"], "none");
        assert_eq!(said[0].how.is_empty(), verdict == "CheckNotRun");
        if verdict == "ReviewFailed" {
            r.forget("m");
        }
    }
    r.wrote("m", (None, &done), "dev", false, 4);
    let c = claims(&mut r).remove(0);
    assert_eq!(
        (c.attempt, c.facets["prior_rejection"].as_str()),
        (3, "none")
    );
}

#[test]
fn what_kept_a_check_from_running_is_not_the_works_fault() {
    let kind = |passed, how: &str| {
        let v = Verdict {
            passed,
            how: how.to_string(),
            last: String::new(),
            ready: None,
        };
        v.kind()
    };
    assert_eq!(kind(true, "in 3s"), "accept");
    assert_eq!(kind(false, "took longer than 5 min"), "TimedOut");
    assert_eq!(kind(false, "killed by a signal after 2s"), "CheckFailed");
    assert_eq!(kind(false, "could not check the commit out"), "CheckNotRun");
}

#[test]
fn the_book_survives_a_restart_and_a_damaged_one_is_none() {
    let mut r = recorder();
    let done = entry(&[("status", "DONE")], None);
    r.wrote("m", (None, &done), "dev", false, 2);
    r.verdict("m", "ReviewFailed", "review", "lead", 3);
    let mut book = r.book.unwrap();
    book.marks.insert("s-dev".to_string(), 12);
    let text = book.to_json().to_string();
    let back = Book::from_json(&json::parse(&text).unwrap());
    assert_eq!(back, Some(book));
    for bad in ["{}", r#"{"run":"r","marks":{"a":-1},"items":{}}"#] {
        assert_eq!(Book::from_json(&json::parse(bad).unwrap()), None, "{bad}");
    }
}

#[test]
fn a_commit_is_told_by_its_size_and_first_word_only() {
    let v = change_of(
        "feat(ctl)!: secret plan\n\n10\t2\tsrc/a b.rs\n-\t-\tlogo.png\n1\t0\tREADME.md\n",
    );
    let text = v.to_string();
    assert_eq!(
        text,
        r#"{"kind":"feature","files":3,"lines_added":11,"lines_removed":2,"main_extension":"rs"}"#
    );
    for subject in ["Acme: x", "https://x: y", "no prefix", "fix it: c", ""] {
        let v = change_of(&format!("{subject}\n"));
        assert_eq!(v.get("kind"), Some(&Value::Null), "{subject}");
    }
}

/// The whole of it on files: two attempts, each with its own share of one
/// transcript, a subagent's in it, and the verdicts on them.
#[test]
fn attempts_are_written_with_their_own_share_and_read_back_as_rows() {
    let dir = std::env::temp_dir().join(format!("atrium-records-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("p/-x/s-dev/subagents")).unwrap();
    let transcript = dir.join("p/-x/s-dev.jsonl");
    let line = |id: &str, model: &str, n: u64| {
        format!(
            r#"{{"type":"assistant","message":{{"id":"{id}","model":"{model}","usage":{{"output_tokens":{n}}}}}}}"#
        ) + "\n"
    };
    let (sonnet, haiku) = ("claude-sonnet-5-6", "claude-haiku-5-5");
    let mut own = line("a", sonnet, 100_000);
    std::fs::write(&transcript, &own).unwrap();
    let sub = dir.join("p/-x/s-dev/subagents/x.jsonl");
    std::fs::write(sub, line("s", haiku, 200_000)).unwrap();
    let mut r = recorder();
    let out = dir.join("state/records.jsonl");
    let go = |r: &mut Recorder| {
        let pending = r.take();
        let book = r.book.as_mut().unwrap();
        book.marks = write(&out, &dir, &[dir.join("p")], book, &pending).unwrap();
    };
    let one = entry(
        &[("status", "CHECKING"), ("commit", "aa"), ("kind", "fix")],
        None,
    );
    r.wrote("m", (None, &one), "dev", true, 61_000);
    r.verdict("m", "CheckFailed", "exit 1 after 2s", "atrium", 62_000);
    go(&mut r);
    own.push_str(&line("b", sonnet, 50_000));
    std::fs::write(&transcript, &own).unwrap();
    let two = entry(
        &[("status", "CHECKING"), ("commit", "bb"), ("kind", "fix")],
        None,
    );
    r.wrote("m", (Some(&one), &two), "dev", true, 121_000);
    go(&mut r);
    let read = || report::read(&std::fs::read_to_string(&out).unwrap());
    let got = read();
    assert_eq!((got.rows.len(), got.bad), (2, 0));
    let json = report::to_jsonl(&got.rows);
    let row = |i: usize| json::parse(json.lines().nth(i).unwrap()).unwrap();
    let num = |i: usize, k: &str| row(i).get(k).unwrap().as_i64().unwrap();
    // $1.00 of its own and $0.10 of its subagent's; then $0.50.
    assert_eq!(num(0, "cost_micro_cents"), 110_000_000);
    assert_eq!(num(1, "cost_micro_cents"), 50_000_000);
    assert_eq!(num(0, "completion_tokens"), 300_000);
    let text = |i: usize, k: &str| row(i).get(k).unwrap().as_str().unwrap().to_string();
    assert_eq!(text(0, "model"), sonnet, "the agent's, not its subagent's");
    assert_eq!(text(0, "verdict"), "CheckFailed");
    assert_eq!(text(1, "verdict"), "unproven");
    assert_eq!(row(1).get("rejection_kind"), Some(&Value::Null));
    r.verdict("m", "accept", "in 2s", "atrium", 122_000);
    // Finished in the same breath: no spend of its own, and still its model's.
    let also = entry(&[("status", "DONE"), ("kind", "docs")], None);
    r.wrote("n", (None, &also), "dev", false, 122_000);
    go(&mut r);
    // What a crash cut off is left out, and the rest is read.
    std::fs::write(&out, std::fs::read_to_string(&out).unwrap() + "{\"event\":").unwrap();
    let got = read();
    assert_eq!((got.rows.len(), got.bad), (3, 1));
    let json = report::to_jsonl(&got.rows);
    let last = json::parse(json.lines().last().unwrap()).unwrap();
    assert_eq!(last.get("model").unwrap().as_str(), Some(sonnet));
    assert_eq!(last.get("cost_micro_cents").unwrap().as_i64(), Some(0));
    let table = report::table(&got);
    let cells: Vec<&str> = table.lines().nth(2).unwrap().split_whitespace().collect();
    assert_eq!(
        cells,
        ["fix", sonnet, "1", "1", "0", "0", "0", "$1.60", "-", "2"]
    );
    assert!(!table.contains("do not say"), "{table}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&out), mode(out.parent().unwrap())), (0o600, 0o700));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A reviewer's spend is on the item it gave its word on, a lead's on none, and
/// neither is counted twice or taken from the one who did the work.
#[test]
fn reviews_and_leading_are_counted_beside_the_building() {
    let dir = std::env::temp_dir().join(format!("atrium-reviews-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("p/-x")).unwrap();
    // `n` answers of a dollar each.
    let spent = |who: &str, n: usize| {
        let line = |i| {
            format!(
                r#"{{"type":"assistant","message":{{"id":"{who}{i}","model":"claude-sonnet-5-6","usage":{{"output_tokens":100000}}}}}}"#
            ) + "\n"
        };
        let text: String = (0..n).map(line).collect();
        std::fs::write(dir.join(format!("p/-x/s-{who}.jsonl")), text).unwrap();
    };
    let mut r = recorder();
    r.seen("lead", "claude", Some("s-lead"), 1_000);
    r.seen("rae", "claude", Some("s-rae"), 1_000);
    r.seen("cody", "codex", None, 1_000);
    r.seen("sh", "sh", None, 1_000);
    let file = dir.join("records.jsonl");
    let go = |r: &mut Recorder| {
        let pending = r.take();
        let book = r.book.as_mut().unwrap();
        book.marks = write(&file, &dir, &[dir.join("p")], book, &pending).unwrap();
        report::read(&std::fs::read_to_string(&file).unwrap())
    };
    let e = |review: &str| {
        entry(
            &[("status", "DONE"), ("kind", "fix"), ("review", review)],
            Some("dev"),
        )
    };
    spent("dev", 1);
    spent("rae", 2);
    spent("lead", 1);
    r.wrote("m", (None, &e("")), "dev", false, 2);
    r.wrote("m", (Some(&e("")), &e("wanted")), "dev", false, 3);
    r.wrote("m", (Some(&e("wanted")), &e("fail")), "rae", false, 4);
    // Its own word on its own work is no review.
    r.wrote("m", (Some(&e("fail")), &e("ok")), "dev", false, 5);
    // Nor is one of an item nobody finished.
    let ok = entry(&[("review", "ok")], None);
    r.wrote("n", (None, &ok), "rae", false, 6);
    go(&mut r);
    spent("rae", 3);
    r.wrote("m", (Some(&e("wanted")), &e("pass")), "rae", false, 7);
    let got = go(&mut r);
    let row = json::parse(report::to_jsonl(&got.rows).trim()).unwrap();
    let num = |k: &str| row.get(k).unwrap().as_i64();
    assert_eq!(num("cost_micro_cents"), Some(100_000_000));
    assert_eq!(num("review_micro_cents"), Some(300_000_000));
    assert_eq!(num("reviews"), Some(2));
    assert!(got.rest.is_empty());
    r.rest(8);
    let got = go(&mut r);
    let rest: Vec<_> = got.rest.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    assert_eq!(rest, [("cody", None), ("lead", Some(1.0))], "no shell");
    let table = report::table(&got);
    let line = table.lines().nth(1).unwrap();
    assert!(line.contains("$1.00") && line.contains("$3.00"), "{table}");
    assert!(table.contains("in all: unknown"), "{table}");
    // Ended again, after a recovery: nothing twice.
    r.rest(9);
    let mut again = go(&mut r);
    again.rest.remove("cody");
    let table = report::table(&again);
    let end = "on no item, such as leading: $1.00 (lead $1.00)\nin all: $5.00\n";
    assert!(table.ends_with(end), "{table}");
    let _ = std::fs::remove_dir_all(&dir);
}
