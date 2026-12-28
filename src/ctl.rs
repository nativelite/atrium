//! `atrium ctl` — the verb layer over the control channel ([`crate::ipc`]).
//!
//! Two halves live here:
//! * The **client** ([`ctl_cmd`]): parse `atrium ctl <cmd> …` argv into one JSON
//!   request, read `ATRIUM_CTL` (the endpoint) and `ATRIUM_PANE` (the caller's agent
//!   id) from the environment atrium injected, send it, and print the JSON reply.
//! * The **protocol + policy** the server (the run loop) applies: [`parse_request`]
//!   turns a request line into a typed [`Request`], and [`evaluate_spawn`] is the
//!   *pure* guard — allowlist + depth cap — so the safety rules are unit-tested
//!   without a pty or a running atrium.
//!
//! Surface: `spawn` (open a visible worker — new window or `--here` split, under
//! an optionally-delegated `--identity`), `list` (the org chart), `send`
//! (queue-until-idle task delivery), `status` (agsess-backed), `kill` (subtree
//! teardown), and `audit` (the ctl request log). `send`/`status`/`kill`/`audit`
//! with a target are subtree-scoped; credential delegation is scoped by
//! [`delegation_allowed`] (C3).

/// Environment variable naming the control endpoint, injected into every pane a
/// `--allow-ctl` atrium spawns. Absent → `atrium ctl` refuses (not in a ctl session).
pub const ENV_ADDRESS: &str = "ATRIUM_CTL";
/// Environment variable carrying the *caller* pane's agent id, so the server can
/// attribute a spawn to its parent (spawn tree + depth). Injected per pane.
pub const ENV_PANE: &str = "ATRIUM_PANE";
/// Environment variable carrying the pane's **capability token** — an unguessable
/// per-pane secret minted at spawn. The server authenticates a request by looking
/// up the pane whose token matches (identity comes from the token, not the
/// self-reported `ATRIUM_PANE`), so a pane can neither claim another pane's id nor
/// claim operator. A request with no valid token is *unauthenticated* and may
/// only run read-only commands. Injected per pane alongside `ATRIUM_PANE`.
pub const ENV_TOKEN: &str = "ATRIUM_TOKEN";

/// The default spawn-depth ceiling: the recursion circuit-breaker (design §5).
/// Generous — a real hierarchy is CEO→lead→IC (depth 2–3); this only stops a
/// runaway self-spawning agent. Overridable/removable via `--max-depth`.
pub const DEFAULT_MAX_DEPTH: usize = 6;

mod client;
mod launch;
mod policy;
mod render;
mod reply;
mod request;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod testutil;

pub use client::{
    ask_done, build_request, ctl_cmd, parse_ask, parse_wait, wait_done, AskSpec, UsageError,
    WaitFor, WaitSpec, ASK_DEFAULT_TIMEOUT_S, ASK_MAX_TIMEOUT_S,
};
pub use launch::{
    agent_ctl_directive, parse_flags, TrustMode, AGENT_CTL_DIRECTIVE, SKIP_PERMISSIONS_FLAG,
};
pub use policy::{
    defang_frames, delegation_allowed, evaluate_spawn, extra_allow_from_env, in_subtree,
    is_bare_command, is_command_name, is_ctl_command, is_hidden_char, parse_allow_list,
    parse_commands, resolve_target, sanitize_spawn_argv, send_header, send_into_non_agent_refusal,
    sender_label, session_commands, set_session_commands, text_may_land, vet_command,
    vet_fleet_argv, vet_send_text, vet_spawn_arg, vet_spawn_args, vet_spawn_argv, with_send_header,
    ArgvVerdict, Sender, SpawnDenied, TextFrom, ENV_ALLOW, ENV_AUDIT, PROMPT_LEADERS,
    SEND_CONTROL_REFUSED, SPAWN_ARG_REFUSED, SPAWN_NEEDS_BARE_COMMAND,
};
pub use render::{hyperlink, is_url, status_glyph, status_sgr};
pub use reply::{
    humanize_idle, reply_answer, reply_asked, reply_audit, reply_board_claim, reply_board_del,
    reply_board_entry, reply_board_list, reply_board_release, reply_bus_feed, reply_bus_feed_lost,
    reply_bus_published, reply_bus_published_noted, reply_bus_resolutions, reply_bus_resolved,
    reply_bus_subscribed, reply_bus_topics, reply_err, reply_hello, reply_inbox, reply_killed,
    reply_list, reply_reported, reply_sent, reply_spawned, reply_status_one, reply_who,
    reply_whoami, zero_sub_warning, InboxItem, ListNode, Reply, TreeNode, WhoEntry,
    IDLE_RENDER_MIN_MS,
};
pub use reply::{
    reply_attach, reply_final, reply_metrics, reply_pong, reply_pressed, reply_screen,
    with_mod_health, Metrics, ModHealth, PANE_STATES,
};
pub use request::{
    parse_request, parse_spawn_size, AgentId, AnswerReq, AskReq, AskedReq, AttachReq, AuditReq,
    BoardOp, BusOp, Cmd, CommandReq, HelloReq, InboxReq, KillReq, PressReq, ReportReq, Request,
    RespawnReq, ScreenReq, SendReq, SpawnReq, SpawnSize, StatusReq, WhoReq, MAX_TTL_MS, PRESS_KEYS,
};
