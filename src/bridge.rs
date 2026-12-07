//! `atrium bridge`: one session's bus mirrored to a line-JSON stream (W4).
//!
//! A client of the session's ctl channel, not part of the session: it opens no
//! listener and holds no pane token. Outbound it follows the bus with token-free
//! reads (`bus feed`, `bus resolutions`) and writes one JSON line per event on
//! the chosen topics to stdout. Inbound it reads JSON lines from stdin and
//! injects each with an operator token (`bus relay`, `bus resolve`). Remote
//! events become bus events and wakes, never ctl commands.
//!
//! The transport beyond stdio (NATS, Kafka, a WebSocket, TLS) is an adapter's
//! job, outside this tree: the adapter starts `atrium bridge` as a child and
//! owns its pipes.
//!
//! ## Wire (one object per line, both directions)
//!
//! ```text
//! {"v":1,"type":"hello","session":"build-a","atrium":"0.49.0","topics":["handoff"],"resume_from":17}
//! {"v":1,"type":"event","origin":"build-a/dev_1","hop":0,"seq":42,"topic":"handoff",
//!  "kind":"fyi","ts":1794932863234,"fields":{"msg":"merged"}}
//! {"v":1,"type":"resolve","origin":"build-a","seq":41}
//! {"v":1,"type":"gap","origin":"build-a","from":300,"to":340}
//! ```
//!
//! - `origin` on an event is `<session>/<pane label>`; on a resolve or a gap it
//!   is the session whose seqs are meant.
//! - An event that came in through a bridge is never sent out again (its origin
//!   is set), so two sessions cannot loop; `--max-hops` bounds longer paths.
//! - A resolve for `origin == --session` answers one of this session's own
//!   decisions, and is taken only for a decision this bridge sent out on a
//!   topic it sends; any other origin answers this session's copy of a remote
//!   one.
//! - Everything read on stdin is another session's, and untrusted: a line is
//!   read into at most [`MAX_LINE`] bytes, and an answer this bridge gave is
//!   never sent back (it knows them by seq, from the session's own reply).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use json::{Number, Value};

/// The line format's version. A line with any other `v` is refused.
pub const WIRE_VERSION: i64 = 1;
/// The longest line read from stdin (the ctl request cap).
pub const MAX_LINE: usize = 64 * 1024;
/// How many `(origin, seq)` pairs are remembered to drop a replayed duplicate.
const SEEN_CAP: usize = 4096;
/// How many relayed-in events are remembered for carrying a resolution back.
const RELAYED_CAP: usize = 4096;
/// How many decisions this bridge sent out are remembered, to take an answer
/// to one of them (and to send this session's answers to them).
const SENT_CAP: usize = 4096;
/// How many of this bridge's own answers are remembered, not to echo them.
const OWN_RESOLVED_CAP: usize = 4096;

/// What the bridge was told on its command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The session this bridge serves, `[a-z0-9-]{1,48}`.
    pub session: String,
    /// Topics to send out; `None` is every topic (`*`).
    pub topics: Option<BTreeSet<String>>,
    /// The entry to take from a token file of several (`--operator`). Not how
    /// the bridge knows its own answers: the session may know the token by
    /// another name, so those are known by seq ([`State::note_resolve_reply`]).
    pub operator: String,
    /// Inbound events that have already crossed this many bridges are dropped.
    pub max_hops: u8,
    pub poll: Duration,
    /// Where cursors and the relayed-in map are kept across restarts.
    pub state: Option<PathBuf>,
    /// With no saved state: send only what is published from now on (`true`,
    /// the default), or the whole ring first (`--start beginning`).
    pub from_now: bool,
}

impl Config {
    fn sends(&self, topic: &str) -> bool {
        self.topics.as_ref().map_or(true, |t| t.contains(topic))
    }
}

/// What a bridge remembers: its cursors, and which local seqs hold which remote
/// events (to carry a resolution back to an origin, and to drop replays).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// Highest local seq already looked at in `bus feed`.
    pub feed_cursor: u64,
    /// Latest `resolved_at` (ms) already looked at in `bus resolutions`. The
    /// read is inclusive of this millisecond; `resolved_seen` holds the seqs
    /// already handled in it.
    pub resolved_cursor: u64,
    /// Seqs resolved at exactly `resolved_cursor` that were already handled.
    resolved_seen: BTreeSet<u64>,
    /// local seq -> topic of each decision this bridge sent out: the only local
    /// seqs a remote `resolve` may answer, and whose answers go out.
    sent: BTreeMap<u64, String>,
    /// Local seqs this bridge resolved itself (the session said so in its
    /// reply): their resolutions are not sent back out.
    own_resolved: BTreeSet<u64>,
    /// local seq -> (origin session, origin seq) for events relayed in.
    relayed: BTreeMap<u64, (String, u64)>,
    /// (origin session, origin seq) -> local seq: the reverse of `relayed`.
    by_origin: BTreeMap<(String, u64), u64>,
    /// Recently relayed `(origin session, origin seq)`, oldest first.
    seen: VecDeque<(String, u64)>,
}

impl State {
    /// Remember that `local` is this session's copy of `(session, seq)`.
    pub fn remember(&mut self, session: &str, seq: u64, local: u64) {
        let key = (session.to_string(), seq);
        self.relayed.insert(local, key.clone());
        self.by_origin.insert(key.clone(), local);
        self.seen.push_back(key);
        while self.seen.len() > SEEN_CAP {
            self.seen.pop_front();
        }
        while self.relayed.len() > RELAYED_CAP {
            let Some((&oldest, _)) = self.relayed.iter().next() else {
                break;
            };
            if let Some(k) = self.relayed.remove(&oldest) {
                self.by_origin.remove(&k);
            }
        }
    }

    /// Remember that this bridge sent out decision `seq` on `topic`.
    pub fn note_sent(&mut self, seq: u64, topic: &str) {
        self.sent.insert(seq, topic.to_string());
        while self.sent.len() > SENT_CAP {
            self.sent.pop_first();
        }
    }

    /// Record the session's reply to this bridge's `bus resolve` of `local`:
    /// if it says the bridge resolved it, that answer is the bridge's own and
    /// is not sent back out. `true` when recorded.
    ///
    /// This is the session's word for who answered, so it holds whatever name
    /// the session gives the token (a `by` compared with `--operator` did not:
    /// a single-token file has no name). The caller holds the state lock across
    /// the request, so the outbound side never sees the answer unrecorded.
    pub fn note_resolve_reply(&mut self, local: u64, reply: &Value) -> bool {
        let ours = reply.get("ok").and_then(Value::as_bool) == Some(true)
            && reply.get("resolved").and_then(Value::as_bool) == Some(true);
        if ours {
            self.own_resolved.insert(local);
            while self.own_resolved.len() > OWN_RESOLVED_CAP {
                self.own_resolved.pop_first();
            }
        }
        ours
    }

    fn already_seen(&self, session: &str, seq: u64) -> bool {
        self.by_origin.contains_key(&(session.to_string(), seq))
            || self.seen.iter().any(|(s, q)| s == session && *q == seq)
    }

    /// The JSON this state is kept as.
    pub fn to_value(&self) -> Value {
        let relayed = self
            .relayed
            .iter()
            .map(|(local, (s, q))| {
                Value::Array(vec![int(*local), Value::String(s.clone()), int(*q)])
            })
            .collect();
        let sent = self
            .sent
            .iter()
            .map(|(seq, topic)| Value::Array(vec![int(*seq), Value::String(topic.clone())]))
            .collect();
        let seqs = |set: &BTreeSet<u64>| Value::Array(set.iter().map(|q| int(*q)).collect());
        obj(vec![
            ("feed_cursor", int(self.feed_cursor)),
            ("resolved_cursor", int(self.resolved_cursor)),
            ("resolved_seen", seqs(&self.resolved_seen)),
            ("relayed", Value::Array(relayed)),
            ("sent", Value::Array(sent)),
            ("own_resolved", seqs(&self.own_resolved)),
        ])
    }

    /// A state read back from [`State::to_value`]; anything unreadable starts
    /// fresh rather than guessing.
    pub fn from_value(v: &Value) -> State {
        let mut st = State {
            feed_cursor: uint(v, "feed_cursor").unwrap_or(0),
            resolved_cursor: uint(v, "resolved_cursor").unwrap_or(0),
            ..State::default()
        };
        for row in v
            .get("relayed")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(r) = row.as_array() else { continue };
            if let (Some(local), Some(session), Some(seq)) = (
                r.first().and_then(Value::as_i64),
                r.get(1).and_then(Value::as_str),
                r.get(2).and_then(Value::as_i64),
            ) {
                st.remember(session, seq.max(0) as u64, local.max(0) as u64);
            }
        }
        let rows = |key: &str| {
            v.get(key)
                .and_then(Value::as_array)
                .map(<[Value]>::to_vec)
                .unwrap_or_default()
        };
        for row in rows("sent") {
            let Some(r) = row.as_array() else { continue };
            if let (Some(seq), Some(topic)) = (
                r.first().and_then(Value::as_i64),
                r.get(1).and_then(Value::as_str),
            ) {
                st.note_sent(seq.max(0) as u64, topic);
            }
        }
        for q in rows("own_resolved").iter().filter_map(Value::as_i64) {
            st.note_resolve_reply(
                q.max(0) as u64,
                &obj(vec![
                    ("ok", Value::Bool(true)),
                    ("resolved", Value::Bool(true)),
                ]),
            );
        }
        // At most one millisecond's resolutions; the ring bounds them anyway.
        st.resolved_seen = rows("resolved_seen")
            .iter()
            .filter_map(Value::as_i64)
            .map(|q| q.max(0) as u64)
            .take(SENT_CAP)
            .collect();
        st
    }
}

// ---- JSON helpers --------------------------------------------------------------

fn int(n: u64) -> Value {
    Value::Number(Number::Int(i64::try_from(n).unwrap_or(i64::MAX)))
}

fn obj(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn uint(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_i64).map(|n| n.max(0) as u64)
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// A pane label as it may appear in an origin: no `/`, at most 64 characters.
/// `None` (atrium's own events) is `atrium`.
fn origin_label(from: Option<&str>) -> String {
    let label: String = from
        .unwrap_or("atrium")
        .chars()
        .map(|c| if c == '/' { '_' } else { c })
        .take(64)
        .collect();
    if label.trim().is_empty() {
        "atrium".to_string()
    } else {
        label
    }
}

// ---- outbound: bus -> lines ----------------------------------------------------

/// The hello line this bridge opens with.
pub fn hello(cfg: &Config, st: &State) -> Value {
    let topics = match &cfg.topics {
        Some(t) => Value::Array(t.iter().map(|t| Value::String(t.clone())).collect()),
        None => Value::Array(vec![Value::String("*".to_string())]),
    };
    obj(vec![
        ("v", Value::Number(Number::Int(WIRE_VERSION))),
        ("type", Value::String("hello".to_string())),
        ("session", Value::String(cfg.session.clone())),
        (
            "atrium",
            Value::String(env!("CARGO_PKG_VERSION").to_string()),
        ),
        ("topics", topics),
        ("resume_from", int(st.feed_cursor)),
    ])
}

/// The lines for one `bus feed` reply, advancing the feed cursor. Events that
/// came in through a bridge (their `origin` is set) are never sent out again;
/// events on topics not chosen are skipped; a reported loss becomes a `gap`.
pub fn outbound_feed(cfg: &Config, st: &mut State, reply: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(lost) = reply.get("lost") {
        if let (Some(from), Some(to)) = (uint(lost, "from"), uint(lost, "to")) {
            out.push(obj(vec![
                ("v", Value::Number(Number::Int(WIRE_VERSION))),
                ("type", Value::String("gap".to_string())),
                ("origin", Value::String(cfg.session.clone())),
                ("from", int(from)),
                ("to", int(to)),
            ]));
        }
    }
    for e in reply
        .get("feed")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(seq) = uint(e, "seq") else { continue };
        st.feed_cursor = st.feed_cursor.max(seq);
        if e.get("origin").is_some() {
            continue;
        }
        let Some(topic) = text(e, "topic") else {
            continue;
        };
        if !cfg.sends(topic) {
            continue;
        }
        let kind = text(e, "kind").unwrap_or("fyi");
        if kind == "decision_needed" {
            st.note_sent(seq, topic);
        }
        let origin = format!("{}/{}", cfg.session, origin_label(text(e, "from")));
        out.push(obj(vec![
            ("v", Value::Number(Number::Int(WIRE_VERSION))),
            ("type", Value::String("event".to_string())),
            ("origin", Value::String(origin)),
            ("hop", int(0)),
            ("seq", int(seq)),
            ("topic", Value::String(topic.to_string())),
            ("kind", Value::String(kind.to_string())),
            ("ts", int(uint(e, "ts").unwrap_or(0))),
            (
                "fields",
                e.get("fields")
                    .cloned()
                    .unwrap_or(Value::Object(Vec::new())),
            ),
        ]));
    }
    if let Some(cursor) = uint(reply, "cursor") {
        st.feed_cursor = st.feed_cursor.max(cursor);
    }
    out
}

/// The lines for one `bus resolutions` reply, advancing the resolution cursor.
/// The read is inclusive of the cursor's millisecond (a second answer can land
/// in it after a read), so a seq already handled there is skipped. An answer
/// this bridge gave itself is not sent back. An answer to one of this session's
/// own decisions goes out under this session, only for a decision this bridge
/// sent; an answer to this session's copy of a remote decision goes back to
/// that decision's origin.
pub fn outbound_resolutions(cfg: &Config, st: &mut State, reply: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for r in reply
        .get("resolutions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let (Some(seq), Some(at)) = (uint(r, "seq"), uint(r, "resolved_at")) else {
            continue;
        };
        match at.cmp(&st.resolved_cursor) {
            std::cmp::Ordering::Less => continue,
            std::cmp::Ordering::Equal => {
                if !st.resolved_seen.insert(seq) {
                    continue;
                }
            }
            std::cmp::Ordering::Greater => {
                st.resolved_cursor = at;
                st.resolved_seen.clear();
                st.resolved_seen.insert(seq);
            }
        }
        if st.own_resolved.contains(&seq) {
            continue;
        }
        let (origin, origin_seq) = if r.get("origin").is_some() {
            match st.relayed.get(&seq) {
                Some((session, oseq)) => (session.clone(), *oseq),
                // A remote decision this bridge no longer remembers: its
                // answer cannot be routed, and is not guessed.
                None => continue,
            }
        } else if st.sent.contains_key(&seq) {
            (cfg.session.clone(), seq)
        } else {
            // Not a decision this bridge sent (another topic, or before it
            // started): the other side never saw it.
            continue;
        };
        out.push(obj(vec![
            ("v", Value::Number(Number::Int(WIRE_VERSION))),
            ("type", Value::String("resolve".to_string())),
            ("origin", Value::String(origin)),
            ("seq", int(origin_seq)),
        ]));
    }
    out
}

// ---- inbound: lines -> requests ------------------------------------------------

/// What one inbound line asks of the session.
#[derive(Debug, Clone, PartialEq)]
pub enum Inbound {
    /// Relay this event (`bus relay`); on success remember
    /// `(origin session, origin seq)` against the local seq the reply returns.
    Relay {
        request: Value,
        session: String,
        seq: u64,
    },
    /// Resolve this local seq (`bus resolve`); on success the caller records
    /// it as the bridge's own answer ([`State::note_resolve_reply`]).
    Resolve { request: Value, local: u64 },
    /// Nothing to do, and why (said once on stderr by the caller).
    Drop(String),
}

/// Turn one inbound line into a request, or a reason to drop it. Pure: the
/// caller sends the request with the operator token and records the outcome.
pub fn inbound(cfg: &Config, st: &State, token: &str, line: &str) -> Inbound {
    if line.len() > MAX_LINE {
        return Inbound::Drop(format!("line longer than {MAX_LINE} bytes"));
    }
    let Ok(v) = json::parse(line) else {
        return Inbound::Drop("not JSON".to_string());
    };
    if v.get("v").and_then(Value::as_i64) != Some(WIRE_VERSION) {
        return Inbound::Drop(format!("not wire version {WIRE_VERSION}"));
    }
    match text(&v, "type") {
        Some("event") => inbound_event(cfg, st, token, &v),
        Some("resolve") => inbound_resolve(cfg, st, token, &v),
        Some("hello") => {
            Inbound::Drop(format!("hello from {}", text(&v, "session").unwrap_or("?")))
        }
        Some("gap") => Inbound::Drop(format!(
            "{} lost seqs {}..{} before this bridge saw them",
            text(&v, "origin").unwrap_or("?"),
            uint(&v, "from").unwrap_or(0),
            uint(&v, "to").unwrap_or(0)
        )),
        other => Inbound::Drop(format!("unknown line type {other:?}")),
    }
}

fn inbound_event(cfg: &Config, st: &State, token: &str, v: &Value) -> Inbound {
    let (Some(origin), Some(seq), Some(topic)) =
        (text(v, "origin"), uint(v, "seq"), text(v, "topic"))
    else {
        return Inbound::Drop("an event needs origin, seq and topic".to_string());
    };
    let Some((session, _)) = origin.split_once('/') else {
        return Inbound::Drop("an event's origin is <session>/<pane label>".to_string());
    };
    if session == cfg.session {
        return Inbound::Drop(format!("event {origin}#{seq} is this session's own"));
    }
    let hop = uint(v, "hop").unwrap_or(0);
    if hop >= u64::from(cfg.max_hops) {
        return Inbound::Drop(format!(
            "event {origin}#{seq} has crossed {hop} bridge(s) (max {})",
            cfg.max_hops
        ));
    }
    if st.already_seen(session, seq) {
        return Inbound::Drop(format!("event {origin}#{seq} was already relayed"));
    }
    let request = obj(vec![
        ("operator_token", Value::String(token.to_string())),
        ("cmd", Value::String("bus".to_string())),
        ("op", Value::String("relay".to_string())),
        ("topic", Value::String(topic.to_string())),
        (
            "kind",
            Value::String(text(v, "kind").unwrap_or("fyi").to_string()),
        ),
        ("origin", Value::String(origin.to_string())),
        ("hop", int(hop + 1)),
        (
            "fields",
            v.get("fields")
                .cloned()
                .unwrap_or(Value::Object(Vec::new())),
        ),
    ]);
    Inbound::Relay {
        request,
        session: session.to_string(),
        seq,
    }
}

fn inbound_resolve(cfg: &Config, st: &State, token: &str, v: &Value) -> Inbound {
    let (Some(origin), Some(seq)) = (text(v, "origin"), uint(v, "seq")) else {
        return Inbound::Drop("a resolve needs origin and seq".to_string());
    };
    let local = if origin == cfg.session {
        // Only a decision this bridge sent out, on a topic it still sends:
        // the other side cannot answer what it was never shown.
        match st.sent.get(&seq) {
            Some(topic) if cfg.sends(topic) => seq,
            _ => {
                return Inbound::Drop(format!(
                    "resolve for {origin}#{seq}: not a decision this bridge sent out"
                ))
            }
        }
    } else {
        match st.by_origin.get(&(origin.to_string(), seq)) {
            Some(local) => *local,
            None => {
                return Inbound::Drop(format!(
                    "no copy here of {origin}#{seq} (never relayed in, or forgotten)"
                ))
            }
        }
    };
    let request = obj(vec![
        ("operator_token", Value::String(token.to_string())),
        ("cmd", Value::String("bus".to_string())),
        ("op", Value::String("resolve".to_string())),
        ("seq", int(local)),
    ]);
    Inbound::Resolve { request, local }
}

// ---- reading stdin -------------------------------------------------------------

/// One line of stdin, as [`read_line_bounded`] read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// The line, without its `\n` or `\r\n`.
    Text(String),
    /// A line of this many bytes, over the cap: skipped to its newline.
    TooLong(usize),
    /// A line that is not UTF-8.
    NotUtf8,
    /// End of input.
    Eof,
}

/// Read one line into `buf`, holding at most `max` bytes of it: the rest of a
/// longer line is consumed up to its newline and the line reported as
/// [`Line::TooLong`], so a peer cannot make the bridge hold an unbounded line.
pub fn read_line_bounded<R: BufRead>(
    r: &mut R,
    buf: &mut Vec<u8>,
    max: usize,
) -> std::io::Result<Line> {
    buf.clear();
    let mut total = 0usize;
    let mut any = false;
    loop {
        let avail = match r.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if avail.is_empty() {
            if !any {
                return Ok(Line::Eof);
            }
            break;
        }
        any = true;
        let newline = avail.iter().position(|&b| b == b'\n');
        let chunk = &avail[..newline.unwrap_or(avail.len())];
        let room = max.saturating_sub(buf.len());
        buf.extend_from_slice(&chunk[..chunk.len().min(room)]);
        total = total.saturating_add(chunk.len());
        let used = chunk.len() + usize::from(newline.is_some());
        r.consume(used);
        if newline.is_some() {
            break;
        }
    }
    // A `\r` before the newline is the line ending's, not the line's.
    if total <= max && buf.last() == Some(&b'\r') {
        buf.pop();
        total -= 1;
    }
    if total > max {
        return Ok(Line::TooLong(total));
    }
    match std::str::from_utf8(buf) {
        Ok(t) => Ok(Line::Text(t.to_string())),
        Err(_) => Ok(Line::NotUtf8),
    }
}

// ---- the process ---------------------------------------------------------------

/// Keep `st` at `path`, atomically. A failure is reported, not fatal: the
/// bridge still works, it only resumes from an older cursor after a restart.
fn save(path: Option<&Path>, st: &State) {
    let Some(path) = path else { return };
    let tmp = path.with_extension("tmp");
    let res =
        std::fs::write(&tmp, st.to_value().to_string()).and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = res {
        eprintln!(
            "atrium bridge: could not save state to {}: {e}",
            path.display()
        );
    }
}

fn load(path: Option<&Path>) -> State {
    path.and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| json::parse(&t).ok())
        .map(|v| State::from_value(&v))
        .unwrap_or_default()
}

fn ask(address: &str, request: &Value) -> Result<Value, String> {
    let reply = crate::ipc::request(address, &request.to_string()).map_err(|e| e.to_string())?;
    json::parse(&reply).map_err(|e| format!("reply is not JSON: {e}"))
}

fn emit(out: &Mutex<std::io::Stdout>, lines: &[Value]) -> std::io::Result<()> {
    if lines.is_empty() {
        return Ok(());
    }
    let mut out = out
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for l in lines {
        writeln!(out, "{l}")?;
    }
    out.flush()
}

const USAGE: &str = "\
usage: atrium bridge --session <id> --operator-token-file <file> [--operator <name>]
                     (--operator: the entry's name in a file of several;
                      default: the file's only token, else the entry `bridge`)
                     [--topics <a,b,…|*>] [--max-hops <n>] [--poll-ms <ms>] [--state <file>]
                     [--start now|beginning]

Mirror this session's bus to stdout as line-JSON and inject stdin lines as an
operator. Run it from a pane of the session, or with ATRIUM_CTL naming its
socket. See docs/control-plane.md, \"Bridging sessions\".";

/// Parse the command line into a [`Config`], the token file and the socket.
/// The bridge's token from `--operator-token-file`. With `--operator` the
/// entry of that name; without, the file's only token (the single-token form,
/// or a file of one entry), else the entry named `bridge`.
fn bridge_token(path: &Path, operator: &str, named: bool) -> Result<String, String> {
    if named {
        return crate::operator::client_token(path, Some(operator));
    }
    // The first error is the one to report if the fallback fails too (a
    // single token that is refused should not read as "has no name").
    crate::operator::client_token(path, None)
        .or_else(|first| crate::operator::client_token(path, Some(operator)).map_err(|_| first))
}

/// The command line: the config, the token file, and whether `--operator` was
/// given (the token file is then searched by that name; otherwise it holds a
/// single token, or one entry, as `atrium ctl` reads it).
pub fn parse_args(args: &[String]) -> Result<(Config, PathBuf, bool), String> {
    let mut session = None;
    let mut token_file = None;
    let mut operator = "bridge".to_string();
    let mut named = false;
    let mut topics: Option<BTreeSet<String>> = None;
    let mut max_hops: u8 = 2;
    let mut poll_ms: u64 = 250;
    let mut state = None;
    let mut from_now = true;
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let value = || {
            args.get(i + 1)
                .filter(|v| !v.is_empty())
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag {
            "--session" => session = Some(value()?),
            "--operator-token-file" => token_file = Some(PathBuf::from(value()?)),
            "--operator" => {
                operator = value()?;
                named = true;
            }
            "--topics" => {
                let v = value()?;
                topics = if v == "*" {
                    None
                } else {
                    Some(
                        v.split(',')
                            .map(crate::bus::normalize_topic)
                            .filter(|t| !t.is_empty())
                            .collect(),
                    )
                };
            }
            "--max-hops" => {
                max_hops = value()?
                    .parse()
                    .ok()
                    .filter(|h| (1..=crate::operator::MAX_HOP).contains(h))
                    .ok_or_else(|| {
                        format!("--max-hops must be 1 to {}", crate::operator::MAX_HOP)
                    })?;
            }
            "--poll-ms" => {
                poll_ms = value()?
                    .parse()
                    .ok()
                    .filter(|ms| (50..=60_000).contains(ms))
                    .ok_or("--poll-ms must be 50 to 60000")?;
            }
            "--state" => state = Some(PathBuf::from(value()?)),
            "--start" => {
                from_now = match value()?.as_str() {
                    "now" => true,
                    "beginning" => false,
                    _ => return Err("--start must be now or beginning".to_string()),
                }
            }
            other => return Err(format!("unknown argument {other:?}\n{USAGE}")),
        }
        i += 2;
    }
    let session = session.ok_or_else(|| format!("--session is required\n{USAGE}"))?;
    if !crate::operator::valid_session_name(&session) {
        return Err(
            "--session must be 1 to 48 of a-z 0-9 - and not start or end with -".to_string(),
        );
    }
    let token_file =
        token_file.ok_or_else(|| format!("--operator-token-file is required\n{USAGE}"))?;
    Ok((
        Config {
            session,
            topics,
            operator,
            max_hops,
            poll: Duration::from_millis(poll_ms),
            state,
            from_now,
        },
        token_file,
        named,
    ))
}

/// `atrium bridge …`.
pub fn bridge_cmd(args: &[String]) -> std::process::ExitCode {
    use std::process::ExitCode;
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let (cfg, token_file, named) = match parse_args(args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("atrium bridge: {e}");
            return ExitCode::from(2);
        }
    };
    let token = match bridge_token(&token_file, &cfg.operator, named) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("atrium bridge: {e}");
            return ExitCode::from(2);
        }
    };
    let address = match std::env::var(crate::ctl::ENV_ADDRESS)
        .ok()
        .filter(|a| !a.is_empty())
        .map_or_else(crate::ipc::discover_one, Ok)
    {
        Ok(a) => a,
        Err(why) => {
            eprintln!(
                "atrium bridge: no session to bridge ({} unset, and {why})",
                crate::ctl::ENV_ADDRESS
            );
            return ExitCode::FAILURE;
        }
    };
    run(cfg, token, address)
}

/// A bridge with no saved state starts at the session's present (unless
/// `--start beginning`): what the bus already holds is history, not news, and a
/// bridge switched on later must not replay it to the other side.
fn start_state(cfg: &Config, address: &str) -> Result<State, String> {
    let saved = cfg
        .state
        .as_deref()
        .filter(|p| p.exists())
        .map(|p| load(Some(p)));
    if let Some(st) = saved {
        return Ok(st);
    }
    let mut st = State::default();
    if cfg.from_now {
        let feed = ask(
            address,
            &obj(vec![
                ("cmd", Value::String("bus".into())),
                ("op", Value::String("feed".into())),
                ("since", int(0)),
            ]),
        )?;
        st.feed_cursor = uint(&feed, "cursor").unwrap_or(0);
        st.resolved_cursor = agsess::sessions::now_ms();
    }
    Ok(st)
}

fn run(cfg: Config, token: String, address: String) -> std::process::ExitCode {
    use std::process::ExitCode;
    let state = match start_state(&cfg, &address) {
        Ok(st) => Arc::new(Mutex::new(st)),
        Err(e) => {
            eprintln!("atrium bridge: the session does not answer: {e}");
            return ExitCode::FAILURE;
        }
    };
    let out = Arc::new(Mutex::new(std::io::stdout()));
    // Lines are built under the state lock and written after it is released:
    // a slow reader of stdout must not stall the inbound side.
    let hello_line = hello(
        &cfg,
        &state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    if emit(&out, &[hello_line]).is_err() {
        return ExitCode::FAILURE;
    }
    // Outbound: follow the bus and the answers on a fixed beat. Exits the
    // process when the session has gone (a supervisor restarts the bridge).
    {
        let (cfg, state, out, address) = (cfg.clone(), state.clone(), out.clone(), address.clone());
        std::thread::spawn(move || {
            let mut failures = 0u32;
            loop {
                let (feed_since, res_since) = {
                    let st = state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    (st.feed_cursor, st.resolved_cursor)
                };
                let feed = ask(
                    &address,
                    &obj(vec![
                        ("cmd", Value::String("bus".into())),
                        ("op", Value::String("feed".into())),
                        ("since", int(feed_since)),
                    ]),
                );
                let res = ask(
                    &address,
                    &obj(vec![
                        ("cmd", Value::String("bus".into())),
                        ("op", Value::String("resolutions".into())),
                        ("since", int(res_since)),
                    ]),
                );
                match (feed, res) {
                    (Ok(feed), Ok(res)) => {
                        failures = 0;
                        let (lines, changed) = {
                            let mut st = state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let mark = |st: &State| {
                                (st.feed_cursor, st.resolved_cursor, st.resolved_seen.len())
                            };
                            let before = mark(&st);
                            let mut lines = outbound_feed(&cfg, &mut st, &feed);
                            lines.extend(outbound_resolutions(&cfg, &mut st, &res));
                            // A sent decision is always a line, so this covers
                            // every change the two calls make.
                            let changed = !lines.is_empty() || mark(&st) != before;
                            (lines, changed)
                        };
                        // Written outside the lock; saved after, so a crash
                        // between the two re-sends rather than loses.
                        if emit(&out, &lines).is_err() {
                            // stdout closed: the adapter is gone.
                            std::process::exit(0);
                        }
                        if changed {
                            let st = state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            save(cfg.state.as_deref(), &st);
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        failures += 1;
                        if failures == 1 || failures % 20 == 0 {
                            eprintln!("atrium bridge: session not answering ({e})");
                        }
                        if failures >= 40 {
                            eprintln!("atrium bridge: the session is gone; exiting");
                            std::process::exit(1);
                        }
                    }
                }
                std::thread::sleep(cfg.poll);
            }
        });
    }
    // Inbound: one line at a time, in order, each held to MAX_LINE bytes.
    let stdin = std::io::stdin();
    let mut stdin = stdin.lock();
    let mut buf = Vec::with_capacity(4096);
    loop {
        let line = match read_line_bounded(&mut stdin, &mut buf, MAX_LINE) {
            Ok(Line::Text(t)) => t,
            Ok(Line::TooLong(n)) => {
                eprintln!("atrium bridge: dropped: a line of {n} bytes (the cap is {MAX_LINE})");
                continue;
            }
            Ok(Line::NotUtf8) => {
                eprintln!("atrium bridge: dropped: a line that is not UTF-8");
                continue;
            }
            Ok(Line::Eof) | Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        let step = {
            let st = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            inbound(&cfg, &st, &token, &line)
        };
        match step {
            Inbound::Relay {
                request,
                session,
                seq,
            } => match ask(&address, &request) {
                Ok(reply) if reply.get("ok").and_then(Value::as_bool) == Some(true) => {
                    if let Some(local) = reply.get("event").and_then(|e| uint(e, "seq")) {
                        let mut st = state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        st.remember(&session, seq, local);
                        save(cfg.state.as_deref(), &st);
                    }
                }
                Ok(reply) => eprintln!(
                    "atrium bridge: relay refused: {}",
                    text(&reply, "err").unwrap_or("?")
                ),
                Err(e) => eprintln!("atrium bridge: relay failed: {e}"),
            },
            Inbound::Resolve { request, local } => {
                // The lock is held across the request: the outbound side must
                // not see this answer before it is recorded as the bridge's.
                let mut st = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match ask(&address, &request) {
                    Ok(reply) if reply.get("ok").and_then(Value::as_bool) == Some(true) => {
                        if st.note_resolve_reply(local, &reply) {
                            save(cfg.state.as_deref(), &st);
                        }
                    }
                    Ok(reply) => eprintln!(
                        "atrium bridge: resolve refused: {}",
                        text(&reply, "err").unwrap_or("?")
                    ),
                    Err(e) => eprintln!("atrium bridge: resolve failed: {e}"),
                }
            }
            Inbound::Drop(why) => eprintln!("atrium bridge: dropped: {why}"),
        }
    }
    // stdin closed: the adapter is gone.
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests;
