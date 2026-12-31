//! Phase 1 of a tick: wait for input, then turn keystrokes into actions.

use super::{Flow, RunState};
use crate::*;

/// How long a first `Ctrl+A q` in an attachable session waits for the second.
const QUIT_CONFIRM: Duration = Duration::from_secs(3);

impl RunState<'_> {
    /// Wait for a key or pane output — woken the moment either arrives — or at
    /// most a tick. `None` when the terminal is gone (the loop then ends).
    pub(super) fn wait_for_input(&mut self) -> Option<Vec<u8>> {
        match &self.keys {
            Some(keys) => {
                self.wake.wait(LOOP_TICK);
                keys.take().ok()
            }
            // No key thread could be started: wait on the keyboard as before.
            // Or there is no keyboard (a headless host): wait on the doorbell.
            None => self.host.wait_without_key_thread(&self.wake),
        }
    }

    /// Feed one read of keystrokes through the command prompt and the prefix
    /// scanner, and act on each action. [`Flow::Exit`] when one quits.
    pub(super) fn handle_keys(&mut self, bytes: &[u8]) -> Flow {
        if !bytes.is_empty() && std::env::var_os("ATRIUM_DEBUG").is_some() {
            let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
            eprint!("[atrium-dbg stdin {}]\r\n", hex.join(" "));
        }
        // The command prompt captures keystrokes: while it is open, keys edit the
        // command line (not the panes), and the scanner is fed nothing. Enter opens
        // the typed command in a new pane; Esc/Ctrl+C cancels.
        let feed: &[u8] = if self.prompt.is_some() {
            feed_prompt(
                &mut self.prompt,
                bytes,
                Desk {
                    windows: &mut self.windows,
                    active: &mut self.active,
                },
                &self.launch,
                &mut self.mods.budget,
                Ui {
                    rows: self.rows,
                    cols: self.cols,
                    out: &mut self.out,
                    flash: &mut self.flash,
                },
            )
            .apply(&mut self.renderer, &mut self.force_repaint);
            b""
        } else {
            bytes
        };
        for action in self.scanner.feed(feed) {
            if self.handle_action(action) == Flow::Exit {
                return Flow::Exit;
            }
        }
        Flow::Continue
    }

    /// One action from the scanner: the prompt's, an overlay's, or the panes'.
    fn handle_action(&mut self, action: Action) -> Flow {
        // The host's two before anything else sees them: `Ctrl+A d`, and a
        // quit that asks first (an attachable session goes on without you if
        // you only meant to leave; ending it is for everyone).
        match action {
            Action::Detach => {
                if let Err(why) = self.host.detach() {
                    self.flash = Some((why.to_string(), Instant::now()));
                }
                self.force_repaint = true;
                return Flow::Continue;
            }
            Action::Quit if self.host.quit_asks_first() => {
                let confirmed = self
                    .quit_armed
                    .take()
                    .is_some_and(|t| t.elapsed() < QUIT_CONFIRM);
                if !confirmed {
                    self.quit_armed = Some(Instant::now());
                    self.flash = Some((
                        "Ctrl+A q again ends this session for everyone; Ctrl+A d detaches \
                         and leaves it running"
                            .to_string(),
                        Instant::now(),
                    ));
                    self.force_repaint = true;
                    return Flow::Continue;
                }
            }
            _ => self.quit_armed = None,
        }
        // Keys that arrived in the same read as the `Ctrl+A :` that opened
        // the prompt belong to it (a paste or a fast typist), not the pane.
        if let (Some(_), Action::Forward(b)) = (&self.prompt, &action) {
            feed_prompt(
                &mut self.prompt,
                b,
                Desk {
                    windows: &mut self.windows,
                    active: &mut self.active,
                },
                &self.launch,
                &mut self.mods.budget,
                Ui {
                    rows: self.rows,
                    cols: self.cols,
                    out: &mut self.out,
                    flash: &mut self.flash,
                },
            )
            .apply(&mut self.renderer, &mut self.force_repaint);
            return Flow::Continue;
        }
        if let Some(outcome) = handle_overlay_key(
            &action,
            &mut self.views,
            Desk {
                windows: &mut self.windows,
                active: &mut self.active,
            },
            &self.world,
            &self.board,
            &mut self.bus,
            Ui {
                rows: self.rows,
                cols: self.cols,
                out: &mut self.out,
                flash: &mut self.flash,
            },
        ) {
            if outcome.apply(&mut self.renderer, &mut self.force_repaint) {
                self.deliberate_exit = true;
                return Flow::Exit;
            }
            return Flow::Continue;
        }
        match action {
            Action::Forward(b) => {
                if let Some(p) = self.windows[self.active].focused_mut() {
                    p.draft.observe(&b, Instant::now());
                    let _ = p.pty.write(&b);
                }
            }
            Action::NextPane
            | Action::PrevPane
            | Action::SwitchTo(_)
            | Action::NewPane
            | Action::NewShellPane
            | Action::SplitH
            | Action::SplitV
            | Action::MoveFocus(_)
            | Action::Zoom
            | Action::KillPane => {
                handle_pane_action(
                    &action,
                    Desk {
                        windows: &mut self.windows,
                        active: &mut self.active,
                    },
                    &self.launch,
                    Ui {
                        rows: self.rows,
                        cols: self.cols,
                        out: &mut self.out,
                        flash: &mut self.flash,
                    },
                )
                .apply(&mut self.renderer, &mut self.force_repaint);
            }
            // With no overlay up these only open one (closing, and switching
            // between overlays, is `handle_overlay_key`'s). Opening is a full
            // repaint: the overlay replaces the panes.
            Action::ToggleBoard => {
                self.views.open_board();
                self.renderer.reset();
                self.force_repaint = true;
            }
            Action::OpenPrompt => {
                // Start the command prompt; subsequent keystrokes edit the line
                // (handled above the scanner) until Enter/Esc.
                self.prompt = Some(String::new());
                self.force_repaint = true;
            }
            Action::ToggleOverview => {
                self.views
                    .open_overview(&self.windows, self.active, &self.world);
                let _ = write!(self.out, "\x1b[?25h");
                self.renderer.reset();
                self.force_repaint = true;
            }
            Action::ToggleLog => {
                self.views.open_log();
                let _ = write!(self.out, "\x1b[?25h");
                self.renderer.reset();
                self.force_repaint = true;
            }
            Action::AskFocused => self.ask_focused(),
            Action::ToggleMouse => self.toggle_mouse(),
            Action::MouseClick { .. }
            | Action::MouseDrag { .. }
            | Action::MouseRelease { .. }
            | Action::MouseScroll { .. } => {
                handle_mouse(
                    &action,
                    &mut self.windows,
                    self.active,
                    &mut self.selection,
                    Ui {
                        rows: self.rows,
                        cols: self.cols,
                        out: &mut self.out,
                        flash: &mut self.flash,
                    },
                )
                .apply(&mut self.renderer, &mut self.force_repaint);
            }
            // Taken at the top of `handle_action`; never reaches here.
            Action::Detach => {}
            Action::Quit => {
                if std::env::var_os("ATRIUM_DEBUG").is_some() {
                    eprint!("[atrium-dbg quit-received]\r\n");
                }
                self.deliberate_exit = true;
                return Flow::Exit;
            }
        }
        Flow::Continue
    }

    /// `Ctrl+A ?`: put the standing question to the focused pane's mod and
    /// open the overlay that shows its reply. A pane without a mod that
    /// answers asks is told so in the bar; nothing is typed into it.
    fn ask_focused(&mut self) {
        let w = &self.windows[self.active];
        let Some(p) = w.pane(w.tree.focus()) else {
            return;
        };
        let id = p.agent_id;
        let label = crate::ctl_server::pane_label(id, p.role.as_deref());
        if !self.mods.has_cap(id.0, "ask") || !self.mods.has_cap(id.0, "inbox") {
            self.flash = Some((
                format!(
                    "{label} has no mod that answers asks (atrium mod install, then restart it)"
                ),
                Instant::now(),
            ));
            self.force_repaint = true;
            return;
        }
        let question = atrium::modstate::ASK_DEFAULT_QUESTION;
        let now = atrium::session_store::now_ms();
        match self.mods.ask(id.0, None, question, now) {
            Ok(ask_id) => {
                self.ctl_audit.record(
                    None,
                    "ask",
                    &format!("target={id} len={}", question.chars().count()),
                    true,
                    &format!("id={ask_id}"),
                );
                self.ask = Some(crate::ask_panel::AskState {
                    pane: id.0,
                    label,
                    id: ask_id,
                    question: question.to_string(),
                    reply: None,
                    since: Instant::now(),
                });
                self.views.open_ask();
                let _ = write!(self.out, "\x1b[?25h");
                self.renderer.reset();
                self.force_repaint = true;
            }
            Err(e) => {
                self.flash = Some((format!("cannot ask {label}: {e}"), Instant::now()));
                self.force_repaint = true;
            }
        }
    }

    /// `Ctrl+A m`: turn atrium's mouse capture on or off.
    fn toggle_mouse(&mut self) {
        self.mouse_on = !self.mouse_on;
        // Keep the terminal's capture and the scanner's parsing in
        // lockstep — set both, and don't leave one on if the other
        // fails.
        if self.host.set_mouse(self.mouse_on).is_ok() {
            self.scanner.set_mouse(self.mouse_on);
            self.flash = Some((
                if self.mouse_on {
                    "mouse: ON — click focuses, drag selects within a tile (copies), wheel scrolls"
                        .to_string()
                } else {
                    "mouse: OFF — native drag to select / copy".to_string()
                },
                Instant::now(),
            ));
        } else {
            self.mouse_on = !self.mouse_on; // revert on failure
            self.flash = Some(("mouse mode unavailable here".to_string(), Instant::now()));
        }
        self.force_repaint = true;
    }
}
