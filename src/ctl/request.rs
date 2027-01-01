//! The request types a ctl client sends, and the server's parser for them.

use super::TrustMode;
#[cfg(doc)]
use super::{delegation_allowed, evaluate_spawn, in_subtree};
use json::Value;

/// A pane's **agent id**: the process-global key of the ctl spawn tree — the
/// value `send`/`status`/`kill` targets resolve to and the subtree-scoping
/// authorization guard ([`in_subtree`]) compares.
///
/// A newtype, not a bare `usize`, because a pane also has a per-window split-tree
/// id that IS a bare `usize`, minted from a different counter. Both used to be
/// `usize`, so passing one where the other belonged compiled cleanly and misrouted
/// an authorization check (r10 audit B4); now it is a type error. Serialized as
/// its plain number on the wire.
///
/// ```compile_fail
/// use atrium::ctl::{in_subtree, AgentId};
/// // A split-tree pane id (a bare usize) is not an agent id: this must not compile.
/// let split_tree_id: usize = 1;
/// in_subtree(split_tree_id, AgentId(0), &[]);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AgentId(pub usize);

impl std::fmt::Display for AgentId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A parsed control request.
#[derive(Clone, PartialEq)]
pub struct Request {
    /// The agent id of the pane that issued this (from `ATRIUM_PANE`), if any. This
    /// is *self-reported* and used only as a hint; the server authenticates the
    /// caller by [`Request::token`], never by trusting this field.
    pub caller: Option<usize>,
    /// The pane's capability token (from `ATRIUM_TOKEN`). The server resolves the
    /// real caller identity by matching this against a pane's minted token; absent
    /// or non-matching ⇒ the request is unauthenticated.
    pub token: Option<String>,
    /// An **operator token** ([`crate::operator`]): the credential of a caller
    /// that is not a pane. Its own field, matched only against the session's
    /// operators, as `token` is matched only against panes: neither kind of
    /// token is ever accepted in the other's place.
    pub operator_token: Option<String>,
    pub cmd: Cmd,
}

/// Written by hand so that a `{:?}` of a request can never print a
/// credential: both tokens show only whether they are there.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redact = |t: &Option<String>| t.as_ref().map(|_| "<redacted>");
        f.debug_struct("Request")
            .field("caller", &self.caller)
            .field("token", &redact(&self.token))
            .field("operator_token", &redact(&self.operator_token))
            .field("cmd", &self.cmd)
            .finish()
    }
}

/// The command set (C1: spawn/list; C2: send/status; C3: kill/audit).
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// Open a new worker pane running `argv`, tagged `role`.
    Spawn(SpawnReq),
    /// Report the spawn tree.
    List,
    /// Feed `text` to a target pane's agent as a submitted prompt (queued until
    /// the target is idle).
    Send(SendReq),
    /// Report status: one target, or (no target) the caller's visible subtree.
    Status(StatusReq),
    /// Terminate a target pane **and its whole subtree** (design §5: a kill
    /// tears down descendants, so a lead's `kill` reaps its ICs too).
    Kill(KillReq),
    /// `command`: one allowlisted slash command, delivered to an agent's pane
    /// as its own prompt line.
    Command(CommandReq),
    /// Report the ctl request log (subtree-scoped for a worker), most recent
    /// `tail` entries or all of the in-memory ring.
    Audit(AuditReq),
    /// Read or write the shared board — the team's source-of-truth tracker.
    Board(BoardOp),
    /// Publish to / pull from the shared pub/sub bus — the team's event stream.
    Bus(BusOp),
    /// Kill a target pane's child process and relaunch it in a new working
    /// directory — optionally an ad-hoc worktree created on demand.
    Respawn(RespawnReq),
    /// A pane's mod announces itself: its version and capabilities. About the
    /// caller only ([`crate::modstate`]).
    Hello(HelloReq),
    /// A pane's mod reports its own status, usage or last answer. About the
    /// caller only ([`crate::modstate`]).
    Report(ReportReq),
    /// What is the caller: its pane, role, parent, mode, deny rules, mod and
    /// the board item briefed to its role.
    Whoami,
    /// A pane's last reported answer and status, for an ancestor that spawned
    /// it as a subagent. Subtree-scoped like `send`.
    Answer(AnswerReq),
    /// The caller's queued deliveries (`send`s and bus wakes), handed over and
    /// removed from the queue: the mod submits them through the engine's own
    /// prompt queue instead of atrium typing them. About the caller only.
    Inbox(InboxReq),
    /// Queue a question for a pane's mod, which answers it from a fork of the
    /// pane's own context without interrupting its turn. Subtree-scoped like
    /// `send`; the reply is read with `asked`.
    Ask(AskReq),
    /// The reply to an `ask`, once the pane's mod reported it. Subtree-scoped.
    Asked(AskedReq),
    /// Who touched a file: every pane whose mod reported an edit of it.
    Who(WhoReq),
    /// Did the run loop answer: the atrium's version and uptime. A liveness
    /// probe; token-free.
    Ping,
    /// The session's counters (panes by state, wakes, held inboxes, the bus):
    /// numbers only, token-free. The client renders them as Prometheus text.
    Metrics,
    /// A ticket to attach a terminal to this session (`atrium attach`, W5):
    /// an operator's verb only, in a session started `--attachable`.
    Attach(AttachReq),
    /// What a pane's screen shows.
    Screen(ScreenReq),
    /// One key into an agent's pane, to answer what its screen asks: an
    /// operator's verb only, and only for the screen it saw.
    Press(PressReq),
}

/// An `inbox` request's payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InboxReq {
    /// `--wait`: when nothing is queued, hold the request open until a
    /// delivery lands (or the hold runs out, up to
    /// [`crate::ipc::HOLD_DEADLINE`]) instead of answering with no items.
    /// The mod runs one of these at a time in place of a poll every 1.5 s.
    pub wait: bool,
}

/// An `ask` request's payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskReq {
    /// Pane id (numeric) or role label.
    pub target: String,
    /// The question.
    pub text: String,
}

/// An `asked` request's payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedReq {
    pub target: String,
    /// The ask's id, as the `ask` reply named it.
    pub id: u64,
}

/// A `screen` request's payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenReq {
    /// Pane id (numeric) or role label.
    pub target: String,
}

/// A `press` request's payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PressReq {
    pub target: String,
    /// One of [`PRESS_KEYS`].
    pub key: String,
    /// The `seen` of the `screen` reply this answers.
    pub seen: String,
}

/// What `press` says of a key it does not take.
pub const PRESS_KEYS: &str =
    "press takes one key: 1 to 9, y, n, enter, esc, up, down, tab or space";

/// An `attach` request's payload: what the client says of itself, for the
/// audit log and for a later refusal ("attached by …"). Neither is trusted
/// for anything else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachReq {
    pub pid: Option<i64>,
    pub tty: Option<String>,
}

/// A `who` request's payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhoReq {
    /// A path: real, or relative to a worktree, or a trailing part of one
    /// (`src/x.rs` finds the file in every worktree).
    pub path: String,
}

/// An `answer` request's payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerReq {
    /// Pane id (numeric) or role label.
    pub target: String,
}

impl Cmd {
    /// Is this a read-only command — served to any caller, authenticated or not?
    /// Everything else mutates the fleet or its shared state (spawn, send, kill,
    /// board writes/claims, bus publish/subscribe/resolve) and requires an
    /// authenticated, token-matched caller.
    ///
    /// An exhaustive `match`, deliberately: it used to be a `matches!` in `main.rs`,
    /// which a new variant silently fell out of (as "not read-only" — fail-secure,
    /// but mis-gated). Now adding a command is a compile error here until its
    /// posture is decided, next to the variant (r10 audit B5).
    pub fn is_read_only(&self) -> bool {
        match self {
            Cmd::List | Cmd::Status(_) | Cmd::Audit(_) => true,
            Cmd::Spawn(_) | Cmd::Send(_) | Cmd::Kill(_) | Cmd::Respawn(_) => false,
            Cmd::Command(_) => false,
            // A mod's reports write broker state, and `whoami` answers about
            // the caller, which an unauthenticated request does not have.
            Cmd::Hello(_) | Cmd::Report(_) | Cmd::Whoami => false,
            // An answer is the model's output: only a token-matched ancestor
            // may read it.
            Cmd::Answer(_) => false,
            // Taking deliveries empties the caller's queue.
            Cmd::Inbox(_) => false,
            // A question is queued into a pane; its reply is the model's
            // output: both for a token-matched caller in the pane's tree.
            Cmd::Ask(_) | Cmd::Asked(_) => false,
            // Who touched a file names every edited path of every pane: for
            // a token-matched caller, and only over its own subtree.
            Cmd::Who(_) => false,
            // A probe and a scrape: a version, an uptime and counts. No pane's
            // role, title or words are in either reply.
            Cmd::Ping | Cmd::Metrics => true,
            // A ticket opens a terminal that types as the person at it.
            Cmd::Attach(_) => false,
            // A screen holds the work and what is asked about it: for a
            // token-matched caller, over its own subtree.
            Cmd::Screen(_) => false,
            Cmd::Press(_) => false,
            Cmd::Board(op) => match op {
                BoardOp::Get { .. } | BoardOp::List => true,
                BoardOp::Set { .. }
                | BoardOp::Del { .. }
                | BoardOp::Claim { .. }
                | BoardOp::Release { .. } => false,
            },
            Cmd::Bus(op) => match op {
                BusOp::Feed { .. } | BusOp::Topics | BusOp::Resolutions { .. } => true,
                BusOp::Pub { .. }
                | BusOp::Sub { .. }
                | BusOp::Unsub { .. }
                | BusOp::Resolve { .. }
                | BusOp::Relay { .. } => false,
            },
        }
    }

    /// The audit `(action, detail)` for a request: a stable verb plus a compact,
    /// **secret-free** description (identity *names* only; `send` logs the text
    /// *length*, never the body).
    pub fn audit_label(&self) -> (&'static str, String) {
        // Every field is the caller's, and a request is recorded whether or
        // not it carried a credential: each is scrubbed and bounded on its way
        // in (`audit::field`), so the label never holds raw request text.
        use crate::audit::field as f;
        match self {
            Cmd::List => ("list", String::new()),
            Cmd::Status(sr) => (
                "status",
                match &sr.target {
                    Some(t) => format!("target={}", f(t)),
                    None => "scope=subtree".to_string(),
                },
            ),
            Cmd::Send(sr) => (
                "send",
                format!("target={} len={}", f(&sr.target), sr.text.chars().count()),
            ),
            // A placeholder names no command, role or identity: where it goes
            // is all it carries.
            Cmd::Spawn(sp) if sp.hold => (
                "spawn",
                format!(
                    "hold beside={} size={}",
                    sp.beside
                        .map(|b| b.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    sp.size
                        .map(SpawnSize::as_flag)
                        .unwrap_or_else(|| "-".to_string())
                ),
            ),
            Cmd::Spawn(sp) => {
                let stem = sp
                    .argv
                    .first()
                    .map(|a| crate::bind::command_stem(a))
                    .unwrap_or_default();
                let fork = sp
                    .fork_of
                    .as_deref()
                    .map(|t| format!(" fork_of={}", f(t)))
                    .unwrap_or_default();
                (
                    "spawn",
                    format!(
                        "role={} argv={} identity={}{fork}",
                        f(sp.role.as_deref().unwrap_or("-")),
                        f(&stem),
                        f(sp.identity.as_deref().unwrap_or("-"))
                    ),
                )
            }
            Cmd::Kill(kr) => ("kill", format!("target={}", f(&kr.target))),
            // The name is logged whole only when it is well formed (it is then
            // one of a short alphabet); anything else is shown by its length.
            Cmd::Command(c) => (
                "command",
                if crate::ctl::is_command_name(&c.name) {
                    format!("target={} name={}", f(&c.target), c.name)
                } else {
                    format!(
                        "target={} name=<malformed, {} chars>",
                        f(&c.target),
                        c.name.chars().count()
                    )
                },
            ),
            Cmd::Audit(_) => ("audit", String::new()),
            Cmd::Board(op) => (
                "board",
                match op {
                    BoardOp::Set { key, fields } => {
                        format!("set {} fields={}", f(key), fields.len())
                    }
                    BoardOp::Get { key } => format!("get {}", f(key)),
                    BoardOp::List => "list".to_string(),
                    BoardOp::Del { key } => format!("del {}", f(key)),
                    BoardOp::Claim { key, .. } => format!("claim {}", f(key)),
                    BoardOp::Release { key } => format!("release {}", f(key)),
                },
            ),
            Cmd::Bus(op) => (
                "bus",
                match op {
                    BusOp::Pub {
                        topic,
                        kind,
                        fields,
                        create,
                    } => {
                        let new = if *create { " --new" } else { "" };
                        format!(
                            "pub {}{new} {} fields={}",
                            f(topic),
                            kind.as_str(),
                            fields.len()
                        )
                    }
                    BusOp::Sub { topics } => format!("sub {}", joined(topics)),
                    BusOp::Unsub { topics } => format!("unsub {}", joined(topics)),
                    BusOp::Feed { since } => format!("feed since={since}"),
                    BusOp::Resolve { seq } => format!("resolve {seq}"),
                    BusOp::Topics => "topics".to_string(),
                    BusOp::Relay {
                        topic,
                        kind,
                        fields,
                        origin,
                        hop,
                    } => format!(
                        "relay {} {} origin={} hop={hop} fields={}",
                        f(topic),
                        kind.as_str(),
                        f(origin),
                        fields.len()
                    ),
                    BusOp::Resolutions { since_ms } => format!("resolutions since={since_ms}"),
                },
            ),
            // A teammate command is the caller's text, and it carries a key:
            // the names of the flags atrium knows, and counts, never a value
            // ([`crate::tmux_shim::teammate_audit`]).
            Cmd::Respawn(rr) => match &rr.teammate {
                Some(command) => (
                    "respawn",
                    format!(
                        "target={} {}",
                        f(&rr.target),
                        crate::tmux_shim::teammate_audit(command)
                    ),
                ),
                None => (
                    "respawn",
                    format!(
                        "target={} worktree={}",
                        f(&rr.target),
                        f(rr.worktree.as_deref().unwrap_or("-"))
                    ),
                ),
            },
            Cmd::Hello(h) => (
                "hello",
                format!("mod={} caps={}", f(&h.version), joined(&h.caps)),
            ),
            // The answer's length, never its text: it is the model's output.
            Cmd::Report(r) => (
                "report",
                format!(
                    "status={} context={} answer_len={}{}",
                    r.status.map(|s| s.label()).unwrap_or("-"),
                    r.context_pct
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    r.answer.as_ref().map(|a| a.chars().count()).unwrap_or(0),
                    // The mod's own failures: how many and of which class,
                    // never the message (it is a pane's text).
                    r.failures
                        .as_ref()
                        .map(|x| format!(
                            " fails={} class={}",
                            x.counts.iter().fold(0u64, |a, (_, n)| a.saturating_add(*n)),
                            x.class.map(|c| c.label()).unwrap_or("-")
                        ))
                        .unwrap_or_default()
                ),
            ),
            Cmd::Whoami => ("whoami", String::new()),
            Cmd::Answer(a) => ("answer", format!("target={}", f(&a.target))),
            Cmd::Inbox(i) => (
                "inbox",
                if i.wait {
                    "wait".to_string()
                } else {
                    String::new()
                },
            ),
            // The question's length, never its text.
            Cmd::Ask(a) => (
                "ask",
                format!("target={} len={}", f(&a.target), a.text.chars().count()),
            ),
            Cmd::Asked(a) => ("asked", format!("target={} id={}", f(&a.target), a.id)),
            Cmd::Who(w) => ("who", format!("path={}", crate::audit::field_tail(&w.path))),
            Cmd::Ping => ("ping", String::new()),
            Cmd::Metrics => ("metrics", String::new()),
            Cmd::Attach(a) => (
                "attach",
                crate::attach::describe_client("client", a.pid, a.tty.as_deref()),
            ),
            Cmd::Screen(r) => ("screen", format!("target={}", f(&r.target))),
            Cmd::Press(r) => (
                "press",
                format!("target={} key={}", f(&r.target), f(&r.key)),
            ),
        }
    }
}

/// A list field (topics, caps) for an audit detail: each item scrubbed and
/// bounded, at most eight shown and the rest counted.
fn joined(items: &[String]) -> String {
    const SHOWN: usize = 8;
    let mut out: Vec<String> = items
        .iter()
        .take(SHOWN)
        .map(|i| crate::audit::scrub(i, 32))
        .collect();
    if items.len() > SHOWN {
        out.push(format!("(+{} more)", items.len() - SHOWN));
    }
    out.join(",")
}

/// A `hello` request's payload: what a pane's mod says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloReq {
    /// The mod's version string.
    pub version: String,
    /// The hosting Claude Code's version, when the mod could read it.
    pub engine: Option<String>,
    /// The capabilities it offers; the server keeps those in
    /// [`crate::modstate::CAPS`].
    pub caps: Vec<String>,
}

/// A `report` request's payload: the mod's own status, usage or answer.
pub type ReportReq = crate::modstate::Report;

/// `hello` and `report` are about the caller: a request that names a target
/// is a request to speak for another pane, and is refused outright.
fn refuse_target(v: &Value, cmd: &str) -> Result<(), String> {
    if v.get("target").is_some() {
        return Err(format!(
            "{cmd} is about the caller only: it takes no target"
        ));
    }
    Ok(())
}

/// A `kill` request's payload.
#[derive(Debug, Clone, PartialEq)]
pub struct KillReq {
    /// Pane id (numeric) or role label at the root of the subtree to tear down.
    pub target: String,
}

/// A `respawn` request's payload.
#[derive(Debug, Clone, PartialEq)]
pub struct RespawnReq {
    /// Pane id (numeric) or role label to restart in-place.
    pub target: String,
    /// Name of an ad-hoc worktree to create (via `worktree::plan_for` +
    /// `worktree::ensure`) and use as the relaunched pane's cwd.
    pub worktree: Option<String>,
    /// `--teammate <command line>`: what the tmux shim sends for Claude Code
    /// 2.1.325's `respawn-pane -k -t %N -- <command line>`. A different
    /// request from a plain respawn: the target must be a placeholder the
    /// caller itself made (`spawn` with `hold`), and it becomes the teammate,
    /// once. The line is the caller's text, a POSIX shell command; the server
    /// never runs it, and takes from it only what
    /// [`crate::tmux_shim::vet_teammate`] passes.
    pub teammate: Option<String>,
}

/// An `audit` request's payload.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditReq {
    /// Show only the most recent `n` entries; `None` = the whole in-memory ring.
    pub tail: Option<usize>,
}

/// A `command` request's payload.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandReq {
    /// Pane id (numeric) or role label to deliver to.
    pub target: String,
    /// The slash command, `/<name>`, with no arguments.
    pub name: String,
}

/// A `send` request's payload.
#[derive(Debug, Clone, PartialEq)]
pub struct SendReq {
    /// Pane id (numeric) or role label to deliver to.
    pub target: String,
    /// The task/prompt text to submit.
    pub text: String,
}

/// A `status` request's payload.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusReq {
    /// A specific pane id/role, or `None` for the caller's subtree roll-up.
    pub target: Option<String>,
}

/// The longest lease a board claim may ask for: 365 days. The board stores
/// `now_ms + ttl_ms`, so an unbounded ttl overflows the lease; a year is
/// already far past any task a lease exists to time out.
pub const MAX_TTL_MS: u64 = 365 * 24 * 60 * 60 * 1000;

/// A `board` operation — the shared source-of-truth tracker.
#[derive(Debug, Clone, PartialEq)]
pub enum BoardOp {
    /// Merge `fields` into entry `key` (create if absent); an empty value clears
    /// that field.
    Set {
        key: String,
        fields: Vec<(String, String)>,
    },
    /// Read one entry's fields.
    Get { key: String },
    /// Roll up every entry.
    List,
    /// Remove an entry.
    Del { key: String },
    /// Atomically claim `key` for the caller with an optional lease `ttl_ms`
    /// (`None` ⇒ the board's [`crate::board::DEFAULT_LEASE_MS`]), clamped to
    /// [`MAX_TTL_MS`]. The owner is
    /// derived server-side from the caller, never carried in the request, so a
    /// worker can't claim as someone else.
    Claim { key: String, ttl_ms: Option<u64> },
    /// Release the caller-visible claim on `key`, freeing it for the next taker.
    Release { key: String },
}

/// A `bus` operation — the shared pub/sub event stream ([`crate::bus`]). The
/// server derives *who* (the caller's role or pane) itself, so these payloads
/// never carry the subscriber name — a worker can't publish or subscribe *as*
/// someone else.
#[derive(Debug, Clone, PartialEq)]
pub enum BusOp {
    /// Publish a structured event to `topic` with an urgency `kind`.
    Pub {
        topic: String,
        kind: crate::bus::Kind,
        fields: Vec<(String, String)>,
        /// The `--new` intent: the caller means to create a not-yet-seen topic.
        /// Only meaningful under the soft-gate (no declared vocabulary); a
        /// declared fleet ignores it (no `--new` escape).
        create: bool,
    },
    /// Subscribe the caller to `topics` (merged); `*` is the firehose.
    Sub { topics: Vec<String> },
    /// Unsubscribe the caller from `topics`; empty ⇒ drop all its subscriptions.
    Unsub { topics: Vec<String> },
    /// Pull the caller's subscribed events with `seq > since` (no echo).
    Feed { since: u64 },
    /// Mark a `decision_needed` event answered.
    Resolve { seq: u64 },
    /// An event a bridge carried in from another session (W4): published like
    /// `Pub`, plus where it was first published (`<session>/<pane label>`) and
    /// how many bridges it crossed. An operator's verb only (`bus relay`).
    Relay {
        topic: String,
        kind: crate::bus::Kind,
        fields: Vec<(String, String)>,
        origin: String,
        hop: u8,
    },
    /// Decisions answered after `since_ms`: the cursor a bridge uses to carry an
    /// answer back to a decision's origin. A read.
    Resolutions { since_ms: u64 },
    /// List the active topics with their subscriber counts — discoverability, so
    /// a publisher can see which topics exist and who is actually listening before
    /// firing into the void.
    Topics,
}

/// A `spawn` request's payload.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnReq {
    pub role: Option<String>,
    /// The command to host, e.g. `["claude"]`. Must be non-empty and on the
    /// agent allowlist (checked by [`evaluate_spawn`]).
    pub argv: Vec<String>,
    /// Open in a new window (true, the default) vs. `--here` split beside the
    /// caller (false).
    pub new_window: bool,
    /// Whether the new pane takes the keyboard (true, the default). `--no-focus`
    /// keeps it where it is: what the tmux shim sends for Claude Code's `-d`,
    /// so a lead spawning a teammate does not move its human into it.
    pub focus: bool,
    /// `--here --beside <pane>`: the agent id of the pane to tile the worker
    /// next to, instead of the caller. What the tmux shim sends for a
    /// `split-window -t %N`: Claude Code's second and later teammates split an
    /// existing teammate's pane. The pane must be in the caller's window; one
    /// that is not falls back to the caller, said in the reply's `note`.
    pub beside: Option<usize>,
    /// `--here --size <N%|N>`: how much of the anchor pane's span the new pane
    /// takes (tmux's `split-window -l`), parsed by [`parse_spawn_size`]. `None`
    /// (the default) re-grids the window into equal tiles.
    pub size: Option<SpawnSize>,
    /// The credential identity **name** to run the worker under (`--identity X`),
    /// if any. Subject to delegation scoping ([`delegation_allowed`]): a worker
    /// may only pass down an identity it itself holds. `None` = no identity
    /// (ambient env), the default.
    pub identity: Option<String>,
    /// The permission mode this spawn requested
    /// (`--mode plan|accept|automode|skip`),
    /// if any. `None` ⇒ inherit the session policy (the launch `--trust`). When
    /// set, atrium honors it for the operator (root pane) and, for a non-operator
    /// worker, caps it at the session policy — a worker may match or de-escalate
    /// but never elevate ([`TrustMode::rank`]).
    pub mode: Option<TrustMode>,
    /// Name of an ad-hoc worktree to create and use as the pane's cwd
    /// (`--worktree <name>`). When set, atrium calls `worktree::plan_for` +
    /// `worktree::ensure` before spawning and passes `plan.dir` as cwd.
    pub worktree: Option<String>,
    /// `--here --hold`: a **teammate placeholder** instead of a worker. What
    /// the tmux shim sends for Claude Code 2.1.325's `split-window … -- cat`.
    /// The request names no command: the server starts its own binary in a
    /// mode that only waits (`atrium --tmux-hold`), beside the caller, as a
    /// child of the caller, and marks the pane as a placeholder. A `hold`
    /// request carries no `argv`, role, identity, mode or worktree (each is
    /// a parse error with it), so it cannot be used to start anything else.
    pub hold: bool,
    /// `--shared`: a pane meant to be forked. Its system prompt names no pane,
    /// since a fork inherits it. Off by default, and refused with `hold`.
    pub shared: bool,
    /// `--fork-of <pane id or role>`: start the new claude pane on a copy of
    /// that pane's session. The server checks the source and adds the
    /// `--resume <id> --fork-session` itself.
    pub fork_of: Option<String>,
}

/// The size a `spawn --here --size` asks for the **new** pane, as tmux's
/// `split-window -l` writes it: a share of the anchor pane's span, or a count
/// of cells in the split's direction (columns for a side-by-side split, rows
/// for a stacked one), which the server turns into a share of that span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnSize {
    /// `N%`, `1..=99`.
    Percent(u8),
    /// `N`, at least 1.
    Cells(u32),
}

impl SpawnSize {
    /// The new pane's share in permille, given the anchor's span in cells for a
    /// cell count (a count at or past the span is the whole span, which the
    /// layout then clamps). The layout's own clamp bounds the result.
    pub fn permille(self, span: usize) -> u16 {
        match self {
            SpawnSize::Percent(p) => u16::from(p) * 10,
            SpawnSize::Cells(n) => {
                let span = span.max(1);
                let n = (n as usize).min(span);
                (n * 1000 / span) as u16
            }
        }
    }

    /// The flag's text again (`70%`, `20`), for the wire and for messages.
    pub fn as_flag(self) -> String {
        match self {
            SpawnSize::Percent(p) => format!("{p}%"),
            SpawnSize::Cells(n) => n.to_string(),
        }
    }
}

/// Parse a `--size` value: `N%` with `N` in `1..=99`, or a positive whole
/// number of cells. Anything else is a clear error naming the grammar.
pub fn parse_spawn_size(s: &str) -> Result<SpawnSize, String> {
    let bad = || format!("--size: {s:?} is not a size (use N% with N in 1..=99, or N cells)");
    if let Some(pct) = s.strip_suffix('%') {
        return match pct.parse::<u8>() {
            Ok(p) if (1..=99).contains(&p) => Ok(SpawnSize::Percent(p)),
            _ => Err(bad()),
        };
    }
    match s.parse::<u32>() {
        Ok(n) if n >= 1 => Ok(SpawnSize::Cells(n)),
        _ => Err(bad()),
    }
}

/// Parse a request line (one JSON object) into a [`Request`], or a clear error.
pub fn parse_request(line: &str) -> Result<Request, String> {
    let v = json::parse(line).map_err(|e| format!("bad request json: {e}"))?;
    let caller = v.get("caller").and_then(Value::as_i64).map(|n| n as usize);
    let token = v.get("token").and_then(Value::as_str).map(str::to_string);
    // Present but not a string is an error, never an absence: a request that
    // claims to be an operator's must not fall through to another identity.
    let operator_token = match v.get("operator_token") {
        None => None,
        Some(Value::String(t)) => Some(t.clone()),
        Some(_) => return Err("operator_token must be a string".to_string()),
    };
    let cmd = match v.get("cmd").and_then(Value::as_str) {
        Some("spawn") => {
            // Present but not a boolean is an error, never an absence: the
            // flag changes what the request is.
            let hold = match v.get("hold") {
                None => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err("hold must be true or false".to_string()),
            };
            let shared = match v.get("shared") {
                None => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err("shared must be true or false".to_string()),
            };
            let argv = match v.get("argv").and_then(Value::as_array) {
                Some(items) => items
                    .iter()
                    .map(|it| it.as_str().map(str::to_string))
                    .collect::<Option<Vec<String>>>()
                    .ok_or_else(|| "argv must be an array of strings".to_string())?,
                None if hold && v.get("argv").is_none() => Vec::new(),
                None => return Err("spawn needs an argv array".to_string()),
            };
            // Present but not a string is an error, never an absence: a
            // spawn that asked for a fork must not start a fresh agent.
            let fork_of = match v.get("fork_of") {
                None => None,
                Some(Value::String(t)) => Some(t.clone()),
                Some(_) => return Err("fork_of must be a string".to_string()),
            };
            if hold {
                // A placeholder is atrium's own program, beside the caller.
                // Anything that would make it something else is refused,
                // not ignored.
                let extra = ["role", "identity", "mode", "worktree", "shared", "fork_of"]
                    .into_iter()
                    .find(|k| v.get(k).is_some());
                if !argv.is_empty() || extra.is_some() {
                    return Err(format!(
                        "a hold spawn is a placeholder: it takes no {}",
                        extra.unwrap_or("command")
                    ));
                }
                if v.get("window").and_then(Value::as_bool) != Some(false) {
                    return Err(
                        "a hold spawn goes beside the caller (--here), not in a new window"
                            .to_string(),
                    );
                }
            }
            let role = v.get("role").and_then(Value::as_str).map(str::to_string);
            let new_window = v.get("window").and_then(Value::as_bool).unwrap_or(true);
            let focus = v.get("focus").and_then(Value::as_bool).unwrap_or(true);
            let beside = v
                .get("beside")
                .and_then(Value::as_i64)
                .and_then(|n| usize::try_from(n).ok());
            let identity = v
                .get("identity")
                .and_then(Value::as_str)
                .map(str::to_string);
            let mode = v
                .get("mode")
                .and_then(Value::as_str)
                .and_then(TrustMode::from_policy_keyword);
            // An unparseable mode used to collapse to `None`, which is
            // indistinguishable from "no mode given" — so it INHERITED THE
            // SESSION POLICY and failed open toward the more permissive setting.
            // The client rejects unknown modes, so only a hand-rolled or hostile
            // request reaches here, which is exactly the caller not to be lenient
            // with. Present-but-unparseable is now an error, not an absence.
            if mode.is_none() {
                if let Some(raw) = v.get("mode").and_then(Value::as_str) {
                    return Err(format!(
                        "unknown mode {raw:?} (use plan, accept, automode or skip)"
                    ));
                }
            }
            // Present-but-unparseable is an error here too, for the same
            // reason: only a hand-rolled request reaches this with a bad size.
            let size = match v.get("size").and_then(Value::as_str) {
                Some(raw) => Some(parse_spawn_size(raw)?),
                None => None,
            };
            Cmd::Spawn(SpawnReq {
                role,
                argv,
                new_window,
                focus,
                beside,
                size,
                identity,
                mode,
                worktree: v
                    .get("worktree")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                hold,
                shared,
                fork_of,
            })
        }
        Some("list") => Cmd::List,
        Some("ping") => Cmd::Ping,
        Some("metrics") => Cmd::Metrics,
        Some("send") => {
            let target = v
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| "send needs a target".to_string())?
                .to_string();
            let text = v
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| "send needs text".to_string())?
                .to_string();
            Cmd::Send(SendReq { target, text })
        }
        Some("status") => {
            let target = v.get("target").and_then(Value::as_str).map(str::to_string);
            Cmd::Status(StatusReq { target })
        }
        Some("kill") => {
            let target = v
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| "kill needs a target".to_string())?
                .to_string();
            Cmd::Kill(KillReq { target })
        }
        Some("command") => {
            let target = v
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| "command needs a target".to_string())?
                .to_string();
            let name = v
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    "command needs a name (a slash command, such as /compact)".to_string()
                })?
                .to_string();
            // The request is the bare name. A field that would carry more is
            // refused, never dropped: this release delivers no arguments.
            if v.get("args").is_some() || v.get("text").is_some() || v.get("argv").is_some() {
                return Err("command takes a name and no arguments".to_string());
            }
            Cmd::Command(CommandReq { target, name })
        }
        Some("respawn") => {
            let target = v
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| "respawn needs a target".to_string())?
                .to_string();
            let worktree = v
                .get("worktree")
                .and_then(Value::as_str)
                .map(str::to_string);
            // Present but not a string is an error, never an absence: with
            // it gone the request would be a plain respawn of the target.
            let teammate = match v.get("teammate") {
                None => None,
                Some(Value::String(line)) => Some(line.clone()),
                Some(_) => return Err("teammate must be a command line (a string)".to_string()),
            };
            if teammate.is_some() && v.get("worktree").is_some() {
                return Err(
                    "a teammate respawn takes no worktree (the teammate starts where its \
                     command line says, if atrium allows that directory)"
                        .to_string(),
                );
            }
            // A teammate runs under its lead pane's own identity, from
            // atrium's record of the lead. A request that names one, or a
            // mode, is asking for something this verb does not grant.
            if teammate.is_some() {
                if let Some(extra) = ["identity", "mode", "role", "argv", "env"]
                    .into_iter()
                    .find(|k| v.get(k).is_some())
                {
                    return Err(format!(
                        "a teammate respawn takes no {extra}: the teammate's identity, \
                         mode, role and command are atrium's to decide"
                    ));
                }
            }
            Cmd::Respawn(RespawnReq {
                target,
                worktree,
                teammate,
            })
        }
        Some("audit") => {
            let tail = v
                .get("tail")
                .and_then(Value::as_i64)
                .map(|n| n.max(0) as usize);
            Cmd::Audit(AuditReq { tail })
        }
        Some("hello") => {
            refuse_target(&v, "hello")?;
            let version = v
                .get("mod")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "hello needs mod=<version>".to_string())?
                .to_string();
            let engine = v.get("engine").and_then(Value::as_str).map(str::to_string);
            let caps = match v.get("caps") {
                None => Vec::new(),
                Some(Value::Array(items)) => items
                    .iter()
                    .map(|it| it.as_str().map(str::to_string))
                    .collect::<Option<Vec<String>>>()
                    .ok_or_else(|| "caps must be an array of strings".to_string())?,
                Some(Value::String(list)) => list
                    .split(',')
                    .map(str::trim)
                    .filter(|c| !c.is_empty())
                    .map(str::to_string)
                    .collect(),
                Some(_) => return Err("caps must be an array of strings".to_string()),
            };
            Cmd::Hello(HelloReq {
                version,
                engine,
                caps,
            })
        }
        Some("report") => {
            refuse_target(&v, "report")?;
            let status = match v.get("status").and_then(Value::as_str) {
                Some(label) => Some(crate::modstate::ModStatus::parse(label).ok_or_else(|| {
                    format!(
                        "unknown status {label:?} (use working, waiting-approval, \
                         waiting-prompt, idle, errored or ended)"
                    )
                })?),
                None => None,
            };
            let reason = v.get("reason").and_then(Value::as_str).map(str::to_string);
            let context_pct = match v.get("context") {
                None => None,
                Some(n) => Some(
                    n.as_i64()
                        .filter(|p| (0..=100).contains(p))
                        .map(|p| p as u8)
                        .ok_or_else(|| "context must be a whole number 0..100".to_string())?,
                ),
            };
            let cost_usd = match v.get("cost") {
                None => None,
                Some(n) => Some(
                    n.as_f64()
                        .filter(|c| c.is_finite() && *c >= 0.0)
                        .ok_or_else(|| "cost must be a non-negative number".to_string())?,
                ),
            };
            let cost_since = match v.get("since") {
                None => None,
                Some(_) if cost_usd.is_none() => {
                    return Err("since goes with a cost: report cost=<usd> since=<ms>".to_string())
                }
                Some(n) => Some(
                    n.as_i64()
                        .filter(|t| *t >= 0)
                        .map(|t| t as u64)
                        .ok_or_else(|| "since must be a whole number of ms".to_string())?,
                ),
            };
            let turns = match v.get("turns") {
                None => None,
                Some(n) => Some(
                    n.as_i64()
                        .filter(|t| *t >= 0)
                        .map(|t| t as u64)
                        .ok_or_else(|| "turns must be a whole number".to_string())?,
                ),
            };
            let answer = v.get("answer").and_then(Value::as_str).map(str::to_string);
            let doing = v.get("doing").and_then(Value::as_str).map(str::to_string);
            let touched = match v.get("touched") {
                None => Vec::new(),
                Some(Value::String(one)) => vec![one.clone()],
                Some(Value::Array(items)) => items
                    .iter()
                    .map(|it| it.as_str().map(str::to_string))
                    .collect::<Option<Vec<String>>>()
                    .ok_or_else(|| "touched must be an array of paths".to_string())?,
                Some(_) => return Err("touched must be an array of paths".to_string()),
            };
            let ask = match (v.get("ask"), v.get("reply")) {
                (None, None) => None,
                (Some(id), Some(reply)) => {
                    let id = id
                        .as_i64()
                        .filter(|n| *n > 0)
                        .map(|n| n as u64)
                        .ok_or_else(|| "ask must be the id the ask reply named".to_string())?;
                    let reply = reply
                        .as_str()
                        .ok_or_else(|| "reply must be text".to_string())?;
                    Some((id, reply.to_string()))
                }
                _ => return Err("a reply names its ask: report ask=<id> reply=<text>".to_string()),
            };
            // What the mod counted of its own failures: `fail` (counts per
            // hook), with the last one's `fail_class` and `fail_msg`. Hostile
            // like every field: the counts parse strictly or the request is
            // refused, the class is one of five words, and the message is
            // scrubbed and cut where it is stored.
            let failures = match (v.get("fail"), v.get("fail_class"), v.get("fail_msg")) {
                (None, None, None) => None,
                (Some(Value::String(counts)), class, message) => {
                    let class = match class {
                        None => None,
                        Some(c) => Some(
                            c.as_str()
                                .and_then(crate::modstate::FailClass::parse)
                                .ok_or_else(|| {
                                    "fail_class is api, timeout, ctl, shape or hook".to_string()
                                })?,
                        ),
                    };
                    let message = match message {
                        None => None,
                        Some(m) => Some(
                            m.as_str()
                                .ok_or_else(|| "fail_msg must be text".to_string())?
                                .to_string(),
                        ),
                    };
                    // Where the last one happened: the key of its count.
                    let at = match v.get("fail_at") {
                        None => None,
                        Some(a) => Some(crate::modstate::parse_fail_site(
                            a.as_str()
                                .ok_or_else(|| "fail_at must be a hook's name".to_string())?,
                        )?),
                    };
                    // How many of them its own hooks threw: a whole number.
                    let thrown = match v.get("fail_thrown") {
                        None => None,
                        Some(n) => Some(
                            n.as_i64()
                                .filter(|n| *n >= 0)
                                .map(|n| n as u64)
                                .ok_or_else(|| "fail_thrown must be a whole number".to_string())?,
                        ),
                    };
                    Some(crate::modstate::FailureReport {
                        counts: crate::modstate::parse_fail_counts(counts)?,
                        class,
                        message,
                        at,
                        thrown,
                    })
                }
                _ => {
                    return Err(
                        "a failure report names its counts: report fail=<hook>:<n>[,...] \
                         [fail_class=<class>] [fail_at=<hook>] [fail_msg=<text>]"
                            .to_string(),
                    )
                }
            };
            if failures.is_none() && (v.get("fail_at").is_some() || v.get("fail_thrown").is_some())
            {
                return Err(
                    "a failure report names its counts: report fail=<hook>:<n>[,...] \
                     [fail_class=<class>] [fail_at=<hook>] [fail_msg=<text>]"
                        .to_string(),
                );
            }
            let r = ReportReq {
                status,
                reason,
                context_pct,
                cost_usd,
                cost_since,
                turns,
                answer,
                doing,
                touched,
                ask,
                failures,
            };
            if r == ReportReq::default() {
                return Err(
                    "report needs at least one of status, reason, context, cost, turns, answer, \
                     doing, touched, fail or ask+reply"
                        .to_string(),
                );
            }
            Cmd::Report(r)
        }
        Some("ask") => {
            let target = v
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| "ask needs a target".to_string())?
                .to_string();
            let text = v
                .get("text")
                .and_then(Value::as_str)
                .filter(|t| !t.trim().is_empty())
                .ok_or_else(|| "ask needs a question".to_string())?
                .to_string();
            Cmd::Ask(AskReq { target, text })
        }
        Some("asked") => {
            let target = v
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| "asked needs a target".to_string())?
                .to_string();
            let id = v
                .get("id")
                .and_then(Value::as_i64)
                .filter(|n| *n > 0)
                .map(|n| n as u64)
                .ok_or_else(|| "asked needs the ask's id".to_string())?;
            Cmd::Asked(AskedReq { target, id })
        }
        Some("who") => {
            let path = v
                .get("path")
                .and_then(Value::as_str)
                .filter(|p| !p.trim().is_empty())
                .ok_or_else(|| "who needs a path".to_string())?
                .to_string();
            Cmd::Who(WhoReq { path })
        }
        Some("whoami") => Cmd::Whoami,
        Some("attach") => Cmd::Attach(AttachReq {
            pid: v.get("pid").and_then(Value::as_i64),
            tty: v.get("tty").and_then(Value::as_str).map(str::to_string),
        }),
        Some("inbox") => {
            refuse_target(&v, "inbox")?;
            let wait = v.get("wait").and_then(Value::as_bool).unwrap_or(false);
            Cmd::Inbox(InboxReq { wait })
        }
        Some(verb @ ("screen" | "press")) => {
            let text = |k: &str| {
                let found = v.get(k).and_then(Value::as_str);
                found
                    .map(str::to_string)
                    .ok_or_else(|| format!("{verb} needs a {k}"))
            };
            let target = text("target")?;
            if verb == "screen" {
                Cmd::Screen(ScreenReq { target })
            } else {
                Cmd::Press(PressReq {
                    target,
                    key: text("key")?,
                    seen: text("seen")?,
                })
            }
        }
        Some("answer") => {
            let target = v
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| "answer needs a target".to_string())?
                .to_string();
            Cmd::Answer(AnswerReq { target })
        }
        Some("board") => {
            let key = || -> Result<String, String> {
                v.get("key")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| "board needs a key".to_string())
            };
            let op = match v.get("op").and_then(Value::as_str) {
                Some("set") => {
                    let fields = v
                        .get("fields")
                        .and_then(Value::as_object)
                        .map(|o| {
                            o.iter()
                                .filter_map(|(k, val)| {
                                    val.as_str().map(|s| (k.clone(), s.to_string()))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    BoardOp::Set {
                        key: key()?,
                        fields,
                    }
                }
                Some("get") => BoardOp::Get { key: key()? },
                Some("list") => BoardOp::List,
                Some("del") => BoardOp::Del { key: key()? },
                Some("claim") => {
                    let ttl_ms = v
                        .get("ttl_ms")
                        .and_then(Value::as_i64)
                        .filter(|n| *n > 0)
                        .map(|n| (n as u64).min(MAX_TTL_MS));
                    BoardOp::Claim {
                        key: key()?,
                        ttl_ms,
                    }
                }
                Some("release") => BoardOp::Release { key: key()? },
                other => {
                    return Err(format!(
                        "board op must be set|get|list|del|claim|release (got {other:?})"
                    ))
                }
            };
            Cmd::Board(op)
        }
        Some("bus") => {
            let op = match v.get("op").and_then(Value::as_str) {
                Some(op @ ("pub" | "relay")) => {
                    let topic = v
                        .get("topic")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "bus pub needs a topic".to_string())?
                        .to_string();
                    let kind = v
                        .get("kind")
                        .and_then(Value::as_str)
                        .and_then(crate::bus::Kind::from_keyword)
                        .unwrap_or(crate::bus::Kind::Fyi);
                    let fields = v
                        .get("fields")
                        .and_then(Value::as_object)
                        .map(|o| {
                            o.iter()
                                .filter_map(|(k, val)| {
                                    val.as_str().map(|s| (k.clone(), s.to_string()))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if op == "relay" {
                        let origin = v
                            .get("origin")
                            .and_then(Value::as_str)
                            .ok_or_else(|| "bus relay needs an origin".to_string())?
                            .to_string();
                        let hop = v
                            .get("hop")
                            .and_then(Value::as_i64)
                            .ok_or_else(|| "bus relay needs a hop".to_string())?;
                        let hop = u8::try_from(hop)
                            .map_err(|_| "bus relay hop must be 1 to 255".to_string())?;
                        BusOp::Relay {
                            topic,
                            kind,
                            fields,
                            origin,
                            hop,
                        }
                    } else {
                        let create = v.get("create").and_then(Value::as_bool).unwrap_or(false);
                        BusOp::Pub {
                            topic,
                            kind,
                            fields,
                            create,
                        }
                    }
                }
                Some("sub") | Some("unsub") => {
                    let topics = v
                        .get("topics")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|t| t.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    if v.get("op").and_then(Value::as_str) == Some("sub") {
                        BusOp::Sub { topics }
                    } else {
                        BusOp::Unsub { topics }
                    }
                }
                Some("feed") => {
                    let since = v.get("since").and_then(Value::as_i64).unwrap_or(0).max(0) as u64;
                    BusOp::Feed { since }
                }
                Some("resolve") => {
                    let seq = v
                        .get("seq")
                        .and_then(Value::as_i64)
                        .ok_or_else(|| "bus resolve needs a seq".to_string())?
                        .max(0) as u64;
                    BusOp::Resolve { seq }
                }
                Some("topics") => BusOp::Topics,
                Some("resolutions") => {
                    let since_ms =
                        v.get("since").and_then(Value::as_i64).unwrap_or(0).max(0) as u64;
                    BusOp::Resolutions { since_ms }
                }
                other => {
                    return Err(format!(
                        "bus op must be pub|sub|unsub|feed|resolve|topics|relay|resolutions \
                         (got {other:?})"
                    ))
                }
            };
            Cmd::Bus(op)
        }
        Some(other) => return Err(format!("unknown command {other:?}")),
        None => return Err("request has no \"cmd\"".to_string()),
    };
    Ok(Request {
        caller,
        token,
        operator_token,
        cmd,
    })
}
