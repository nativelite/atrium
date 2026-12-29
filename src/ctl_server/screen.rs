//! `ctl screen` and `ctl press`: seeing what a pane shows, and answering the
//! prompt on it, from outside the session. In a fleet with no terminal they are
//! how anybody learns what an agent is asking.

use std::hash::{BuildHasher, Hasher};
use std::sync::OnceLock;

use super::dispatch::{is_agent_pane, scope_denied};
use super::panes::{ctl_candidates, pane_by_agent, pane_by_agent_mut, status_label};
use super::CtlSession;
use crate::*;
use atrium::ctl;

/// What Claude Code writes under a prompt that waits for a person, and
/// not while they work ("esc to interrupt").
const DIALOG_FOOTER: &str = "esc to cancel";
/// It is within this many of the last rows with anything on them.
const FOOTER_ROWS: usize = 4;

/// The rows of a screen, without the blanks after each and below the last.
fn rows(screen: &ansi::Screen) -> Vec<String> {
    let mut out: Vec<String> = (0..screen.rows())
        .map(|r| {
            let cells = (0..screen.cols()).map(|c| screen.cell(r, c));
            let row: String = cells
                .filter(|c| c.width != ansi::CellWidth::Continuation)
                .map(|c| c.ch)
                .collect();
            row.trim_end().to_string()
        })
        .collect();
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out
}

/// Does the pane's screen end in a prompt that waits for a person?
///
/// Read from the bottom, and only as far as the last [`FOOTER_ROWS`] rows with
/// anything on them: this runs after every refresh and every served request.
pub(crate) fn dialog_on_screen(p: &Pane) -> bool {
    let screen = p.term.screen();
    let mut row = String::with_capacity(screen.cols());
    let mut seen = 0;
    for r in (0..screen.rows()).rev() {
        row.clear();
        row.extend(
            (0..screen.cols())
                .map(|c| screen.cell(r, c))
                .filter(|c| c.width != ansi::CellWidth::Continuation)
                .map(|c| c.ch),
        );
        if row.trim().is_empty() {
            continue;
        }
        if row.to_lowercase().contains(DIALOG_FOOTER) {
            return true;
        }
        seen += 1;
        if seen == FOOTER_ROWS {
            return false;
        }
    }
    false
}

/// How long a key has to show on the screen before the next may be pressed. A
/// second sent at once would land in the prompt after the one that was seen.
const KEY_SETTLES: Duration = Duration::from_secs(1);

/// A name for what a pane shows, which `press` has to give back, and good for one
/// key. Keyed anew in each session: an agent chooses much of what is on its
/// screen, and must not be able to make two screens that share one.
fn stamp(p: &Pane, text: &str) -> String {
    static KEY: OnceLock<std::collections::hash_map::RandomState> = OnceLock::new();
    let mut h = KEY.get_or_init(Default::default).build_hasher();
    h.write_usize(p.agent_id.0);
    h.write_u64(p.pressed.map_or(0, |(n, _)| n));
    h.write(text.as_bytes());
    format!("{:016x}", h.finish())
}

/// The bytes a terminal sends for a key `press` takes. They answer a prompt and
/// cannot write one; Shift+Tab, which changes the agent's mode, is not among them.
fn bytes_of(key: &str) -> Option<&'static [u8]> {
    Some(match key {
        "1" => b"1",
        "2" => b"2",
        "3" => b"3",
        "4" => b"4",
        "5" => b"5",
        "6" => b"6",
        "7" => b"7",
        "8" => b"8",
        "9" => b"9",
        "y" => b"y",
        "n" => b"n",
        "enter" => b"\r",
        "esc" => b"\x1b",
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "tab" => b"\t",
        "space" => b" ",
        _ => return None,
    })
}

/// `ctl screen`: what a pane shows now, as text. Subtree-scoped like `status`,
/// but never without a credential: a screen holds the work.
pub(super) fn screen(
    r: ctl::ScreenReq,
    caller: Option<AgentId>,
    privileged: bool,
    cx: &CtlSession<'_>,
) -> ctl::Reply {
    let id = match ctl::resolve_target(&r.target, &ctl_candidates(cx.windows)) {
        Ok(id) => id,
        Err(e) => return ctl::reply_err(&e),
    };
    if let Some(deny) = scope_denied(cx.windows, caller, privileged, id) {
        return deny;
    }
    let Some(pane) = pane_by_agent(cx.windows, id) else {
        return ctl::reply_err("screen: target pane not found");
    };
    let text = rows(pane.term.screen()).join("\n");
    let status = cx
        .mods
        .status_for(id.0, atrium::session_store::now_ms())
        .map(|s| s.label())
        .or_else(|| {
            let inferred = cx.world.status_for(pane.session_id.as_deref());
            inferred.map(status_label)
        });
    let seen = stamp(pane, &text);
    ctl::reply_screen(id, status, seen, text)
}

/// `ctl press`: one key into an agent's pane, for an operator. It approves what an
/// agent asked to do, so it is held to what the operator saw: `seen` must name
/// the screen as it is now.
pub(super) fn press(r: ctl::PressReq, cx: &mut CtlSession<'_>) -> ctl::Reply {
    let id = match ctl::resolve_target(&r.target, &ctl_candidates(cx.windows)) {
        Ok(id) => id,
        Err(e) => return ctl::reply_err(&e),
    };
    let Some(bytes) = bytes_of(&r.key) else {
        return ctl::reply_err(ctl::PRESS_KEYS);
    };
    let world = cx.world;
    let Some(pane) = pane_by_agent_mut(cx.windows, id) else {
        return ctl::reply_err("press: target pane not found");
    };
    if !is_agent_pane(pane) || pane.placeholder || pane.exited {
        return ctl::reply_err(&format!(
            "pane {id} is not an agent's pane: a key is pressed only where an agent asks"
        ));
    }
    if pane
        .pressed
        .is_some_and(|(_, at)| at.elapsed() < KEY_SETTLES)
    {
        return ctl::reply_err(&format!(
            "a key was pressed in pane {id} within the last second: look again once it shows"
        ));
    }
    if stamp(pane, &rows(pane.term.screen()).join("\n")) != r.seen {
        return ctl::reply_err(&format!(
            "pane {id} no longer shows what you saw: look again with atrium ctl screen, and \
             press with the new --seen"
        ));
    }
    // At its prompt a key is unsent text, which holds deliveries back as a
    // person's own does; at a dialog it is the answer.
    if !dialog_on_screen(pane) && !world.awaiting_tool_for(pane.session_id.as_deref()) {
        pane.draft.observe(bytes, Instant::now());
    }
    match pane.pty.write(bytes) {
        Ok(_) => {
            let count = pane.pressed.map_or(0, |(n, _)| n);
            pane.pressed = Some((count + 1, Instant::now()));
            ctl::reply_pressed(id, &r.key)
        }
        Err(e) => ctl::reply_err(&format!("could not write to pane {id}: {e}")),
    }
}
