//! Task records: one line for each time an agent said a board item was done,
//! with its model, cost, time and what kind of work it was, one for each verdict
//! on it, one for what each review of it cost, and at the end one for what each
//! agent spent on no item (`atrium records`). Off unless the fleet file says
//! `"record": true`.
//!
//! What a record is for is choosing models by evidence, so a claim is never
//! written as proof: `accept` is atrium's own check ([`crate::proof`]) passing,
//! and a claim nothing checked stays `unproven` until a reviewer says otherwise.
//! No prompt, code, file name or commit message is in one.
//!
//! Here are the rules and the shapes, with no clock, process or pane in them;
//! [`read`] looks at transcripts and commits.

pub mod read;
pub mod report;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use json::{Number, Value};

use crate::board::Entry;
use crate::proof::{reads_done, review_says, CHECKING, IN_REVIEW, REVIEW_FAILED};

/// The file in a project's state folder.
pub const FILE: &str = "records.jsonl";

/// A category's longest name.
const VALUE_MAX: usize = 48;

/// Board fields that say what kind of work an item is, and the axis each is
/// recorded as. The first of an axis that is set wins.
const AXES: [(&str, &str); 7] = [
    ("kind", "task_kind"),
    ("task_kind", "task_kind"),
    ("artifact", "artifact_kind"),
    ("artifact_kind", "artifact_kind"),
    ("size", "size_band"),
    ("module", "module"),
    ("area", "module"),
];

/// What outlives a restart, saved in the session snapshot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Book {
    /// Names this session in its records; the same after a recovery.
    pub run: String,
    /// How many responses of each session are in a record already; a subagent's
    /// under `<session>/<its file>`.
    pub marks: BTreeMap<String, u64>,
    items: BTreeMap<String, Item>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Item {
    attempts: u64,
    /// Why the last attempt did not count, if it did not.
    rejected: Option<String>,
}

/// An agent said an item is done.
#[derive(Debug, Clone, PartialEq)]
pub struct Claim {
    pub item: String,
    pub attempt: u64,
    pub agent: String,
    pub vendor: String,
    pub at_ms: u64,
    pub took_ms: Option<u64>,
    /// The full id, or what the agent gave.
    pub commit: Option<String>,
    /// Is atrium going to check it?
    pub checked: bool,
    pub facets: BTreeMap<String, String>,
    /// The agent's other open items: some of the cost may be theirs.
    pub also_open: usize,
    /// The claude sessions its spend is in.
    pub sessions: Vec<String>,
}

/// What was said of an attempt afterwards.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    pub item: String,
    pub attempt: u64,
    pub at_ms: u64,
    /// `accept`, or why not.
    pub verdict: String,
    pub how: String,
    pub by: String,
}

/// What an agent has spent since it was last asked, and on what.
#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    /// The item it reviewed, and which attempt; `None` for work on no item.
    pub reviewed: Option<(String, u64)>,
    pub agent: String,
    pub vendor: String,
    pub at_ms: u64,
    pub sessions: Vec<String>,
}

/// What is still to be read and written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pending {
    pub claims: Vec<Claim>,
    pub said: Vec<Said>,
    pub shares: Vec<Share>,
}

impl Pending {
    pub fn is_empty(&self) -> bool {
        self.claims.is_empty() && self.said.is_empty() && self.shares.is_empty()
    }
}

/// An agent, as the board names it.
#[derive(Debug, Default)]
struct Agent {
    vendor: String,
    /// When it was first seen, or its last item was finished.
    free_ms: u64,
    sessions: BTreeSet<String>,
}

/// The session's recorder.
#[derive(Debug, Default)]
pub struct Recorder {
    pub book: Option<Book>,
    agents: BTreeMap<String, Agent>,
    /// When each agent first took up each item it has open.
    open: BTreeMap<(String, String), u64>,
    pending: Pending,
}

fn of<'a>(e: Option<&'a Entry>, k: &str) -> &'a str {
    e.and_then(|e| e.fields.get(k))
        .map_or("", |v| v.as_str().trim())
}

/// A category as it is recorded, so `Fix` and `fix ` are one.
fn category(v: &str) -> String {
    let clean = crate::modstate::text_safe(v).trim().to_lowercase();
    clean.chars().take(VALUE_MAX).collect()
}

fn facets(e: &Entry, item: &Item) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (field, axis) in AXES {
        let v = category(of(Some(e), field));
        if !v.is_empty() {
            let v = match (axis, v.as_str()) {
                ("size_band", "xs" | "s") => "small".to_string(),
                ("size_band", "m") => "medium".to_string(),
                ("size_band", "l" | "xl") => "large".to_string(),
                _ => v,
            };
            out.entry(axis.to_string()).or_insert(v);
        }
    }
    let attempt = if item.attempts > 1 { "retry" } else { "first" };
    let prior = item.rejected.as_deref().unwrap_or("none");
    out.insert("attempt".to_string(), attempt.to_string());
    out.insert("prior_rejection".to_string(), prior.to_string());
    out
}

impl Recorder {
    pub fn new(book: Option<Book>) -> Recorder {
        Recorder {
            book,
            ..Recorder::default()
        }
    }

    pub fn on(&self) -> bool {
        self.book.is_some()
    }

    /// A pane is there, running this session.
    pub fn seen(&mut self, agent: &str, vendor: &str, session: Option<&str>, now_ms: u64) {
        let a = self.agents.entry(agent.to_string()).or_default();
        if a.free_ms == 0 {
            a.free_ms = now_ms;
        }
        if a.vendor != vendor {
            a.vendor = vendor.to_string();
        }
        if let Some(id) = session.filter(|id| !a.sessions.contains(*id)) {
            a.sessions.insert(id.to_string());
        }
    }

    /// An agent took an item up.
    pub fn took_up(&mut self, item: &str, agent: &str, now_ms: u64) {
        if self.on() && self.agents.contains_key(agent) {
            self.open
                .entry((item.to_string(), agent.to_string()))
                .or_insert(now_ms);
        }
    }

    /// The item is gone from the board. Its attempts are still counted from where
    /// they were, so no two records of a session have one name.
    pub fn forget(&mut self, item: &str) {
        self.open.retain(|(i, _), _| i != item);
        let item = self.book.as_mut().and_then(|b| b.items.get_mut(item));
        if let Some(item) = item {
            item.rejected = None;
        }
    }

    /// `by` wrote on an item: was that an agent finishing it, or a review?
    /// `proven`: the fleet has a check, so `DONE` is atrium's word, or a commit
    /// that had passed already.
    pub fn wrote(
        &mut self,
        item: &str,
        (was, is): (Option<&Entry>, &Entry),
        by: &str,
        proven: bool,
        now_ms: u64,
    ) {
        if !self.on() {
            return;
        }
        let (before, status) = (of(was, "status"), of(Some(is), "status"));
        let commit = of(Some(is), "commit");
        let moved = commit != of(was, "commit");
        let checked = status == CHECKING;
        let claims = if checked {
            // Reviewed and on its way to the branch is no new attempt.
            moved || ![CHECKING, IN_REVIEW, REVIEW_FAILED].contains(&before)
        } else {
            reads_done(status) && !proven && (!reads_done(before) || moved)
        };
        if claims {
            self.claim(item, is, by, checked, now_ms);
        } else if !checked && !reads_done(status) {
            self.took_up(item, by, now_ms);
        }
        let review = of(Some(is), "review").to_ascii_lowercase();
        if review != of(was, "review").to_ascii_lowercase() {
            let verdict = match review_says(&review) {
                Some(true) => "accept",
                Some(false) => "ReviewFailed",
                None => return,
            };
            self.reviewed(item, is, by, now_ms);
            // A reviewer's word does not undo a check that failed.
            let rejected = self.book.as_ref().and_then(|b| b.items.get(item));
            let rejected = rejected.and_then(|i| i.rejected.as_deref());
            if verdict == "accept" && rejected.is_some_and(|r| r != "ReviewFailed") {
                return;
            }
            self.verdict(item, verdict, "review", by, now_ms);
        }
    }

    /// `by` gave its word on an item: what it spent since its last record was the
    /// review. Not for the item's own agent, whose next item that is part of.
    fn reviewed(&mut self, item: &str, e: &Entry, by: &str, now_ms: u64) {
        let attempts = self.book.as_ref().and_then(|b| b.items.get(item));
        let Some(attempt) = attempts.map(|i| i.attempts) else {
            return;
        };
        if self.worker(e, by).as_deref() != Some(by) {
            self.share(by, Some((item.to_string(), attempt)), now_ms);
        }
    }

    fn share(&mut self, agent: &str, reviewed: Option<(String, u64)>, now_ms: u64) {
        let Some(a) = self.agents.get(agent) else {
            return;
        };
        self.pending.shares.push(Share {
            reviewed,
            agent: agent.to_string(),
            vendor: a.vendor.clone(),
            at_ms: now_ms,
            sessions: a.sessions.iter().cloned().collect(),
        });
    }

    /// The session ends: what every agent spent and no item has is still to be
    /// written. Leading, for one.
    pub fn rest(&mut self, now_ms: u64) {
        if self.on() {
            for agent in self.agents.keys().cloned().collect::<Vec<_>>() {
                self.share(&agent, None, now_ms);
            }
        }
    }

    /// Whose work it is: who holds the item, else who the lead gave it to, else
    /// who said so. A human ticking an item off is nobody's record.
    fn worker(&self, e: &Entry, by: &str) -> Option<String> {
        let named = [e.claimed_by.as_deref().unwrap_or("")]
            .into_iter()
            .chain(["owner", "builder"].map(|f| of(Some(e), f)))
            .chain([by])
            .find(|n| self.agents.contains_key(*n))?;
        Some(named.to_string())
    }

    fn claim(&mut self, key: &str, e: &Entry, by: &str, checked: bool, now_ms: u64) {
        let Some(name) = self.worker(e, by) else {
            return;
        };
        let (Some(book), Some(agent)) = (&mut self.book, self.agents.get_mut(&name)) else {
            return;
        };
        let item = book.items.entry(key.to_string()).or_default();
        item.attempts += 1;
        let from = self
            .open
            .remove(&(key.to_string(), name.clone()))
            .unwrap_or(agent.free_ms);
        agent.free_ms = now_ms;
        self.open.retain(|(i, _), _| i != key);
        self.pending.claims.push(Claim {
            item: key.to_string(),
            attempt: item.attempts,
            vendor: agent.vendor.clone(),
            at_ms: now_ms,
            took_ms: (from > 0).then(|| now_ms.saturating_sub(from)),
            commit: Some(of(Some(e), "commit").to_string()).filter(|c| !c.is_empty()),
            checked,
            facets: facets(e, item),
            also_open: self.open.keys().filter(|(_, a)| *a == name).count(),
            sessions: agent.sessions.iter().cloned().collect(),
            agent: name,
        });
        item.rejected = None;
    }

    /// What was said of an item's last attempt; nothing when it had none.
    pub fn verdict(&mut self, item: &str, verdict: &str, how: &str, by: &str, now_ms: u64) {
        let Some(it) = self.book.as_mut().and_then(|b| b.items.get_mut(item)) else {
            return;
        };
        // A check that could not run says nothing of the work, and its reason can
        // hold a path.
        let not_run = verdict == "CheckNotRun";
        if verdict != "accept" && !not_run {
            it.rejected = Some(verdict.to_string());
        }
        let how = if not_run { "" } else { how };
        self.pending.said.push(Said {
            item: item.to_string(),
            attempt: it.attempts,
            at_ms: now_ms,
            verdict: verdict.to_string(),
            how: how.to_string(),
            by: by.to_string(),
        });
    }

    /// What is still to be read and written.
    pub fn take(&mut self) -> Pending {
        std::mem::take(&mut self.pending)
    }
}

fn s(v: &str) -> Value {
    Value::String(v.to_string())
}

fn int(n: u64) -> Value {
    Value::Number(Number::Int(i64::try_from(n).unwrap_or(i64::MAX)))
}

fn object(fields: Vec<(&str, Value)>) -> Value {
    Value::Object(
        fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

fn strings(m: &BTreeMap<String, String>) -> Value {
    Value::Object(m.iter().map(|(k, v)| (k.clone(), s(v))).collect())
}

impl Book {
    pub fn new(run: String) -> Book {
        Book {
            run,
            ..Book::default()
        }
    }

    pub fn to_json(&self) -> Value {
        let marks = self.marks.iter().map(|(f, n)| (f.clone(), int(*n)));
        let items = self.items.iter().map(|(k, i)| {
            let why = i.rejected.as_deref().map_or(Value::Null, s);
            (k.clone(), Value::Array(vec![int(i.attempts), why]))
        });
        object(vec![
            ("run", s(&self.run)),
            ("marks", Value::Object(marks.collect())),
            ("items", Value::Object(items.collect())),
        ])
    }

    /// `None` when any of it is damaged: recording is then off, which harms no
    /// recovery.
    pub fn from_json(v: &Value) -> Option<Book> {
        let count = |v: &Value| v.as_i64().and_then(|n| u64::try_from(n).ok());
        let mut book = Book::new(v.get("run")?.as_str()?.to_string());
        for (f, n) in v.get("marks")?.as_object()? {
            book.marks.insert(f.clone(), count(n)?);
        }
        for (k, i) in v.get("items")?.as_object()? {
            let i = i.as_array()?;
            let item = Item {
                attempts: count(i.first()?)?,
                rejected: i.get(1)?.as_str().map(str::to_string),
            };
            book.items.insert(k.clone(), item);
        }
        Some(book)
    }
}

static SESSION: Mutex<Option<Book>> = Mutex::new(None);

/// Publish the session's book.
pub fn set_session(book: Option<Book>) {
    *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = book;
}

/// The session's book; `None` (the default): nothing is recorded.
pub fn session() -> Option<Book> {
    SESSION.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The launch banner's and the recovery notice's words for it.
pub const TERMS: &str = "each finished board item is recorded on this machine: model, cost, time \
                         and result, no prompts or code (atrium records)";

#[cfg(test)]
mod tests;
