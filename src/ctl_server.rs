//! The control-plane server: turn a `ctl` request line into its typed
//! [`atrium::ctl::Reply`] against the live windows, and flush queued `ctl send`
//! deliveries. Moved out of `main.rs` verbatim (r10 audit B11) — the run loop
//! calls in here; nothing here owns the terminal.

mod dispatch;
mod panes;
mod reply;
mod respawn;
mod screen;
mod sends;
mod spawn;
mod wake;

#[cfg(test)]
mod testutil;

pub(crate) use dispatch::held_reply_lost;
pub(crate) use dispatch::mark_session_start;
pub(crate) use dispatch::{
    apply_ctl, decision_for_agent, inbox_items, CtlEffect, CtlSession, INBOX_NO_CAP,
};
pub(crate) use dispatch::{post_of_pane, Post};
pub(crate) use panes::{
    chain, ctl_candidates, ctl_parents, effective_mode, is_claude_pane, pane_by_agent,
    pane_by_agent_mut, pane_label, status_label,
};
pub(crate) use reply::truncate;
pub(crate) use screen::dialog_on_screen;
pub(crate) use sends::screen_has;
pub(crate) use sends::{flush_sends, tell, untell, PendingSend};
