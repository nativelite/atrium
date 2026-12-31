//! Proven done: a board item reads `DONE` only once atrium itself ran the
//! fleet's check on the commit the item names. Off unless the fleet file sets
//! `done_check`.
//!
//! The command comes from that file alone: no ctl verb, board field or bus event
//! can set, change or skip it. It runs in a throwaway checkout of the commit
//! ([`run`]), so work that was not committed cannot make it pass.
//!
//! With `merge_into`, what is checked is the commit merged into that branch, and
//! the branch moves to the merge once it passed. Checks run one after the other,
//! so each is on top of all that landed before it and the branch always passes.
//!
//! With `wait_for_review`, what passed is not merged yet: the item reads
//! `IN-REVIEW` until somebody who did not do the work says `review=pass` for that
//! very commit. The check goes first because it is free and a review is not.
//!
//! [`Proofs`] is the rule, with no clock, process or repository in it. What an
//! item's result is stays on the board itself, in the `status` and `check`
//! fields, which only atrium writes: that is what a recovered session goes by.

pub mod run;

use std::collections::{BTreeMap, BTreeSet};

use json::{Number, Value};

use crate::board::Entry;

/// How long a check may take unless the fleet says otherwise.
pub const DEFAULT_MIN: u64 = 30;
/// What `done_check_min` may be.
pub const MINUTES: std::ops::RangeInclusive<u64> = 1..=600;

/// The state between an agent's `DONE` and atrium's.
pub const CHECKING: &str = "CHECKING";
pub const DONE: &str = "DONE";
pub const FAILED: &str = "CHECK-FAILED";
/// Passed, and waiting for somebody to review it.
pub const IN_REVIEW: &str = "IN-REVIEW";
pub const REVIEW_FAILED: &str = "REVIEW-FAILED";
/// What an item goes back to when it is claimed anew.
const REOPENED: &str = "WIP";
/// The field only atrium writes.
const FIELD: &str = "check";
/// Who said the commit was done, where a review is waited for: also atrium's.
const AUTHOR: &str = "author";
/// How a pass that waits goes on.
const WAITS: &str = "; waits for a review";
const UNDER_WAY: &str = "atrium is checking this commit and sets DONE itself";
const HOW: &str = "commit your work, then: atrium ctl board set <item> status=DONE commit=<sha>";

/// The fleet's check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// A line for the shell (`sh -c`; `cmd /C` on Windows).
    pub command: String,
    pub minutes: u64,
    /// Where its checkouts go: the fleet's worktree base.
    pub base: String,
    /// The branch what passes is merged into; `None`: nothing is merged.
    pub merge_into: Option<String>,
    /// Merge only what somebody else has reviewed. Means nothing without a branch.
    pub wait_for_review: bool,
}

impl Check {
    /// Its terms, for the launch banner and the recovery notice.
    pub fn describe(&self) -> String {
        let (on, then) = match &self.merge_into {
            Some(b) => {
                let b = crate::fleet::sanitize(b);
                (
                    format!(" merged into {b}"),
                    match self.wait_for_review {
                        true => format!(
                            ", and somebody other than its author set review=pass, which lands it \
                             on {b}"
                        ),
                        false => format!(", which then lands on {b}"),
                    },
                )
            }
            None => Default::default(),
        };
        format!(
            "a board item is DONE only once this passes on its commit{on} (at most {} min; it runs \
             as you, outside the agents' permissions){then}: {}",
            self.minutes,
            crate::fleet::sanitize(&self.command)
        )
    }

    pub fn to_json(&self) -> Value {
        let s = |v: &str| Value::String(v.to_string());
        Value::Object(vec![
            ("command".to_string(), s(&self.command)),
            (
                "minutes".to_string(),
                Value::Number(Number::Int(self.minutes as i64)),
            ),
            ("base".to_string(), s(&self.base)),
            (
                "merge_into".to_string(),
                self.merge_into.as_deref().map_or(Value::Null, s),
            ),
            (
                "wait_for_review".to_string(),
                Value::Bool(self.wait_for_review),
            ),
        ])
    }

    /// `None` when any of it is missing or damaged.
    pub fn from_json(v: &Value) -> Option<Check> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        Some(Check {
            command: s("command").filter(|c| !c.trim().is_empty())?,
            minutes: v
                .get("minutes")
                .and_then(Value::as_i64)
                .and_then(|n| u64::try_from(n).ok())
                .filter(|n| MINUTES.contains(n))?,
            base: s("base")?,
            merge_into: match v.get("merge_into") {
                None | Some(Value::Null) => None,
                Some(b) => Some(b.as_str().filter(|b| branch_name(b))?.to_string()),
            },
            wait_for_review: match v.get("wait_for_review") {
                None => false,
                Some(w) => w.as_bool()?,
            },
        })
    }
}

/// Can this be a branch to merge into? Git has the last word, at launch.
pub fn branch_name(s: &str) -> bool {
    let bad = |c: char| c.is_control() || c.is_whitespace();
    !s.is_empty()
        && !s.starts_with('-')
        && !s.starts_with("refs/")
        && s != "HEAD"
        && !s.contains(bad)
}

/// How a pass that landed goes on: `in 12s; merged into next as 0123456789ab`.
fn landed_text(branch: &str) -> String {
    format!("; merged into {branch} as ")
}

/// Does a status claim the work is finished? The words the board shows as done.
///
/// Judged word by word, never by substring: `incomplete`, `undone` and
/// `not done` hold a done word inside them but say the opposite, and this
/// decides what is checked and merged.
pub fn reads_done(status: &str) -> bool {
    const DONE: [&str; 7] = [
        "done",
        "ship",
        "ships",
        "shipped",
        "complete",
        "completed",
        "ok",
    ];
    const NOT: [&str; 6] = ["not", "never", "almost", "nearly", "partly", "partially"];
    let s = status.to_ascii_lowercase();
    let words: Vec<&str> = s
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().any(|w| DONE.contains(w)) && !words.iter().any(|w| NOT.contains(w))
}

/// What a `review` field says of the work: it is good, it is not, or (`None`)
/// nothing yet.
pub fn review_says(review: &str) -> Option<bool> {
    match review.trim().to_ascii_lowercase().as_str() {
        "pass" | "passed" | "ok" | "approved" => Some(true),
        "fail" | "failed" | "rejected" | "changes" => Some(false),
        _ => None,
    }
}

/// The human, or who they gave an operator's token: not one of the agents.
fn outside(by: &str) -> bool {
    by == "operator" || by.starts_with("operator:")
}

/// A merge that passed and is not on the branch yet. While the branch is still at
/// `tip`, it needs no second check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    pub tip: String,
    pub merged: String,
    /// `in 12s`
    pub how: String,
}

/// Work a reviewer sent back, for its author to be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Returned {
    pub job: Job,
    pub by: String,
    pub findings: String,
}

/// A check waiting or running.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Job {
    pub ticket: u64,
    pub key: String,
    /// The full commit.
    pub sha: String,
    /// Who said it was done, as the board names them.
    pub by: String,
    /// Somebody else reviewed this commit and it is good.
    pub approved: bool,
    pub ready: Option<Ready>,
}

/// How a check went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub passed: bool,
    /// `in 12s`, `exit 1 after 4s`, `took longer than 30 min`, `conflicts with next`.
    pub how: String,
    /// The end of its output; for a conflict, the files.
    pub last: String,
    /// It passed and was not merged, because nobody has reviewed it.
    pub ready: Option<Ready>,
}

impl Verdict {
    /// In a word, for the task records. `CheckNotRun`: nothing was learnt of the
    /// work, the check itself could not run.
    pub fn kind(&self) -> &'static str {
        if self.passed {
            "accept"
        } else if self.how.starts_with("took longer") {
            "TimedOut"
        } else if self.how.starts_with("exit ") || self.how.starts_with("killed ") {
            "CheckFailed"
        } else if self.how.starts_with("conflicts ") {
            "MergeConflict"
        } else {
            "CheckNotRun"
        }
    }
}

pub type Fields = Vec<(String, String)>;

fn field(k: &str, v: &str) -> (String, String) {
    (k.to_string(), v.to_string())
}

fn passed_text(sha: &str, how: &str) -> String {
    format!("passed {} {how}", &sha[..sha.len().min(12)])
}

fn of<'a>(e: Option<&'a Entry>, k: &str) -> &'a str {
    e.and_then(|e| e.fields.get(k)).map_or("", String::as_str)
}

/// The session's checks.
#[derive(Debug, Default)]
pub struct Proofs {
    check: Option<Check>,
    jobs: BTreeMap<String, Job>,
    /// What passed, by item and commit: not run again.
    passed: BTreeMap<(String, String), String>,
    /// What passed and waits for a review, with what its item says of it.
    waiting: BTreeMap<(String, String), (Option<Ready>, String)>,
    /// What was reviewed and is good, whatever its check says.
    approved: BTreeSet<(String, String)>,
    returned: Vec<Returned>,
    tickets: u64,
}

impl Proofs {
    pub fn new(check: Option<Check>) -> Proofs {
        Proofs {
            check,
            ..Proofs::default()
        }
    }

    pub fn check(&self) -> Option<&Check> {
        self.check.as_ref()
    }

    fn waits(&self) -> bool {
        let c = self.check.as_ref();
        c.is_some_and(|c| c.wait_for_review && c.merge_into.is_some())
    }

    /// What was sent back since this was last asked.
    pub fn returned(&mut self) -> Vec<Returned> {
        std::mem::take(&mut self.returned)
    }

    /// `by` gives its word on `key`: what to write, or why it does not count.
    fn review(
        &mut self,
        key: &str,
        fields: &[(String, String)],
        good: bool,
        (cur, sha): (Option<&Entry>, String),
        by: &str,
    ) -> Result<Fields, String> {
        let (status, author) = (of(cur, "status"), of(cur, AUTHOR));
        let known = [CHECKING, IN_REVIEW, REVIEW_FAILED, FAILED, DONE].contains(&status);
        if !known {
            return Err(format!("{key} is not finished: there is nothing to review"));
        }
        if sha != of(cur, "commit") {
            let at: String = of(cur, "commit").chars().take(12).collect();
            return Err(format!(
                "{key} is at another commit now, {at}: review that one"
            ));
        }
        if good && by == author && !outside(by) {
            return Err(format!(
                "{by} did {key} itself: somebody else has to review it"
            ));
        }
        let mut out: Fields = fields
            .iter()
            .filter(|(k, _)| k != "status" && k != "commit")
            .cloned()
            .collect();
        out.push(field("commit", &sha));
        let id = (key.to_string(), sha);
        if !good {
            self.approved.remove(&id);
        }
        // On the branch already: said for the record, and undoes nothing.
        if status == DONE {
            return Ok(out);
        }
        if !good {
            // Said again, with more to it perhaps, is said once to the author.
            if matches!(status, CHECKING | IN_REVIEW) {
                let job = Job {
                    key: id.0,
                    sha: id.1,
                    by: author.to_string(),
                    ..Job::default()
                };
                let said = fields.iter().rev().find(|(k, _)| k == "findings");
                self.returned.push(Returned {
                    job,
                    by: by.to_string(),
                    findings: said.map(|(_, v)| v.clone()).unwrap_or_default(),
                });
                out.push(field("status", REVIEW_FAILED));
            }
            if self.jobs.remove(key).is_some() {
                out.push(field(FIELD, ""));
            }
            return Ok(out);
        }
        self.approved.insert(id.clone());
        if let Some(job) = self.jobs.get_mut(key) {
            job.approved = true;
        } else if status != FAILED {
            let ready = self.waiting.remove(&id).and_then(|(ready, _)| ready);
            self.queue(id.0, id.1, author, ready);
            out.push(field("status", CHECKING));
            out.push(field(FIELD, UNDER_WAY));
        }
        Ok(out)
    }

    /// What to write for a `board set` of `fields` on `key`, or why not.
    /// `resolve` turns what was given as a commit into the full id.
    pub fn set(
        &mut self,
        key: &str,
        fields: &[(String, String)],
        cur: Option<&Entry>,
        by: &str,
        resolve: &dyn Fn(&str) -> Result<String, String>,
    ) -> Result<Fields, String> {
        if self.check.is_none() {
            return Ok(fields.to_vec());
        }
        if fields.iter().any(|(k, _)| k == FIELD) {
            return Err(format!(
                "`{FIELD}` is atrium's: it says how this fleet's done_check went"
            ));
        }
        // As the board does: the last of two wins.
        let given = |k: &str| fields.iter().rev().find(|(f, _)| f == k);
        let given = |k: &str| given(k).map(|(_, v)| v.trim());
        let was = of(cur, "status");
        let status = given("status").unwrap_or(was);
        if status.eq_ignore_ascii_case(CHECKING) && was != CHECKING {
            return Err(format!(
                "{CHECKING} is atrium's to set. When the work is finished, {HOW}"
            ));
        }
        let waits = self.waits();
        let mut handed_in_good = false;
        if waits {
            if fields.iter().any(|(k, _)| k == AUTHOR) {
                return Err(format!("`{AUTHOR}` is atrium's: it says who did the work"));
            }
            if status.eq_ignore_ascii_case(IN_REVIEW) && was != IN_REVIEW {
                return Err(format!(
                    "{IN_REVIEW} is atrium's to set, once the check passed. When the work is \
                     finished, {HOW}"
                ));
            }
            if let Some(good) = given("review").and_then(review_says) {
                let of_what = given("commit").ok_or_else(|| {
                    format!(
                        "say which commit you reviewed, as {key} can have got a new one since: \
                         atrium ctl board set {key} review={} commit=<sha>",
                        given("review").unwrap_or_default()
                    )
                })?;
                let sha = resolve(of_what)?;
                // The human can hand in and approve at once.
                let new = sha != of(cur, "commit") || !(reads_done(was) || self.holds(key));
                handed_in_good =
                    good && outside(by) && new && given("status").is_some_and(reads_done);
                if !handed_in_good {
                    return self.review(key, fields, good, (cur, sha), by);
                }
            }
        }
        let ours = |s: &str| s.eq_ignore_ascii_case(CHECKING) || (waits && s == IN_REVIEW);
        if !reads_done(status) && !ours(status) {
            let mut out = fields.to_vec();
            if given("status").is_some() {
                self.jobs.remove(key);
                out.push(field(FIELD, ""));
            }
            // A pass is for the commit it was given for.
            let moved = given("commit").is_some_and(|c| c != of(cur, "commit"));
            if waits && moved && given("review").is_none() {
                out.push(field("review", ""));
            }
            return Ok(out);
        }
        if given("status").is_none() && given("commit").is_none() {
            return Ok(fields.to_vec());
        }
        let commit = given("commit").unwrap_or(of(cur, "commit"));
        if commit.is_empty() {
            return Err(format!(
                "{key} needs the commit the work is in: atrium checks it before the item is DONE. \
                 {HOW}"
            ));
        }
        let sha = resolve(commit).map_err(|why| format!("{why}. {HOW}"))?;
        let mut out: Fields = fields
            .iter()
            .filter(|(k, _)| k != "status" && k != "commit")
            .cloned()
            .collect();
        out.push(field("commit", &sha));
        let id = (key.to_string(), sha);
        if waits {
            if handed_in_good {
                self.approved.insert(id.clone());
            }
            let approved = self.approved.contains(&id);
            // A review is of one commit: another starts without.
            if approved || given("review").is_none() {
                out.retain(|(k, _)| k != "review");
                out.push(field("review", if approved { "pass" } else { "pending" }));
            }
            // Who says it again did not do it.
            if id.1 != of(cur, "commit") || of(cur, AUTHOR).is_empty() {
                out.push(field(AUTHOR, by));
            }
            if let Some((_, text)) = self.waiting.get(&id).filter(|_| !approved) {
                self.jobs.remove(key);
                out.push(field("status", IN_REVIEW));
                out.push(field(FIELD, text));
                return Ok(out);
            }
        }
        if let Some(text) = self.passed.get(&id) {
            self.jobs.remove(key);
            out.push(field("status", DONE));
            out.push(field(FIELD, text));
        } else {
            if self.jobs.get(key).map(|j| &j.sha) != Some(&id.1) {
                let author = out
                    .iter()
                    .find(|(k, _)| k == AUTHOR)
                    .map(|(_, v)| v.as_str());
                let author = author.unwrap_or(match of(cur, AUTHOR) {
                    "" => by,
                    author => author,
                });
                let ready = self.waiting.remove(&id).and_then(|(ready, _)| ready);
                self.queue(id.0, id.1, author, ready);
            }
            out.push(field("status", CHECKING));
            out.push(field(FIELD, UNDER_WAY));
        }
        Ok(out)
    }

    fn queue(&mut self, key: String, sha: String, by: &str, ready: Option<Ready>) {
        self.tickets += 1;
        let id = (key.clone(), sha.clone());
        let job = Job {
            ticket: self.tickets,
            key: key.clone(),
            sha,
            by: by.to_string(),
            approved: self.approved.contains(&id),
            ready,
        };
        self.jobs.insert(key, job);
    }

    /// Is the item with atrium just now, and not to be claimed?
    pub fn holds(&self, key: &str) -> bool {
        self.jobs.contains_key(key)
    }

    /// What a new claim of an item that was `was` writes: the old result is void.
    pub fn claimed(&mut self, was: Option<&Entry>) -> Option<Fields> {
        self.check.as_ref()?;
        reads_done(of(was, "status")).then(|| vec![field("status", REOPENED), field(FIELD, "")])
    }

    /// The item is gone.
    pub fn forget(&mut self, key: &str) {
        self.jobs.remove(key);
        self.waiting.retain(|(k, _), _| k != key);
        self.approved.retain(|(k, _)| k != key);
    }

    /// The check to run next.
    pub fn next(&self) -> Option<&Job> {
        self.jobs.values().min_by_key(|j| j.ticket)
    }

    /// Is this check still wanted?
    pub fn wants(&self, ticket: u64) -> bool {
        self.jobs.values().any(|j| j.ticket == ticket)
    }

    /// A check is over: its job, and what to write on the item. `None` when it
    /// is no longer wanted.
    pub fn settle(&mut self, ticket: u64, v: &Verdict) -> Option<(Job, Fields)> {
        let job = self.jobs.values_mut().find(|j| j.ticket == ticket)?;
        if v.ready.is_some() && job.approved {
            // Reviewed while the check ran: next it is merged.
            job.ready = v.ready.clone();
            return None;
        }
        let key = job.key.clone();
        let job = self.jobs.remove(&key)?;
        let (status, text) = if let Some(ready) = &v.ready {
            let text = passed_text(&job.sha, &format!("{}{WAITS}", v.how));
            let id = (key, job.sha.clone());
            self.waiting.insert(id, (Some(ready.clone()), text.clone()));
            (IN_REVIEW, text)
        } else if v.passed {
            let text = passed_text(&job.sha, &v.how);
            self.passed.insert((key, job.sha.clone()), text.clone());
            (DONE, text)
        } else {
            (FAILED, format!("failed: {}", v.how))
        };
        Some((job, vec![field("status", status), field(FIELD, &text)]))
    }

    /// Take up a board from before this session. What atrium had passed stays;
    /// a check that was under way runs again, and so does anything that reads
    /// done without one.
    pub fn restore(
        &mut self,
        board: &[(&String, &Entry)],
        resolve: &dyn Fn(&str) -> Result<String, String>,
    ) -> Vec<(String, Fields)> {
        let mut out = Vec::new();
        for (key, e) in board {
            let (status, commit) = (of(Some(e), "status"), of(Some(e), "commit"));
            let said = of(Some(e), FIELD);
            let id = ((*key).clone(), commit.to_string());
            let waits = self.waits();
            // Nothing else than a review writes this there.
            if waits && review_says(of(Some(e), "review")) == Some(true) && commit.len() >= 40 {
                self.approved.insert(id.clone());
            }
            if waits && status == IN_REVIEW && !self.approved.contains(&id) {
                self.waiting.insert(id, (None, said.to_string()));
                continue;
            }
            if status != CHECKING && !reads_done(status) && !(waits && status == IN_REVIEW) {
                continue;
            }
            let into = self.check.as_ref().and_then(|c| c.merge_into.as_deref());
            let landed = into.map_or(true, |b| said.contains(&landed_text(b)));
            let passed = commit.len() >= 40 && said.starts_with(&passed_text(commit, ""));
            if status == DONE && passed && landed {
                self.passed.insert(id, said.to_string());
                continue;
            }
            let fields = match resolve(commit) {
                Ok(sha) => {
                    let by = match of(Some(e), AUTHOR) {
                        "" => e.updated_by.as_deref().unwrap_or("operator"),
                        author => author,
                    };
                    self.queue((*key).clone(), sha.clone(), by, None);
                    vec![
                        field("status", CHECKING),
                        field("commit", &sha),
                        field(FIELD, UNDER_WAY),
                    ]
                }
                Err(_) => vec![
                    field("status", FAILED),
                    field(FIELD, "failed: no commit here to check"),
                ],
            };
            out.push(((*key).clone(), fields));
        }
        out
    }
}

static SESSION: std::sync::OnceLock<Option<Check>> = std::sync::OnceLock::new();

/// Record the fleet's check for the session. First call wins.
pub fn set_session(check: Option<Check>) {
    let _ = SESSION.set(check);
}

/// The session's check; `None` (the default): the board is as it was.
pub fn session() -> Option<Check> {
    SESSION.get().cloned().flatten()
}

#[cfg(test)]
mod tests;
