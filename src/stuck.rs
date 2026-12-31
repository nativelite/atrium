//! Is an agent going round in circles? Off unless the fleet file sets
//! `stuck_after`.
//!
//! The evidence is the claude session's own transcript: each tool call and what
//! came back. The same call with the same result, again and again, is an agent
//! that is not getting anywhere. A test that fails with one failure fewer is
//! progress, so results are compared whole, all but what differs from run to
//! run by itself ([`steady`]).
//!
//! Nothing here reads a clock or a pane; [`Reader::read`] reads the transcript.

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use json::Value;

/// What `stuck_after` may be: fewer than three is any retry.
pub const AFTER: std::ops::RangeInclusive<usize> = 3..=20;

/// A failing step counts among this many times `after` of the last calls: the
/// attempts between two runs of it are part of going in circles.
const FAILED_WINDOW: usize = 10;
/// One that succeeds needs twice as many repeats, almost in a row: looking at
/// the same thing now and then is ordinary work.
const OK_REPEATS: usize = 2;
const OK_WINDOW: usize = 3;

/// The most of a transcript read at once; further behind, the rest is skipped.
const READ_CAP: u64 = 4 * 1024 * 1024;

/// The same step, with the same result, this many times.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repeat {
    pub step: String,
    pub result: String,
    pub times: usize,
    pub failed: bool,
}

/// What a read found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub repeat: Option<Repeat>,
    /// The turn was interrupted.
    pub interrupted: bool,
    /// Something was asked or done; after the interrupt, if there was one.
    pub moved: bool,
}

#[derive(Debug)]
struct Call {
    step: String,
    key: u64,
    /// Repeating it is how an agent waits.
    waits: bool,
    /// It polls something outside: repeating it is fine for as long as it
    /// succeeds.
    polls: bool,
}

/// Follows one session's transcript.
#[derive(Debug, Default)]
pub struct Reader {
    session: Option<String>,
    offset: u64,
    since: u64,
    partial: Vec<u8>,
    open: HashMap<String, Call>,
    /// The last results: a fingerprint, and whether it failed.
    recent: VecDeque<(u64, bool)>,
}

fn hash(parts: &[&str]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut h);
    h.finish()
}

/// `text` without what changes between two identical runs: how long it took, a
/// clock, an address, a long number (a pid, a timestamp). Shorter numbers stay:
/// they count failures and name lines.
pub fn steady(text: &str) -> String {
    let b = text.as_bytes();
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let word = |c: Option<&u8>| c.is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_');
    let mut out = String::with_capacity(text.len());
    let (mut i, mut from) = (0, 0);
    while i < b.len() {
        if !b[i].is_ascii_digit() || (i > 0 && word(b.get(i - 1))) {
            i += 1;
            continue;
        }
        let n = digits(i);
        let mut end = i + n;
        let mut drop = n >= 5;
        if b[i] == b'0' && b.get(i + 1) == Some(&b'x') {
            end = i + 2;
            end += b[end..]
                .iter()
                .take_while(|c| c.is_ascii_hexdigit())
                .count();
            drop = true;
        } else if n == 2
            && b.get(i + 2) == Some(&b':')
            && digits(i + 3) == 2
            && b.get(i + 5) == Some(&b':')
            && digits(i + 6) == 2
        {
            end = i + 8;
            drop = true;
        }
        if b.get(end) == Some(&b'.') && digits(end + 1) > 0 {
            end += 1 + digits(end + 1);
        }
        let unit = end + usize::from(b.get(end) == Some(&b' '));
        for u in ["ms", "s", "m", "min", "us", "ns"] {
            if b[unit.min(b.len())..].starts_with(u.as_bytes()) && !word(b.get(unit + u.len())) {
                end = unit + u.len();
                drop = true;
                break;
            }
        }
        if drop {
            out.push_str(&text[from..i]);
            out.push('#');
            from = end;
        }
        i = end;
    }
    out.push_str(&text[from..]);
    out
}

/// One line of plain text, cut to `max` characters.
fn clip(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = flat.trim();
    if flat.chars().count() <= max {
        return flat.to_string();
    }
    let cut: String = flat.chars().take(max - 1).collect();
    format!("{cut}…")
}

/// Does a shell command line run `program` as one of its commands? Only the
/// first word after a separator (`;`, `&`, `|`, `(`, newline, …) counts, so
/// `grep "pass through " src` does not run `gh`.
fn runs_program(command: &str, program: &str) -> bool {
    command
        .split([';', '&', '|', '(', ')', '{', '}', '\n', '`'])
        .filter_map(|part| {
            part.split_whitespace()
                // `FOO=1 gh …`, `sudo gh …`, `do gh …`: skip the prefix.
                .find(|w| {
                    !w.contains('=')
                        && !matches!(*w, "sudo" | "env" | "time" | "nice" | "do" | "then")
                })
        })
        .any(|first| first == program || first.ends_with(&format!("/{program}")))
}

fn call_of(block: &Value) -> Option<(String, Call)> {
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let id = text(block, "id")?;
    let name = text(block, "name")?;
    let input = block.get("input")?;
    let command = text(input, "command");
    let about = ["file_path", "path", "pattern", "url", "query"]
        .iter()
        .find_map(|k| text(input, k));
    let runs = |what: &str| command.as_ref().is_some_and(|c| c.contains(what));
    let waits = name.contains("atrium")
        || ["TaskOutput", "BashOutput", "TaskGet", "TaskList", "Monitor"].contains(&name.as_str())
        || runs("atrium ctl");
    let polls = command
        .as_deref()
        .is_some_and(|c| runs_program(c, "sleep") || runs_program(c, "gh"));
    let step = match (&command, about) {
        (Some(c), _) => clip(c, 80),
        (None, Some(a)) => clip(&format!("{name} {a}"), 80),
        (None, None) => clip(&name, 80),
    };
    // Claude words a command's description anew each time it runs it, and may
    // give it longer: neither makes it another step.
    let what = match input {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter(|(k, _)| k != "description" && k != "timeout")
                .cloned()
                .collect(),
        ),
        other => other.clone(),
    };
    let key = hash(&[&name, &what.to_string()]);
    Some((
        id,
        Call {
            step,
            key,
            waits,
            polls,
        },
    ))
}

/// The text of a tool's result or of a message.
fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .map(|p| match p.get("text").and_then(Value::as_str) {
                Some(t) => t.to_string(),
                None => p.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

const CUT: &str = "[Request interrupted by user";

/// Does the transcript this is the end of stop at an interrupted turn?
pub fn cut_short(text: &str) -> bool {
    text.lines()
        .rev()
        .filter_map(|l| json::parse(l).ok())
        .find(|v| {
            let kind = v.get("type").and_then(Value::as_str);
            matches!(kind, Some("user" | "assistant"))
        })
        .is_some_and(|v| text_of(v.get("message").and_then(|m| m.get("content"))).contains(CUT))
}

impl Reader {
    /// Read what `session`'s transcript gained since the last read. What is
    /// older than `since` (ms, the pane's launch) is history: a resumed
    /// conversation is not judged by what it did before.
    pub fn read(
        &mut self,
        session: &str,
        path: &Path,
        after: usize,
        since: u64,
    ) -> std::io::Result<Seen> {
        let mut file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        if self.session.as_deref() != Some(session) {
            *self = Reader {
                session: Some(session.to_string()),
                offset: len.saturating_sub(READ_CAP),
                since,
                ..Reader::default()
            };
        }
        if len < self.offset || len - self.offset > READ_CAP {
            self.offset = len;
            self.partial.clear();
        }
        let mut bytes = std::mem::take(&mut self.partial);
        file.seek(SeekFrom::Start(self.offset))?;
        self.offset += file.take(len - self.offset).read_to_end(&mut bytes)? as u64;
        let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        self.partial = bytes.split_off(whole);
        // A line that never ends is not kept for ever.
        if self.partial.len() as u64 > READ_CAP {
            self.partial.clear();
        }
        let mut seen = Seen::default();
        for line in String::from_utf8_lossy(&bytes).lines() {
            self.line(line, after, &mut seen);
        }
        Ok(seen)
    }

    fn line(&mut self, line: &str, after: usize, seen: &mut Seen) {
        let Ok(v) = json::parse(line) else { return };
        let flag = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
        if flag("isSidechain") || flag("isMeta") {
            return;
        }
        let at = v.get("timestamp").and_then(Value::as_str);
        if at
            .and_then(agsess::claude::parse_ts)
            .is_some_and(|at| at < self.since)
        {
            return;
        }
        let content = v.get("message").and_then(|m| m.get("content"));
        let blocks = content.and_then(Value::as_array).unwrap_or(&[]);
        let kind = |b: &Value, k: &str| b.get("type").and_then(Value::as_str) == Some(k);
        match v.get("type").and_then(Value::as_str) {
            Some("assistant") => {
                for (id, call) in blocks
                    .iter()
                    .filter(|b| kind(b, "tool_use"))
                    .filter_map(call_of)
                {
                    // A call cut off never gets its result.
                    if self.open.len() >= 256 {
                        self.open.clear();
                    }
                    self.open.insert(id, call);
                    seen.moved = true;
                }
            }
            Some("user") => {
                let mut results = false;
                for b in blocks.iter().filter(|b| kind(b, "tool_result")) {
                    results = true;
                    self.result(b, after, seen);
                }
                if results {
                    return;
                }
                if text_of(content).contains(CUT) {
                    seen.interrupted = true;
                    seen.moved = false;
                } else {
                    // Someone gave it new direction: what it did before is over.
                    seen.moved = true;
                    self.recent.clear();
                }
            }
            _ => {}
        }
    }

    fn result(&mut self, block: &Value, after: usize, seen: &mut Seen) {
        let id = block.get("tool_use_id").and_then(Value::as_str);
        let Some(call) = id.and_then(|id| self.open.remove(id)) else {
            return;
        };
        if call.waits {
            return;
        }
        let failed = block.get("is_error").and_then(Value::as_bool) == Some(true);
        let text = text_of(block.get("content"));
        let print = hash(&[&call.key.to_string(), &steady(&text)]);
        self.recent.push_back((print, failed));
        while self.recent.len() > after * FAILED_WINDOW {
            self.recent.pop_front();
        }
        let (need, window) = if failed {
            (after, after * FAILED_WINDOW)
        } else {
            (after * OK_REPEATS, after * OK_WINDOW)
        };
        let times = self
            .recent
            .iter()
            .rev()
            .take(window)
            .filter(|r| **r == (print, failed))
            .count();
        if times >= need && (failed || !call.polls) {
            // It is judged afresh from here.
            self.recent.clear();
            let last = text.lines().rev().find(|l| !l.trim().is_empty());
            seen.repeat = Some(Repeat {
                step: call.step,
                result: clip(last.unwrap_or("(no output)"), 120),
                times,
                failed,
            });
        }
    }
}

static SESSION_AFTER: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();

/// Record the fleet's `stuck_after` for the session. First call wins.
pub fn set_session_after(after: Option<usize>) {
    let _ = SESSION_AFTER.set(after);
}

/// After how many repeats an agent is paused; `None` (the default): never.
pub fn session_after() -> Option<usize> {
    SESSION_AFTER.get().copied().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(s: &str) -> String {
        Value::String(s.to_string()).to_string()
    }

    /// One call and its result, as Claude Code writes them.
    fn step(id: usize, command: &str, result: &str, failed: bool) -> String {
        format!(
            "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"t{id}\",\"name\":\"Bash\",\"input\":{{\"command\":{},\"description\":\"Attempt {id}\"}}}}]}}}}\n\
             {{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"t{id}\",\"is_error\":{failed},\"content\":{}}}]}}}}\n",
            q(command),
            q(result)
        )
    }

    fn feed(r: &mut Reader, text: &str, after: usize) -> Seen {
        let mut seen = Seen::default();
        for l in text.lines() {
            r.line(l, after, &mut seen);
        }
        seen
    }

    /// The index of the step that is called stuck, of `n` made by `make`.
    fn trips(n: usize, make: impl Fn(usize) -> String) -> Option<usize> {
        let mut r = Reader::default();
        (1..=n).find(|i| feed(&mut r, &make(*i), 5).repeat.is_some())
    }

    #[test]
    fn only_a_command_that_runs_gh_or_sleep_polls() {
        for c in [
            "gh pr checks 3",
            "sleep 30 && gh run view",
            "cd x; gh api y",
            "GH_PAGER= gh pr view",
            "while true; do gh run list; sleep 5; done",
            "/usr/bin/sleep 5",
        ] {
            assert!(runs_program(c, "gh") || runs_program(c, "sleep"), "{c}");
        }
        for c in [
            "grep -rn \"pass through \" src",
            "echo high enough",
            "cargo test sleep_",
        ] {
            assert!(!runs_program(c, "gh") && !runs_program(c, "sleep"), "{c}");
        }
        // A successful repeat of a search that merely says "through " is stuck.
        let same = |i: usize| {
            step(
                i,
                "grep -rn \"pass through \" src",
                "src/a.rs:1: pass through ",
                false,
            )
        };
        assert!(trips(30, same).is_some());
    }

    #[test]
    fn the_same_failure_is_stuck_and_a_changing_one_is_progress() {
        let fail = |i: usize| {
            let out = format!("Exit code 101\nfinished in 0.{i}s (pid 1234{i})\n3 failed");
            step(i, "cargo test", &out, true)
        };
        assert_eq!(trips(20, fail), Some(5));
        // With other work between the runs, as an agent really does it.
        let between = |i: usize| {
            let n = i.to_string();
            fail(i) + &step(100 + i, &format!("sed {n}"), &n, false)
        };
        assert_eq!(trips(20, between), Some(5));
        let fewer = |i: usize| step(i, "cargo test", &format!("{} failed", 30 - i), true);
        assert_eq!(trips(20, fewer), None);
        let moving = |i: usize| step(i, "cargo test", &format!("error at a.rs:{i}:9"), true);
        assert_eq!(trips(20, moving), None);
        let other = |i: usize| step(i, &format!("cat {i}"), "No such file", true);
        assert_eq!(trips(20, other), None);
    }

    #[test]
    fn a_success_needs_twice_as_many_almost_in_a_row_and_waiting_never_counts() {
        assert_eq!(trips(30, |i| step(i, "git diff", "", false)), Some(10));
        let now_and_then = |i: usize| {
            let work = |k: usize| step(100 * i + k, &format!("echo {i} {k}"), "x", false);
            step(i, "git status", "clean", false) + &work(1) + &work(2)
        };
        assert_eq!(trips(40, now_and_then), None);
        assert_eq!(trips(40, |i| step(i, "sleep 30; cat log", "", false)), None);
        assert_eq!(
            trips(40, |i| step(i, "gh run view 7", "in_progress", false)),
            None
        );
        assert_eq!(
            trips(40, |i| step(i, "atrium ctl wait dev", "timed out", true)),
            None
        );
        assert_eq!(
            trips(40, |i| step(i, "gh run view 7", "not found", true)),
            Some(5)
        );
    }

    #[test]
    fn what_is_said_is_one_short_line_of_each() {
        let mut r = Reader::default();
        let long = format!("cargo test\n{}", "x".repeat(200));
        let seen = (0..3)
            .map(|i| feed(&mut r, &step(i, &long, "a\n\u{1b}[31mboom\n\n", true), 3))
            .last()
            .unwrap();
        let said = seen.repeat.unwrap();
        assert_eq!((said.times, said.failed), (3, true));
        assert_eq!(said.step.chars().count(), 80);
        assert_eq!(said.result, "[31mboom");
        assert!(!said.step.contains('\n'));
    }

    #[test]
    fn new_direction_starts_afresh_and_an_interrupt_is_not_direction() {
        let user = |t: &str| {
            format!(
                "{{\"type\":\"user\",\"message\":{{\"content\":{}}}}}\n",
                q(t)
            )
        };
        let fail = |i| step(i, "make", "no", true);
        let mut r = Reader::default();
        for i in 0..4 {
            feed(&mut r, &fail(i), 5);
        }
        assert!(feed(&mut r, &user("try it another way"), 5).moved);
        for i in 0..4 {
            assert_eq!(feed(&mut r, &fail(i), 5).repeat, None);
        }
        let cut = user("[Request interrupted by user for tool use]");
        let seen = feed(&mut r, &(step(9, "ls", "", false) + &cut), 5);
        assert!(seen.interrupted && !seen.moved);
        assert!(cut_short(
            &(step(9, "ls", "", false) + &cut + "{\"type\":\"mode\"}\n")
        ));
        assert!(!cut_short(&(cut.clone() + &user("go on"))) && !cut_short(""));
        let seen = feed(&mut r, &(cut.clone() + &user("go on")), 5);
        assert!(seen.interrupted && seen.moved);
        // A subagent's steps and Claude Code's own notes are not the agent's.
        let side = fail(1).replace("{\"type\":\"a", "{\"isSidechain\":true,\"type\":\"a");
        assert_eq!(
            feed(&mut r, side.lines().next().unwrap(), 5),
            Seen::default()
        );
    }

    #[test]
    fn only_what_varies_by_itself_is_dropped() {
        for (from, to) in [
            ("done in 0.53s, 12 ms", "done in #, #"),
            ("at 04:57:01.123 0x7ffe12 pid 18314", "at # # pid #"),
            (
                "3 failed; a.rs:12:34: x1 v2.1",
                "3 failed; a.rs:12:34: x1 v2.1",
            ),
            ("é 5 sheep 1.5 s", "é 5 sheep #"),
            ("", ""),
            ("7", "7"),
            ("0x", "#"),
        ] {
            assert_eq!(steady(from), to);
        }
    }

    #[test]
    fn a_transcript_is_followed_from_the_launch_on() {
        let path = std::env::temp_dir().join(format!("atrium-stuck-{}", std::process::id()));
        let fail = |i| step(i, "make", "no", true);
        let at = |when: &str, s: String| {
            s.replace(
                "{\"type\":\"a",
                &format!("{{\"timestamp\":\"{when}\",\"type\":\"a"),
            )
            .replace(
                "{\"type\":\"u",
                &format!("{{\"timestamp\":\"{when}\",\"type\":\"u"),
            )
        };
        let launch = agsess::claude::parse_ts("2026-01-01T10:00:00.000Z").unwrap();
        // What a resumed conversation did before is history; what was done
        // since the launch counts, however late the file is found.
        let old: String = (0..9).map(fail).collect();
        let mut all = at("2026-01-01T09:59:59.000Z", old);
        let new: String = (0..3).map(fail).collect();
        let late = all.clone() + &at("2026-01-01T10:00:01.000Z", new);
        std::fs::write(&path, late).unwrap();
        let seen = Reader::default().read("s", &path, 3, launch).unwrap();
        assert_eq!(seen.repeat.unwrap().times, 3);
        std::fs::write(&path, &all).unwrap();
        let mut r = Reader::default();
        assert_eq!(
            r.read("s", &path, 3, launch).unwrap(),
            Seen::default(),
            "history"
        );
        let more: String = (10..13).map(fail).collect();
        // A line may be half written.
        let (a, b) = more.split_at(more.len() - 20);
        all.push_str(a);
        std::fs::write(&path, &all).unwrap();
        assert_eq!(r.read("s", &path, 3, launch).unwrap().repeat, None);
        all.push_str(b);
        std::fs::write(&path, &all).unwrap();
        assert_eq!(
            r.read("s", &path, 3, launch).unwrap().repeat.unwrap().times,
            3
        );
        assert_eq!(r.read("s", &path, 3, launch).unwrap(), Seen::default());
        let _ = std::fs::remove_file(&path);
        assert!(r.read("s", &path, 3, launch).is_err());
    }
}
