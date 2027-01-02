//! atrium — tmux for agents, on the nativelite stack alone (`pty` +
//! `rawterm` + `ansi`; zero third-party dependencies).
//!
//! A multi-agent terminal: each pane hosts one of *your own* CLIs — a
//! coding agent, a shell — on a real pseudo-terminal, full screen, with a
//! one-line status bar naming every pane and flagging activity in the ones
//! you are not watching. `Ctrl+A` is the prefix: digits switch panes,
//! `c` opens a new one, `n`/`p` cycle, `x` kills, `q` quits.
//!
//! The architecture is deliberate **passthrough**: the active pane's VT
//! byte stream goes straight to your real terminal (perfect fidelity — the
//! outer terminal does the emulation), and your keystrokes go straight
//! back, undecoded. On Windows, ConPTY maintains each pane's screen
//! itself and repaints in full on resize, so switching panes is a resize
//! nudge, not a rebuilt frame. atrium hosts programs; it never inspects,
//! modifies, or credentials them.

pub mod argv;
pub mod attach;
pub mod attention;
pub mod audit;
pub mod bar;
pub mod bind;
pub mod bridge;
pub mod budget;
pub mod buildpool;
pub mod cgroup;
pub mod claude_teams;
pub mod codex_hooks;
pub mod config;
pub mod context;
pub mod cost;
pub mod ctl;
pub mod deliver;
pub mod events;
// The coordination layer (board + bus) now lives in the `abus` org crate;
// re-exported here so `atrium::board` / `atrium::bus` (and `crate::bus` inside the
// crate) keep resolving unchanged.
pub use abus::{board, bus};
pub mod filter;
pub mod fleet;
pub mod help;
pub mod identity;
pub mod input;
pub mod ipc;
pub mod layout;
pub mod memguard;
pub mod modfiles;
pub mod modstate;
pub mod operator;
pub mod orphan;
pub mod proc;
pub mod proof;
pub mod reap;
pub mod records;
pub mod resolve;
pub mod resources;
pub mod screen;
pub mod select;
pub mod session;
pub mod session_store;
pub mod signals;
pub mod spawn;
pub mod status_hooks;
pub mod stuck;
pub mod templates;
pub mod theme;
pub mod tile;
pub mod tmux_shim;
pub mod trust;
pub mod uid;
pub mod vendors;
pub mod warden;
pub mod worktree;

#[cfg(test)]
pub(crate) mod test_env;
#[cfg(test)]
mod test_plain_env;
