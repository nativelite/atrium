//! Stuck agents ([`atrium::stuck`]): follow each claude pane's transcript, and
//! pause one that repeats a step with the same result. A session with no
//! `stuck_after` does none of it.
//!
//! The pause is an Esc into the pane, and bus wakes held back so nothing starts
//! it again by itself. It ends with the first new prompt, from whoever gives it:
//! the lead's `ctl send`, or the human typing. Nothing is killed.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

use super::RunState;
use crate::ctl_server::{self, pane_by_agent, pane_by_agent_mut, pane_label};
use crate::*;
use atrium::stuck::{Reader, Repeat, Seen};

const TICK_MS: u64 = 2_000;
/// Between two Esc to one pane, and the most it is given.
const INTERRUPT_MS: u64 = 10_000;
const INTERRUPTS: u32 = 3;

type Readers = HashMap<usize, Reader>;
type Found = (Vec<(AgentId, Seen)>, Readers);

struct Pause {
    session: Option<String>,
    interrupts: u32,
    at: u64,
    /// The turn is over: what comes next is new.
    over: bool,
}

/// The loop's side of it.
#[derive(Default)]
pub(super) struct Watch {
    after: Option<usize>,
    tick_at: u64,
    readers: Readers,
    reading: Option<Receiver<Found>>,
    paused: HashMap<usize, Pause>,
}

impl Watch {
    pub(super) fn new(after: Option<usize>) -> Watch {
        Watch {
            after,
            ..Watch::default()
        }
    }
}

/// The pane a fleet calls its lead.
pub(super) fn pane_named_lead(windows: &[Window]) -> Option<&Pane> {
    let mut panes = windows.iter().flat_map(|w| &w.panes);
    panes.find(|q| q.role.as_deref() == Some("lead") && !q.exited)
}

/// Who gives a pane direction: its nearest live ancestor; for a fleet's own
/// agents, which have none, or a pane whose spawners have all exited, the pane
/// named `lead`; else nobody, which is the human.
pub(super) fn lead_of(windows: &[Window], id: AgentId) -> Option<String> {
    let mut up = pane_by_agent(windows, id).and_then(|p| p.parent);
    let mut live = None;
    // Bounded: a parent chain is short, and must not loop on a bad one.
    for _ in 0..32 {
        let Some(q) = up.and_then(|u| pane_by_agent(windows, u)) else {
            break;
        };
        if !q.exited {
            live = Some(q);
            break;
        }
        up = q.parent;
    }
    live.or_else(|| pane_named_lead(windows))
        .filter(|q| q.agent_id != id && !q.exited)
        .map(|q| pane_label(q.agent_id, q.role.as_deref()))
}

impl RunState<'_> {
    pub(super) fn stuck_tick(&mut self) {
        let Some(after) = self.stuck.after else {
            return;
        };
        let now = atrium::session_store::now_ms();
        if let Some(rx) = &self.stuck.reading {
            let (found, readers) = match rx.try_recv() {
                Ok(done) => done,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Found::default(),
            };
            self.stuck.reading = None;
            self.stuck.readers = readers;
            for (id, seen) in found {
                self.stuck_seen(id, &seen, now);
            }
        }
        if now.saturating_sub(self.stuck.tick_at) < TICK_MS {
            return;
        }
        self.stuck.tick_at = now;
        self.stuck_interrupt(now);
        let work: Vec<(AgentId, String, PathBuf, u64)> = self
            .windows
            .iter()
            .flat_map(|w| &w.panes)
            .filter(|p| !p.exited && ctl_server::is_claude_pane(p))
            .filter_map(|p| {
                let session = p.session_id.clone()?;
                let path = self.world.transcript_for(&session)?.to_path_buf();
                Some((p.agent_id, session, path, p.launch_ms))
            })
            .collect();
        let mut readers = std::mem::take(&mut self.stuck.readers);
        readers.retain(|id, _| work.iter().any(|(p, ..)| p.0 == *id));
        let (tx, rx) = std::sync::mpsc::channel();
        let started = std::thread::Builder::new()
            .name("atrium-stuck".to_string())
            .spawn(move || {
                let mut found = Vec::new();
                for (id, session, path, since) in work {
                    let reader = readers.entry(id.0).or_default();
                    if let Ok(seen) = reader.read(&session, &path, after, since) {
                        found.push((id, seen));
                    }
                }
                let _ = tx.send((found, readers));
            });
        self.stuck.reading = started.is_ok().then_some(rx);
    }

    fn stuck_seen(&mut self, id: AgentId, seen: &Seen, now: u64) {
        if let Some(pause) = self.stuck.paused.get_mut(&id.0) {
            pause.over |= seen.interrupted;
            if pause.over && seen.moved {
                self.stuck_release(id);
            }
        } else if let Some(repeat) = &seen.repeat {
            self.stuck_pause(id, repeat, now);
        }
    }

    fn stuck_release(&mut self, id: AgentId) {
        self.stuck.paused.remove(&id.0);
        self.mods.waiting_for_direction.remove(&id.0);
        self.mods.turn_begun(id.0);
        let detail = format!("pane={id}");
        self.ctl_audit
            .record(None, "stuck-released", &detail, true, "");
        self.force_repaint = true;
    }

    /// Bring each paused pane's turn to its end; forget a pause whose pane is
    /// gone or runs another session.
    fn stuck_interrupt(&mut self, now: u64) {
        let ids: Vec<usize> = self.stuck.paused.keys().copied().collect();
        for id in ids {
            let id = AgentId(id);
            let pane = pane_by_agent_mut(&mut self.windows, id).filter(|p| !p.exited);
            let Some(pause) = self.stuck.paused.get_mut(&id.0) else {
                continue;
            };
            let Some(pane) = pane.filter(|p| p.session_id == pause.session) else {
                self.stuck_release(id);
                continue;
            };
            if pause.over {
                // However long the direction takes, it can be delivered.
                self.mods.turn_over(id.0, now);
                self.lay_mod_reports();
                continue;
            }
            let busy = matches!(
                self.world.status_for(pane.session_id.as_deref()),
                Some(agsess::Status::Working | agsess::Status::WaitingApproval)
            );
            if !busy || pause.interrupts >= INTERRUPTS {
                pause.over = now.saturating_sub(pause.at) >= TICK_MS;
                continue;
            }
            if pause.interrupts > 0 && now.saturating_sub(pause.at) < INTERRUPT_MS {
                continue;
            }
            pause.interrupts += 1;
            pause.at = now;
            let _ = pane.pty.write(b"\x1b");
            self.mods.interrupt(id.0);
        }
    }

    fn stuck_pause(&mut self, id: AgentId, r: &Repeat, now: u64) {
        let Some(p) = pane_by_agent(&self.windows, id).filter(|p| !p.exited) else {
            return;
        };
        let me = pane_label(id, p.role.as_deref());
        let to = lead_of(&self.windows, id);
        self.stuck.paused.insert(
            id.0,
            Pause {
                session: p.session_id.clone(),
                interrupts: 0,
                at: now,
                over: false,
            },
        );
        self.mods.waiting_for_direction.insert(id.0);
        self.stuck_interrupt(now);
        let how = if r.failed {
            format!("failed {} times with the same result", r.times)
        } else {
            format!("gave the same result {} times", r.times)
        };
        let target = if me.contains(' ') {
            id.to_string()
        } else {
            me.clone()
        };
        let mut fields = vec![
            ("pane".to_string(), id.0.to_string()),
            (
                "msg".to_string(),
                format!(
                    "{me} looks stuck and is paused: `{}` {how} (\"{}\"). It goes on \
                     when given new direction: atrium ctl send {target} \"...\"",
                    r.step, r.result
                ),
            ),
        ];
        fields.extend(to.map(|to| ("to".to_string(), to)));
        self.flash = Some((
            format!(
                "{me} looks stuck and is paused: the same step {} times",
                r.times
            ),
            Instant::now(),
        ));
        // The step stays off the audit log: a command line can hold a secret.
        let detail = format!("pane={id} times={}", r.times);
        let kind = atrium::bus::Kind::DecisionNeeded;
        self.post(kind, "stuck", &fields, &detail);
    }
}
