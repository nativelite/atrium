//! The spending limits, once a second ([`atrium::budget`]): price the claude
//! panes' transcripts (a mod reports only when a turn ends, and a turn can be
//! hours long), say when a limit is neared or reached, and pause agents past one
//! when the fleet asked for that. A session with no budget does none of it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use super::RunState;
use crate::ctl_server::{self, pane_by_agent, pane_by_agent_mut, pane_label, post_of_pane, Post};
use crate::*;
use atrium::budget::{dollars, Level, Notice};

const TICK_MS: u64 = 1_000;
/// How often transcripts are priced. They are read whole, on a thread.
const PRICE_MS: u64 = 20_000;
/// How long between two interrupts of one pane: a second Esc close behind the
/// first is a command of its own to Claude Code.
const INTERRUPT_MS: u64 = 10_000;

/// A file's price at the length it had.
type Priced = HashMap<PathBuf, (u64, Option<f64>)>;

/// What a pricing thread sends back: each pane's total, and its cache.
type Prices = (Vec<(AgentId, String, Option<f64>)>, Priced);

/// The loop's side of the budget.
#[derive(Default)]
pub(super) struct Watch {
    tick_at: u64,
    price_at: u64,
    pricing: Option<Receiver<Prices>>,
    priced: Priced,
    interrupted: HashMap<usize, u64>,
}

/// The price of a transcript and of its subagents' beside it.
fn price(transcript: &Path, cache: &mut Priced) -> Option<f64> {
    let mut files = vec![transcript.to_path_buf()];
    if let Ok(dir) = std::fs::read_dir(transcript.with_extension("").join("subagents")) {
        files.extend(
            dir.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "jsonl")),
        );
    }
    let mut sum = Some(0.0);
    for file in files {
        let len = std::fs::metadata(&file).ok()?.len();
        let usd = match cache.get(&file) {
            Some((at, usd)) if *at == len => *usd,
            _ => {
                let bytes = std::fs::read(&file).ok()?;
                let text = String::from_utf8_lossy(&bytes);
                atrium::cost::read_transcript("", &text).usd
            }
        };
        cache.insert(file, (len, usd));
        sum = sum.zip(usd).map(|(a, b)| a + b);
    }
    sum
}

impl RunState<'_> {
    pub(super) fn budget_tick(&mut self) {
        if !self.mods.budget.book.on() {
            // Switched off at the prompt: nothing stays paused or shown.
            if self.budget.tick_at != 0 {
                self.budget = Watch::default();
                for (id, _) in ctl_server::ctl_candidates(&self.windows) {
                    self.mods.budget.watch(id.0, &[], 0);
                }
                atrium::budget::set_session_book(self.mods.budget.book.clone());
                self.force_repaint = true;
            }
            return;
        }
        let now = atrium::session_store::now_ms();
        if now.saturating_sub(self.budget.tick_at) < TICK_MS {
            return;
        }
        self.budget.tick_at = now;
        self.budget_price(now);
        for notice in self.mods.budget.notices() {
            self.budget_say(&notice);
        }
        self.budget_pause(now);
        if atrium::budget::session_book().as_ref() != Some(&self.mods.budget.book) {
            atrium::budget::set_session_book(self.mods.budget.book.clone());
            self.force_repaint = true;
        }
    }

    /// Collect the last pricing, or start one when it is due.
    fn budget_price(&mut self, now: u64) {
        if let Some(rx) = &self.budget.pricing {
            let (prices, cache) = match rx.try_recv() {
                Ok(done) => done,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => (Vec::new(), Priced::new()),
            };
            self.budget.pricing = None;
            self.budget.priced = cache;
            for (id, session, usd) in prices {
                // No price for its model, but its mod counts it turn by turn.
                if usd.is_none() && self.mods.counts_cost(id.0) {
                    continue;
                }
                let chain = ctl_server::chain(&self.windows, id);
                if self.mods.budget.read(id.0, &session, &chain, usd) {
                    self.budget_unpriced(id);
                }
            }
        }
        if now.saturating_sub(self.budget.price_at) < PRICE_MS {
            return;
        }
        let work: Vec<(AgentId, String, PathBuf)> = self
            .windows
            .iter()
            .flat_map(|w| &w.panes)
            .filter(|p| !p.exited && ctl_server::is_claude_pane(p))
            .filter_map(|p| {
                let session = p.session_id.clone()?;
                let path = self.world.transcript_for(&session)?.to_path_buf();
                Some((p.agent_id, session, path))
            })
            .collect();
        if work.is_empty() {
            return;
        }
        self.budget.price_at = now;
        let mut cache = std::mem::take(&mut self.budget.priced);
        let (tx, rx) = std::sync::mpsc::channel();
        let started = std::thread::Builder::new()
            .name("atrium-budget".to_string())
            .spawn(move || {
                let prices = work
                    .into_iter()
                    .map(|(id, session, path)| (id, session, price(&path, &mut cache)))
                    .collect();
                let _ = tx.send((prices, cache));
            });
        self.budget.pricing = started.is_ok().then_some(rx);
    }

    /// Say something of a pane on the `atrium` topic ([`post_of_pane`]).
    pub(super) fn post(
        &mut self,
        kind: atrium::bus::Kind,
        verb: &str,
        f: &[(String, String)],
        detail: &str,
    ) {
        post_of_pane(
            Post {
                windows: &self.windows,
                bus: &mut self.bus,
                pending: &mut self.pending_sends,
                mods: &self.mods,
                audit: &mut self.ctl_audit,
            },
            (kind, verb),
            f,
            detail,
            atrium::session_store::now_ms(),
        );
        self.force_repaint = true;
    }

    /// A pane whose model has no price here, and no mod to say what it costs.
    fn budget_unpriced(&mut self, id: AgentId) {
        let Some(p) = pane_by_agent(&self.windows, id) else {
            return;
        };
        let me = pane_label(id, p.role.as_deref());
        let msg = format!(
            "{me} is not counted in the budget: atrium has no price for its model, and its mod \
             reports no cost"
        );
        self.flash = Some((msg.clone(), Instant::now()));
        let fields = [("msg".to_string(), msg)];
        let detail = format!("pane={id}");
        self.post(atrium::bus::Kind::Fyi, "budget-unpriced", &fields, &detail);
    }

    fn budget_say(&mut self, n: &Notice) {
        let who = n.who.as_deref();
        let whose = who.unwrap_or("the fleet");
        let agent = who.map_or(String::new(), |w| format!("{w} "));
        let then = match (n.level, self.mods.budget.book.stop_after_min) {
            (Level::Near, _) => "at the limit no new agents start".to_string(),
            (Level::Reached, None) => "no new agents start; running ones go on".to_string(),
            (Level::Reached, Some(m)) => {
                format!("no new agents start, and running ones are paused in {m} min")
            }
        };
        let mut fields = vec![(
            "msg".to_string(),
            format!(
                "{whose} has spent {} of its {} budget: {then}. Most: {}. The human raises it \
                 at the keyboard: Ctrl+A : budget {agent}<dollars>",
                dollars(n.spent),
                dollars(n.limit),
                self.mods.budget.breakdown(3),
            ),
        )];
        // An agent's own limit is its parent's to act on, when it has one.
        let parent = who.and_then(|w| {
            let panes = || self.windows.iter().flat_map(|w| &w.panes);
            let p = panes().find(|p| pane_label(p.agent_id, p.role.as_deref()) == w)?;
            let up = panes().find(|q| Some(q.agent_id) == p.parent)?;
            Some(pane_label(up.agent_id, up.role.as_deref()))
        });
        fields.extend(parent.map(|p| ("to".to_string(), p)));
        self.flash = Some((
            format!(
                "budget: {whose} at {} of {}",
                dollars(n.spent),
                dollars(n.limit)
            ),
            Instant::now(),
        ));
        let detail = format!("{whose} spent={:.2} limit={:.2}", n.spent, n.limit);
        let kind = atrium::bus::Kind::DecisionNeeded;
        self.post(kind, "budget", &fields, &detail);
    }

    /// Past a limit that pauses: tell a working agent once to save its work, and
    /// after the grace interrupt any turn it is in. Nothing is killed: raising
    /// the limit lets it go on where it was.
    fn budget_pause(&mut self, now: u64) {
        let panes: Vec<(AgentId, bool)> = self
            .windows
            .iter()
            .flat_map(|w| &w.panes)
            .filter(|p| !p.exited && !p.placeholder)
            .filter(|p| p.session_id.is_some())
            .map(|p| {
                let status = self.world.status_for(p.session_id.as_deref());
                (p.agent_id, status == Some(agsess::Status::Working))
            })
            .collect();
        self.budget
            .interrupted
            .retain(|id, _| panes.iter().any(|(p, _)| p.0 == *id));
        for (id, working) in panes {
            let chain = ctl_server::chain(&self.windows, id);
            let first = self.mods.budget.watch(id.0, &chain, now);
            if !working {
                continue;
            }
            if !self.mods.budget.held(id.0) {
                // An idle agent is not woken for it: that is a turn to pay for.
                if first {
                    let grace = self.mods.budget.book.stop_after_min.unwrap_or(0);
                    ctl_server::tell(
                        &mut self.pending_sends,
                        id,
                        format!(
                            "[atrium] The budget is spent. Commit or write down your work now, \
                             start nothing new, then stop: you are paused in {grace} min."
                        ),
                    );
                }
                continue;
            }
            let last = self.budget.interrupted.get(&id.0).copied();
            if last.is_some_and(|at| now.saturating_sub(at) < INTERRUPT_MS) {
                continue;
            }
            self.budget.interrupted.insert(id.0, now);
            let session = pane_by_agent(&self.windows, id).and_then(|p| p.session_id.as_deref());
            if self.world.cut_short(session) {
                self.mods.turn_over(id.0, now);
                self.lay_mod_reports();
                continue;
            }
            let Some(p) = pane_by_agent_mut(&mut self.windows, id) else {
                continue;
            };
            let me = pane_label(id, p.role.as_deref());
            let wrote = p.pty.write(b"\x1b").is_ok();
            self.mods.interrupt(id.0);
            self.ctl_audit
                .record(None, "budget-pause", &format!("pane={id}"), wrote, "");
            self.flash = Some((
                format!("{me} is paused: the budget is spent (Ctrl+A : budget <dollars>)"),
                Instant::now(),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_price_includes_subagents_and_is_none_when_any_part_has_none() {
        let dir = std::env::temp_dir().join(format!("atrium-price-{}", std::process::id()));
        let subs = dir.join("s/subagents");
        std::fs::create_dir_all(&subs).unwrap();
        let line = |model: &str, n: u64| {
            format!(
                r#"{{"type":"assistant","message":{{"id":"m","model":"{model}","usage":{{"output_tokens":{n}}}}}}}"#
            )
        };
        let main = dir.join("s.jsonl");
        let mut cache = Priced::new();
        assert_eq!(price(&main, &mut cache), None, "no transcript yet");
        std::fs::write(&main, line("claude-sonnet-5-6", 100_000)).unwrap();
        assert_eq!(price(&main, &mut cache), Some(1.0));
        std::fs::write(subs.join("a.jsonl"), line("claude-sonnet-5-6", 50_000)).unwrap();
        assert_eq!(price(&main, &mut cache), Some(1.5));
        std::fs::write(subs.join("b.jsonl"), line("who-knows", 1)).unwrap();
        assert_eq!(price(&main, &mut cache), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
