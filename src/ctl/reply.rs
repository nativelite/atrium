//! Replies: the typed `Reply` and the JSON builders the server answers with.

#[cfg(doc)]
use super::ctl_cmd;
use super::AgentId;
use json::{Number, Value};

// ---- reply builders (compact JSON via `Value`'s Display) ------------------

pub(super) fn obj(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

pub(super) fn s(v: &str) -> Value {
    Value::String(v.to_string())
}

fn i(n: usize) -> Value {
    Value::Number(Number::Int(n as i64))
}

/// Every reply the control server sends — one variant per wire shape.
///
/// The request side has always been typed (`Cmd` and its payloads); the reply
/// side was ~17 free functions each hand-assembling a `Value` from string keys,
/// with the server then re-parsing its own JSON to learn what it had said (for the
/// audit record). A key typo or a field added in one place and not another was
/// invisible to the compiler (r10 audit B12). Now the shape of every reply is this
/// type, [`Reply::to_value`] is the single serializer, and the server keeps the
/// typed value until it writes the line. The `reply_*` functions remain as the
/// named constructors, so call sites read the same.
///
/// The wire format is unchanged, byte for byte (same keys, same order): external
/// consumers (agents parsing `atrium ctl` stdout) see no difference. Replies carry
/// no type tag, so decoding a reply still needs to know the request it answers —
/// a client-side concern this enum does not attempt.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// `{"ok":false,"err":<msg>}` — the one failure shape.
    Err(String),
    BoardEntry {
        key: String,
        entry: Option<Value>,
    },
    BoardList(Value),
    BoardDel {
        key: String,
        deleted: bool,
    },
    BoardClaim {
        key: String,
        granted: bool,
        holder: Option<String>,
        lease_ms: u64,
        entry: Option<Value>,
    },
    BoardRelease {
        key: String,
        released: bool,
    },
    BusPublished {
        event: Value,
        subscribers: usize,
        /// What the publisher should know about the delivery; absent when
        /// there is nothing to say.
        note: Option<String>,
    },
    BusSubscribed(Vec<String>),
    BusFeed {
        feed: Value,
        cursor: u64,
        /// Seqs the reader's cursor fell behind the ring and will never see,
        /// `(first, last)`; written only when there was a loss, so the reply
        /// shape is unchanged for a reader that kept up.
        lost: Option<(u64, u64)>,
    },
    /// `bus resolutions`: decisions answered after the cursor (ms).
    BusResolutions {
        items: Value,
        cursor: u64,
    },
    BusResolved {
        seq: u64,
        resolved: bool,
    },
    BusTopics(Vec<(String, usize)>),
    Spawned {
        pane: AgentId,
        role: Option<String>,
        session: Option<String>,
        note: Option<String>,
    },
    Sent {
        target: AgentId,
        queued: bool,
    },
    Killed(Vec<AgentId>),
    Audit {
        entries: Vec<Value>,
        oldest: Option<u64>,
        latest: u64,
    },
    StatusOne {
        pane: AgentId,
        status: Option<String>,
        idle_ms: u64,
        /// The caption the pane's mod reported, when fresh; the key is left
        /// out otherwise, so the wire is unchanged for a pane without one.
        doing: Option<String>,
        /// The pane's mod, when it has one or was launched with one; the
        /// key is left out otherwise.
        mod_health: Option<Box<ModHealth>>,
    },
    Tree(Vec<ListNode>),
    /// `{"ok":true,"pane":N,"accepted":[...]}` — the caps a `hello` was granted.
    Hello {
        pane: AgentId,
        accepted: Vec<String>,
    },
    /// `{"ok":true,"pane":N[,"seq":S]}` — a `report` taken; `seq` numbers an
    /// answer it carried.
    Reported {
        pane: AgentId,
        seq: Option<u64>,
    },
    /// `{"ok":true,<field>:...}` — `whoami`'s facts, flat.
    Whoami(Vec<(String, Value)>),
    /// `{"ok":true,"pane":N,"status":S|null,"seq":n|null,"answer":text|null}` —
    /// a pane's last reported answer.
    Answer {
        pane: AgentId,
        status: Option<String>,
        seq: Option<u64>,
        answer: Option<String>,
        /// As on [`Reply::StatusOne`].
        mod_health: Option<Box<ModHealth>>,
    },
    /// `{"ok":true,"items":[{"kind":"send"|"wake"|"ask","text":...[,"id":N]},...]}`
    /// — the caller's deliveries and queued questions, taken.
    Inbox(Vec<InboxItem>),
    /// `{"ok":true,"pane":N,"id":K,"reply":text|null}` — an `ask` queued (no
    /// reply yet) or `asked` (the reply once the pane's mod gave it).
    Asked {
        pane: AgentId,
        id: u64,
        reply: Option<String>,
    },
    /// `{"ok":true,"path":P,"panes":[{"pane":N,"role":R,"key":K,"path":P,"first_ms":..,"last_ms":..,"live":bool},...]}`
    /// — who touched a file.
    Who {
        path: String,
        panes: Vec<WhoEntry>,
    },
    /// `{"ok":false,"err":"<msg>","final":true}` — a refusal that is the
    /// broker's own decision about the caller's mod and will not change: its
    /// mod was set aside, or its hello is not one this session takes. The mod
    /// reads `final` and stops for the session; every other refusal (a busy
    /// listener, a request too large, a verb it does not know) is one it may
    /// ask again after.
    Final(String),
    /// `{"ok":true,"atrium":V,"uptime_ms":N}` — the run loop answered a `ping`.
    Pong {
        uptime_ms: u64,
    },
    /// `{"ok":true,"atrium":V,"uptime_ms":N,"panes":{<state>:N,…},…}` — the
    /// session's counters, for `metrics`.
    Metrics(Metrics),
    /// `{"ok":true,"socket":P,"ticket":T}` — an `attach` granted: the attach
    /// socket and the one-time ticket its first frame presents.
    AttachTicket {
        socket: String,
        ticket: Secret,
    },
    /// `{"ok":true,"pane":N,"status":S|null,"seen":H,"screen":text}` — what a
    /// pane shows, and the name `press` calls it by.
    Screen {
        pane: AgentId,
        status: Option<String>,
        seen: String,
        text: String,
    },
    /// `{"ok":true,"pane":N,"pressed":K}`.
    Pressed {
        pane: AgentId,
        key: String,
    },
}

/// A secret in a reply: written on the wire, never in a `{:?}`.
#[derive(Clone, PartialEq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// The pane states a `metrics` reply counts under, in wire order: the status
/// words of `list` and `status`, and `unbound` for a pane with none (a shell,
/// an agent not yet bound). Fixed names, all always present, so a scraper's
/// series never come and go, and so no label is ever text a pane supplied.
pub const PANE_STATES: [&str; 7] = [
    "working",
    "waiting-approval",
    "waiting-prompt",
    "idle",
    "errored",
    "ended",
    "unbound",
];

/// What a `metrics` reply carries: numbers the broker already holds, read at
/// reply time. No role, title or text of any pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Metrics {
    /// Milliseconds since the session's run loop started.
    pub uptime_ms: u64,
    /// Panes per state, in [`PANE_STATES`] order.
    pub panes: [usize; PANE_STATES.len()],
    /// Bus wake lines handed to a pane since the session started: typed into
    /// it, or taken by its mod's `inbox`. Events that land together for one
    /// pane coalesce into one line and count once.
    pub wakes_delivered: u64,
    /// `inbox --wait` connections held open right now.
    pub held_inboxes: usize,
    /// Events in the bus ring.
    pub bus_depth: usize,
    /// The newest event's `seq`; `0` before the first.
    pub bus_last_seq: u64,
    /// `decision_needed` events nobody has resolved.
    pub open_decisions: usize,
    /// Failures the mods in this session's panes reported of themselves, as
    /// a counter: a pane that leaves does not lower it.
    pub mod_failures: u64,
    /// `1` once the mod's circuit breaker tripped in this session (new claude
    /// panes launch without the mod), else `0`.
    pub mod_tripped: bool,
    /// Panes atrium launched with the mod that said hello after the breaker
    /// tripped: a sign the mod may be fine after all.
    pub mod_late_hellos: u32,
}

impl Metrics {
    /// Count one pane under its status word; `None`, or a word that is not in
    /// [`PANE_STATES`], counts as `unbound`.
    pub fn count_pane(&mut self, status: Option<&str>) {
        let at = status
            .and_then(|s| PANE_STATES.iter().position(|known| *known == s))
            .unwrap_or(PANE_STATES.len() - 1);
        self.panes[at] += 1;
    }
}

/// A pane's mod, as `status <target>` and `answer` show it under `"mod"`:
/// `{"state":S,"version":V|null,"failures":N,"hooks":{<hook>:N,…},
/// "class":C|null,"error":M|null}`. `state` is `ok` (it said hello and holds
/// its caps), `pending` (launched with the mod, no hello yet), `no-inbox` (it
/// stopped collecting its deliveries; they are typed), or `set-aside` with
/// `why`. `error` is the last failure's message as the mod sent it, scrubbed
/// and cut by the broker: a pane's text, for a reader, never an instruction.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModHealth {
    pub state: String,
    /// Why it was set aside, when it was.
    pub why: Option<String>,
    pub version: Option<String>,
    pub failures: u64,
    /// The features its mod lost to a missing engine method.
    pub lost: Vec<String>,
    pub hooks: Vec<(String, u64)>,
    pub class: Option<String>,
    pub error: Option<String>,
}

impl ModHealth {
    fn to_value(&self) -> Value {
        let mut pairs = vec![("state", s(&self.state))];
        if let Some(why) = &self.why {
            pairs.push(("why", s(why)));
        }
        pairs.push(("version", opt_s(&self.version)));
        pairs.push(("failures", u(self.failures)));
        if !self.lost.is_empty() {
            pairs.push((
                "lost",
                Value::Array(self.lost.iter().map(|f| s(f)).collect()),
            ));
        }
        pairs.push((
            "hooks",
            Value::Object(self.hooks.iter().map(|(h, n)| (h.clone(), u(*n))).collect()),
        ));
        pairs.push(("class", opt_s(&self.class)));
        pairs.push(("error", opt_s(&self.error)));
        obj(pairs)
    }
}

/// One `inbox` item: a `send`'s text, a bus wake's framed line, or an `ask`'s
/// question with the id its reply must name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxItem {
    pub kind: String,
    pub text: String,
    pub id: Option<u64>,
}

/// One pane in a `who` reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhoEntry {
    pub pane: AgentId,
    pub role: Option<String>,
    /// The touch key (relative to the pane's worktree when inside it).
    pub key: String,
    /// The real path the pane edited.
    pub path: String,
    pub first_ms: u64,
    pub last_ms: u64,
    /// Is the pane still in the tree?
    pub live: bool,
}

/// An owned org-chart node inside [`Reply::Tree`]; built from a [`TreeNode`].
#[derive(Debug, Clone, PartialEq)]
pub struct ListNode {
    pub id: AgentId,
    pub parent: Option<AgentId>,
    pub role: Option<String>,
    pub title: String,
    pub depth: usize,
    pub status: Option<String>,
    pub idle_ms: u64,
}

fn u(n: u64) -> Value {
    Value::Number(Number::Int(n as i64))
}

fn opt_s(v: &Option<String>) -> Value {
    v.as_deref().map(s).unwrap_or(Value::Null)
}

impl Reply {
    /// Did the command succeed? (`false` only for [`Reply::Err`].)
    pub fn is_ok(&self) -> bool {
        !matches!(self, Reply::Err(_))
    }

    /// The single serializer: the exact wire object for this reply.
    pub fn to_value(&self) -> Value {
        let ok = ("ok", Value::Bool(true));
        match self {
            Reply::Err(msg) => obj(vec![("ok", Value::Bool(false)), ("err", s(msg))]),
            Reply::Final(msg) => obj(vec![
                ("ok", Value::Bool(false)),
                ("err", s(msg)),
                ("final", Value::Bool(true)),
            ]),
            Reply::BoardEntry { key, entry } => obj(vec![
                ok,
                ("key", s(key)),
                ("entry", entry.clone().unwrap_or(Value::Null)),
            ]),
            Reply::BoardList(board) => obj(vec![ok, ("board", board.clone())]),
            Reply::BoardDel { key, deleted } => obj(vec![
                ok,
                ("key", s(key)),
                ("deleted", Value::Bool(*deleted)),
            ]),
            Reply::BoardClaim {
                key,
                granted,
                holder,
                lease_ms,
                entry,
            } => obj(vec![
                ok,
                ("key", s(key)),
                ("granted", Value::Bool(*granted)),
                ("holder", opt_s(holder)),
                ("lease_ms", u(*lease_ms)),
                ("entry", entry.clone().unwrap_or(Value::Null)),
            ]),
            Reply::BoardRelease { key, released } => obj(vec![
                ok,
                ("key", s(key)),
                ("released", Value::Bool(*released)),
            ]),
            Reply::BusPublished {
                event,
                subscribers,
                note,
            } => {
                let mut members = vec![
                    ok,
                    ("event", event.clone()),
                    ("subscribers", i(*subscribers)),
                ];
                if let Some(n) = note {
                    members.push(("note", s(n)));
                }
                obj(members)
            }
            Reply::BusSubscribed(topics) => obj(vec![
                ok,
                (
                    "subscribed",
                    Value::Array(topics.iter().map(|t| s(t)).collect()),
                ),
            ]),
            Reply::BusFeed { feed, cursor, lost } => {
                let mut pairs = vec![ok, ("feed", feed.clone()), ("cursor", u(*cursor))];
                if let Some((from, to)) = lost {
                    pairs.push(("lost", obj(vec![("from", u(*from)), ("to", u(*to))])));
                }
                obj(pairs)
            }
            Reply::BusResolutions { items, cursor } => obj(vec![
                ok,
                ("resolutions", items.clone()),
                ("cursor", u(*cursor)),
            ]),
            Reply::BusResolved { seq, resolved } => obj(vec![
                ok,
                ("seq", u(*seq)),
                ("resolved", Value::Bool(*resolved)),
            ]),
            Reply::BusTopics(topics) => obj(vec![
                ok,
                (
                    "topics",
                    Value::Array(
                        topics
                            .iter()
                            .map(|(topic, subs)| obj(vec![("topic", s(topic)), ("subs", i(*subs))]))
                            .collect(),
                    ),
                ),
            ]),
            Reply::Spawned {
                pane,
                role,
                session,
                note,
            } => obj(vec![
                ok,
                ("pane", i(pane.0)),
                ("role", opt_s(role)),
                ("session", opt_s(session)),
                ("note", opt_s(note)),
            ]),
            Reply::Sent { target, queued } => obj(vec![
                ok,
                ("target", i(target.0)),
                ("queued", Value::Bool(*queued)),
            ]),
            Reply::Killed(killed) => obj(vec![
                ok,
                (
                    "killed",
                    Value::Array(killed.iter().map(|id| i(id.0)).collect()),
                ),
            ]),
            Reply::Audit {
                entries,
                oldest,
                latest,
            } => obj(vec![
                ok,
                ("audit", Value::Array(entries.clone())),
                ("oldest_seq", oldest.map(u).unwrap_or(Value::Null)),
                ("latest_seq", u(*latest)),
            ]),
            Reply::StatusOne {
                pane,
                status,
                idle_ms,
                doing,
                mod_health,
            } => {
                let mut pairs = vec![
                    ok,
                    ("pane", i(pane.0)),
                    ("status", opt_s(status)),
                    ("idle_ms", u(*idle_ms)),
                ];
                if let Some(d) = doing {
                    pairs.push(("doing", s(d)));
                }
                if let Some(m) = mod_health {
                    pairs.push(("mod", m.to_value()));
                }
                obj(pairs)
            }
            Reply::Hello { pane, accepted } => obj(vec![
                ok,
                ("pane", i(pane.0)),
                (
                    "accepted",
                    Value::Array(accepted.iter().map(|c| s(c)).collect()),
                ),
            ]),
            Reply::Reported { pane, seq } => {
                let mut pairs = vec![ok, ("pane", i(pane.0))];
                if let Some(n) = seq {
                    pairs.push(("seq", u(*n)));
                }
                obj(pairs)
            }
            Reply::Whoami(fields) => {
                let mut pairs = vec![ok];
                pairs.extend(fields.iter().map(|(k, v)| (k.as_str(), v.clone())));
                obj(pairs)
            }
            Reply::Inbox(items) => obj(vec![
                ok,
                (
                    "items",
                    Value::Array(
                        items
                            .iter()
                            .map(|it| {
                                let mut pairs = vec![("kind", s(&it.kind)), ("text", s(&it.text))];
                                if let Some(id) = it.id {
                                    pairs.push(("id", u(id)));
                                }
                                obj(pairs)
                            })
                            .collect(),
                    ),
                ),
            ]),
            Reply::Asked { pane, id, reply } => obj(vec![
                ok,
                ("pane", i(pane.0)),
                ("id", u(*id)),
                ("reply", opt_s(reply)),
            ]),
            Reply::Who { path, panes } => obj(vec![
                ok,
                ("path", s(path)),
                (
                    "panes",
                    Value::Array(
                        panes
                            .iter()
                            .map(|w| {
                                obj(vec![
                                    ("pane", i(w.pane.0)),
                                    ("role", opt_s(&w.role)),
                                    ("key", s(&w.key)),
                                    ("path", s(&w.path)),
                                    ("first_ms", u(w.first_ms)),
                                    ("last_ms", u(w.last_ms)),
                                    ("live", Value::Bool(w.live)),
                                ])
                            })
                            .collect(),
                    ),
                ),
            ]),
            Reply::Answer {
                pane,
                status,
                seq,
                answer,
                mod_health,
            } => {
                let mut pairs = vec![
                    ok,
                    ("pane", i(pane.0)),
                    ("status", opt_s(status)),
                    ("seq", seq.map(u).unwrap_or(Value::Null)),
                    ("answer", opt_s(answer)),
                ];
                if let Some(m) = mod_health {
                    pairs.push(("mod", m.to_value()));
                }
                obj(pairs)
            }
            Reply::AttachTicket { socket, ticket } => {
                obj(vec![ok, ("socket", s(socket)), ("ticket", s(&ticket.0))])
            }
            Reply::Screen {
                pane,
                status,
                seen,
                text,
            } => obj(vec![
                ok,
                ("pane", i(pane.0)),
                ("status", opt_s(status)),
                ("seen", s(seen)),
                ("screen", s(text)),
            ]),
            Reply::Pressed { pane, key } => obj(vec![ok, ("pane", i(pane.0)), ("pressed", s(key))]),
            Reply::Pong { uptime_ms } => obj(vec![
                ok,
                ("atrium", s(env!("CARGO_PKG_VERSION"))),
                ("uptime_ms", u(*uptime_ms)),
            ]),
            Reply::Metrics(m) => obj(vec![
                ok,
                ("atrium", s(env!("CARGO_PKG_VERSION"))),
                ("uptime_ms", u(m.uptime_ms)),
                (
                    "panes",
                    obj(PANE_STATES
                        .iter()
                        .zip(m.panes)
                        .map(|(state, n)| (*state, i(n)))
                        .collect()),
                ),
                ("wakes_delivered", u(m.wakes_delivered)),
                ("held_inboxes", i(m.held_inboxes)),
                ("bus_depth", i(m.bus_depth)),
                ("bus_last_seq", u(m.bus_last_seq)),
                ("open_decisions", i(m.open_decisions)),
                ("mod_failures", u(m.mod_failures)),
                ("mod_tripped", u(u64::from(m.mod_tripped))),
                ("mod_late_hellos", u(u64::from(m.mod_late_hellos))),
            ]),
            Reply::Tree(nodes) => obj(vec![
                ok,
                // The atrium that answered: a host terminal reading the
                // token-free verbs keys its expectations on this, not on the
                // shape of a reply it finds (docs/control-plane.md, "Reading
                // the control plane from a host").
                ("atrium", s(env!("CARGO_PKG_VERSION"))),
                (
                    "tree",
                    Value::Array(
                        nodes
                            .iter()
                            .map(|n| {
                                obj(vec![
                                    ("id", i(n.id.0)),
                                    ("parent", n.parent.map(|p| i(p.0)).unwrap_or(Value::Null)),
                                    ("role", opt_s(&n.role)),
                                    ("title", s(&n.title)),
                                    ("depth", i(n.depth)),
                                    ("status", opt_s(&n.status)),
                                    ("idle_ms", u(n.idle_ms)),
                                ])
                            })
                            .collect(),
                    ),
                ),
            ]),
        }
    }

    /// The reply as the one-line JSON the channel carries.
    pub fn to_json(&self) -> String {
        self.to_value().to_string()
    }
}

impl std::fmt::Display for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.to_value())
    }
}

/// `{"ok":false,"err":"<msg>"}`
pub fn reply_err(msg: &str) -> Reply {
    Reply::Err(msg.to_string())
}

/// `{"ok":false,"err":"<msg>","final":true}`: see [`Reply::Final`].
pub fn reply_final(msg: &str) -> Reply {
    Reply::Final(msg.to_string())
}

/// `{"ok":true,"pane":N,"accepted":[...]}` — a `hello` taken.
pub fn reply_hello(pane: AgentId, accepted: Vec<String>) -> Reply {
    Reply::Hello { pane, accepted }
}

/// `{"ok":true,"pane":N[,"seq":S]}` — a `report` taken.
pub fn reply_reported(pane: AgentId, seq: Option<u64>) -> Reply {
    Reply::Reported { pane, seq }
}

/// `{"ok":true,...}` — `whoami`'s facts as flat fields beside `ok`.
pub fn reply_whoami(fields: Vec<(String, Value)>) -> Reply {
    Reply::Whoami(fields)
}

/// `{"ok":true,"items":[...]}` — the caller's deliveries (`send`, `wake`) and
/// queued questions (`ask`, with the id the reply names).
pub fn reply_inbox(items: Vec<InboxItem>) -> Reply {
    Reply::Inbox(items)
}

/// `{"ok":true,"pane":N,"id":K,"reply":...}` — an ask queued or answered.
pub fn reply_asked(pane: AgentId, id: u64, reply: Option<&str>) -> Reply {
    Reply::Asked {
        pane,
        id,
        reply: reply.map(str::to_string),
    }
}

/// What pane `pane` shows, for `screen`.
pub fn reply_screen(pane: AgentId, status: Option<&str>, seen: String, text: String) -> Reply {
    Reply::Screen {
        pane,
        status: status.map(str::to_string),
        seen,
        text,
    }
}

/// `key` was pressed in `pane`.
pub fn reply_pressed(pane: AgentId, key: &str) -> Reply {
    Reply::Pressed {
        pane,
        key: key.to_string(),
    }
}

/// `{"ok":true,"socket":P,"ticket":T}` — an `attach` granted.
pub fn reply_attach(socket: &str, ticket: String) -> Reply {
    Reply::AttachTicket {
        socket: socket.to_string(),
        ticket: Secret(ticket),
    }
}

/// `{"ok":true,"atrium":V,"uptime_ms":N}` — a `ping` answered by the run loop.
pub fn reply_pong(uptime_ms: u64) -> Reply {
    Reply::Pong { uptime_ms }
}

/// `{"ok":true,"atrium":V,"uptime_ms":N,"panes":{…},"wakes_delivered":N,
/// "held_inboxes":N,"bus_depth":N,"bus_last_seq":N,"open_decisions":N}` — the
/// session's counters.
pub fn reply_metrics(metrics: Metrics) -> Reply {
    Reply::Metrics(metrics)
}

/// `{"ok":true,"path":P,"panes":[...]}` — who touched a file.
pub fn reply_who(path: &str, panes: Vec<WhoEntry>) -> Reply {
    Reply::Who {
        path: path.to_string(),
        panes,
    }
}

/// `{"ok":true,"pane":N,"status":...,"seq":...,"answer":...}` — a pane's last
/// reported answer, with its status, for `answer` and `wait`.
pub fn reply_answer(pane: AgentId, status: Option<&str>, answer: Option<(&str, u64)>) -> Reply {
    Reply::Answer {
        pane,
        status: status.map(str::to_string),
        seq: answer.map(|(_, s)| s),
        answer: answer.map(|(t, _)| t.to_string()),
        mod_health: None,
    }
}

/// `{"ok":true,"key":<key>,"entry":<entry|null>}` — a board `get`/`set` result.
/// `entry` (built by [`crate::board::entry_to_value`]) is `null` when the key is
/// absent. The caller passes the rendered value so this layer stays independent of
/// the board's internals.
pub fn reply_board_entry(key: &str, entry: Option<Value>) -> Reply {
    Reply::BoardEntry {
        key: key.to_string(),
        entry,
    }
}

/// `{"ok":true,"board":[{key,by,ms,fields}, …]}` — the whole board (a `list`).
pub fn reply_board_list(board: Value) -> Reply {
    Reply::BoardList(board)
}

/// `{"ok":true,"key":<key>,"deleted":<bool>}` — a board `del`.
pub fn reply_board_del(key: &str, deleted: bool) -> Reply {
    Reply::BoardDel {
        key: key.to_string(),
        deleted,
    }
}

/// `{"ok":true,"key":<key>,"granted":<bool>,"holder":<who|null>,"lease_ms":<n>,
/// "entry":<entry|null>}` — a board `claim`. On grant, `entry` carries the fresh
/// claim; on denial, `holder`/`lease_ms` name who holds it and until when.
pub fn reply_board_claim(key: &str, claim: &crate::board::Claim) -> Reply {
    use crate::board::{entry_to_value, Claim};
    let key = key.to_string();
    match claim {
        Claim::Granted(e) => Reply::BoardClaim {
            key,
            granted: true,
            holder: e.claimed_by.clone(),
            lease_ms: e.lease_ms,
            entry: Some(entry_to_value(e)),
        },
        Claim::Denied { holder, lease_ms } => Reply::BoardClaim {
            key,
            granted: false,
            holder: Some(holder.clone()),
            lease_ms: *lease_ms,
            entry: None,
        },
    }
}

/// `{"ok":true,"key":<key>,"released":<bool>}` — a board `release`.
pub fn reply_board_release(key: &str, released: bool) -> Reply {
    Reply::BoardRelease {
        key: key.to_string(),
        released,
    }
}

/// `{"ok":true,"event":<event>,"subscribers":<n>}` — a bus `pub` result: the
/// stored event (built by [`crate::bus::event_to_value`]) plus how many *other*
/// subscribers will receive it (no-echo: the publisher is excluded). `subscribers`
/// is an **additive** field — existing consumers that read only `event`/`ok` are
/// unaffected — and the client turns a `0` into a STDERR warning
/// ([`zero_sub_warning`]), never touching this stdout JSON.
pub fn reply_bus_published(event: Value, subscribers: usize) -> Reply {
    Reply::BusPublished {
        event,
        subscribers,
        note: None,
    }
}

/// [`reply_bus_published`] with a `note`: what the publisher should know
/// about the delivery, such as a pane that was not woken because it is not an
/// agent's. An additive key, present only when there is something to say.
pub fn reply_bus_published_noted(event: Value, subscribers: usize, note: Option<String>) -> Reply {
    Reply::BusPublished {
        event,
        subscribers,
        note,
    }
}

/// `{"ok":true,"subscribed":[<topic>,…]}` — the caller's full topic set after a
/// `sub`/`unsub`.
pub fn reply_bus_subscribed(topics: Vec<String>) -> Reply {
    Reply::BusSubscribed(topics)
}

/// `{"ok":true,"feed":[<event>,…],"cursor":<seq>}` — the pulled events (already
/// serialized + scoped by the caller) and the new cursor to pass as the next
/// `--since`. `cursor` is the max seq returned, or the request's `since` when the
/// pull was empty (so the cursor never goes backwards).
pub fn reply_bus_feed(feed: Value, cursor: u64) -> Reply {
    Reply::BusFeed {
        feed,
        cursor,
        lost: None,
    }
}

/// [`reply_bus_feed`] for a reader whose cursor fell behind the ring:
/// `{"ok":true,"feed":[…],"cursor":<seq>,"lost":{"from":<seq>,"to":<seq>}}`, the
/// seqs it can no longer be given. A bridge turns this into a `gap` line.
pub fn reply_bus_feed_lost(feed: Value, cursor: u64, lost: (u64, u64)) -> Reply {
    Reply::BusFeed {
        feed,
        cursor,
        lost: Some(lost),
    }
}

/// `{"ok":true,"resolutions":[{"seq","resolved_at","by"?,"origin"?},…],"cursor":<ms>}`
/// — decisions answered after `--since <ms>`, oldest answer first; `cursor` is
/// the latest `resolved_at` returned, or the request's `since` when none.
pub fn reply_bus_resolutions(items: Value, cursor: u64) -> Reply {
    Reply::BusResolutions { items, cursor }
}

/// `{"ok":true,"seq":<seq>,"resolved":<bool>}` — a bus `resolve`.
pub fn reply_bus_resolved(seq: u64, resolved: bool) -> Reply {
    Reply::BusResolved { seq, resolved }
}

/// `{"ok":true,"topics":[{"topic":<t>,"subs":<n>},…]}` — the active bus topics
/// and how many subscribers each has, for `bus topics` discoverability. The
/// server passes `(topic, subscriber_count)` pairs already ordered (the bus keeps
/// them in a `BTreeMap`, so this is topic-sorted and deterministic).
///
/// Discoverability is the fix for the exact footgun that stranded a teammate:
/// publishing to a topic nobody follows looks identical to publishing to a live
/// one. `bus topics` makes the roster of live topics — and who is actually
/// listening — visible before you publish.
pub fn reply_bus_topics(topics: Vec<(String, usize)>) -> Reply {
    Reply::BusTopics(topics)
}

/// Below this many milliseconds a pane is "active enough" that showing an idle
/// duration is just noise — the status render suppresses idle under it, so only a
/// *meaningfully* idle pane grows an `idle …` marker. (Contract W2: split the
/// overloaded "idle" into busy / idle-at-prompt / stale.)
pub const IDLE_RENDER_MIN_MS: u64 = 10_000;

/// Humanize an idle duration for the status line: `"12s"`, `"4m"`, `"1h3m"`,
/// `"2d"`. Coarse on purpose — the question a reader asks is "how stale is this
/// pane", not "how many seconds exactly", so past an hour the seconds and past a
/// day the minutes stop earning their width.
pub fn humanize_idle(ms: u64) -> String {
    let secs = ms / 1000;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        let (h, m) = (secs / 3600, (secs % 3600) / 60);
        if m == 0 {
            format!("{h}h")
        } else {
            format!("{h}h{m}m")
        }
    } else {
        let (d, h) = (secs / 86_400, (secs % 86_400) / 3600);
        if h == 0 {
            format!("{d}d")
        } else {
            format!("{d}d{h}h")
        }
    }
}

/// The stderr advisory for a `bus pub` whose reply reports **0 subscribers** —
/// `Some("warning: published to '<topic>' with 0 subscribers")` — or `None` when
/// the reply is not a zero-subscriber `bus pub` (any subscriber count, a missing
/// `subscribers` field from an older daemon, or a non-pub reply).
///
/// This is the silent-drop footgun made loud, but kept OFF stdout: the JSON reply
/// on stdout stays byte-clean for consumers that `json::parse` it, and the client
/// ([`ctl_cmd`]) prints this to STDERR. Pure and side-effect-free so it unit-tests
/// without a daemon.
pub fn zero_sub_warning(reply: &str) -> Option<String> {
    let v = json::parse(reply).ok()?;
    if v.get("ok").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    // Only a pub reply carries a single `event`; require an explicit 0 count so a
    // legacy reply without the additive field never warns.
    let event = v.get("event")?;
    if v.get("subscribers").and_then(Value::as_i64) != Some(0) {
        return None;
    }
    let topic = event.get("topic").and_then(Value::as_str).unwrap_or("?");
    Some(format!(
        "warning: published to '{topic}' with 0 subscribers"
    ))
}

/// `{"ok":true,"pane":<id>,"role":<role|null>,"session":<sid|null>,"note":<note|null>}`.
/// `note` carries a non-fatal advisory (e.g. permission flags atrium stripped from
/// the spawn argv) so the caller sees it instead of it happening silently.
pub fn reply_spawned(
    pane: AgentId,
    role: Option<&str>,
    session: Option<&str>,
    note: Option<&str>,
) -> Reply {
    Reply::Spawned {
        pane,
        role: role.map(str::to_string),
        session: session.map(str::to_string),
        note: note.map(str::to_string),
    }
}

/// `{"ok":true,"target":<id>,"queued":<bool>}` — a `send` was accepted. `queued`
/// is true when the target was busy (delivery waits for it to go idle), false
/// when it will go out immediately. Delivery itself is asynchronous.
pub fn reply_sent(target: AgentId, queued: bool) -> Reply {
    Reply::Sent { target, queued }
}

/// `{"ok":true,"killed":[<id>,…]}` — the set of panes torn down by a `kill`
/// (the target plus every descendant), sorted. Empty only if the target
/// vanished between resolve and teardown.
pub fn reply_killed(killed: &[AgentId]) -> Reply {
    Reply::Killed(killed.to_vec())
}

/// `{"ok":true,"audit":[<entry>,…]}` — the (already-serialized, already-scoped)
/// audit entries, oldest-first. The caller builds each entry `Value` from its
/// own log so this crate stays free of the log's storage type.
pub fn reply_audit(entries: Vec<Value>, oldest: Option<u64>, latest: u64) -> Reply {
    // `oldest`/`latest` make eviction VISIBLE. The ring is bounded and drops the
    // tail without saying so, so a consumer could not distinguish "nothing
    // happened before this" from "the log has already rolled". `oldest > 1` means
    // entries are gone for good.
    Reply::Audit {
        entries,
        oldest,
        latest,
    }
}

/// `{"ok":true,"pane":<id>,"status":"<label>","idle_ms":<n>}` — a single target's
/// status. `idle_ms` is the same **additive** u64-millisecond field as on
/// [`reply_list`] nodes (`0` when active); the baseline `{pane,status}` keys are
/// unchanged.
pub fn reply_status_one(
    pane: AgentId,
    status: Option<&str>,
    idle_ms: u64,
    doing: Option<&str>,
) -> Reply {
    Reply::StatusOne {
        pane,
        status: status.map(str::to_string),
        idle_ms,
        doing: doing.map(str::to_string),
        mod_health: None,
    }
}

/// `reply` with the pane's mod beside it (`"mod":{…}`), for the two replies
/// that show one: a single target's `status` and `answer`. Any other reply
/// comes back as it was.
pub fn with_mod_health(reply: Reply, health: Option<ModHealth>) -> Reply {
    let health = health.map(Box::new);
    match reply {
        Reply::StatusOne {
            pane,
            status,
            idle_ms,
            doing,
            ..
        } => Reply::StatusOne {
            pane,
            status,
            idle_ms,
            doing,
            mod_health: health,
        },
        Reply::Answer {
            pane,
            status,
            seq,
            answer,
            ..
        } => Reply::Answer {
            pane,
            status,
            seq,
            answer,
            mod_health: health,
        },
        other => other,
    }
}

/// One node in the org chart, as the run loop knows it. `idle_ms` is how long
/// (monotonic ms) since the pane last produced output — `0` for an active pane —
/// computed by the run loop via [`crate::ipc::idle_ms`].
pub struct TreeNode<'a> {
    pub id: AgentId,
    pub parent: Option<AgentId>,
    pub role: Option<&'a str>,
    pub title: &'a str,
    pub depth: usize,
    pub status: Option<&'a str>,
    pub idle_ms: u64,
}

/// `{"ok":true,"tree":[{id,parent,role,title,depth,status,idle_ms}, …]}`. The
/// baseline keys `{id,parent,role,title,depth,status}` are unchanged; `idle_ms`
/// is an **additive** node field (u64 milliseconds, `0` when active) so consumers
/// that ignore unknown keys still parse.
pub fn reply_list(nodes: &[TreeNode]) -> Reply {
    Reply::Tree(
        nodes
            .iter()
            .map(|n| ListNode {
                id: n.id,
                parent: n.parent,
                role: n.role.map(str::to_string),
                title: n.title.to_string(),
                depth: n.depth,
                status: n.status.map(str::to_string),
                idle_ms: n.idle_ms,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod wire_golden;
