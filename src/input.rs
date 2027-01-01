//! The prefix-key scanner: pure bytes in, actions out.
//!
//! Everything the user types passes through untouched except the prefix
//! (`Ctrl+A`, byte `0x01`), which arms a one-byte command. `Ctrl+A Ctrl+A`
//! sends a literal `0x01` to the pane. The armed state survives chunk
//! boundaries, so a prefix arriving at the end of one read and its command
//! at the start of the next behave identically to both in one read.
//!
//! 0.2 adds the tiling commands (splits, focus movement, zoom) on top of the
//! 0.1 window commands, all additive — every 0.1 key still means what it did.
//! Focus movement accepts both `h/j/k/l` and the arrow keys; an arrow arrives
//! as the three-byte `ESC [ A/B/C/D`, so after the prefix arms, an `ESC` puts
//! the scanner into a short "arrow pending" state that consumes the `[` and the
//! final letter before emitting the move.

/// The prefix byte: Ctrl+A.
pub const PREFIX: u8 = 0x01;

/// A focus-movement direction (arrows or `h/j/k/l`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Bytes to forward to the active pane verbatim.
    Forward(Vec<u8>),
    NextPane,
    PrevPane,
    NewPane,
    /// Open a plain **shell** in a new window — `Ctrl+A !`. Unlike `NewPane`
    /// (which runs the launch command, e.g. claude), this gives you a shell to
    /// drive `atrium ctl` from and see its rendered output.
    NewShellPane,
    KillPane,
    /// Switch to pane index (0-based; from digits 1-9).
    SwitchTo(usize),
    /// Add a pane stacked below — `Ctrl+A "`. The window re-tiles into a
    /// balanced grid biased tall (two → one above the other, four → 2×2).
    SplitH,
    /// Split the focused pane vertically (side by side) — `Ctrl+A %`.
    SplitV,
    /// Move focus between tiled panes — `Ctrl+A` + arrow or `h/j/k/l`.
    MoveFocus(Dir),
    /// Toggle the focused pane to/from full-screen passthrough — `Ctrl+A z`.
    Zoom,
    /// Toggle mouse mode — `Ctrl+A m`. When on, clicks focus panes and are
    /// forwarded to any pane whose child has enabled mouse tracking, and a drag
    /// selects text within one tile (copied on release); when off, the
    /// terminal's native drag-to-select / copy is restored.
    ToggleMouse,
    /// Toggle the full-screen **board** dashboard — `Ctrl+A b`. An overlay of the
    /// shared board (source-of-truth state); keystrokes don't reach the panes
    /// while it's up.
    ToggleBoard,
    /// Open the **command prompt** — `Ctrl+A :`. The host reads a line and opens a
    /// new pane running it, so any shell/program (`wsl`, `pwsh -NoLogo`, `claude`)
    /// can be launched mid-session, not just the command atrium was started with.
    OpenPrompt,
    /// Toggle the **overview** — `Ctrl+A o`. A mission-control panel: the agent
    /// tree colored by status (working/waiting/idle/exited) with a selection
    /// cursor, so you can watch a whole fleet and dive into any one agent. Scales
    /// past the `Ctrl+A <digit>` limit by selecting, not numbering.
    ToggleOverview,
    /// Toggle the **activity log** — `Ctrl+A a`. A time-ordered, scrollable merge
    /// of the bus, board changes, and each agent's latest action, so you can
    /// reconstruct what the whole fleet did, in order. (`l` is focus-right.)
    ToggleLog,
    /// **Ask** the focused pane what it is doing — `Ctrl+A ?`. The question
    /// goes to the pane's mod, which answers it from a fork of the pane's own
    /// context without interrupting its turn; the reply opens as an overlay.
    AskFocused,
    /// A left-button press at 1-based terminal cell (`col`, `row`) — only
    /// emitted while mouse mode is on. Used to focus the pane under the cursor.
    MouseClick {
        col: u16,
        row: u16,
    },
    /// A scroll-wheel notch at 1-based terminal cell (`col`, `row`) — only
    /// emitted while mouse mode is on. `up` is true for wheel-up. Routed to the
    /// pane under the cursor so you can scroll whichever tile you're hovering.
    MouseScroll {
        up: bool,
        col: u16,
        row: u16,
    },
    /// Pointer motion with the left button held, at 1-based (`col`, `row`) —
    /// only emitted while mouse mode is on. Extends a tile selection.
    MouseDrag {
        col: u16,
        row: u16,
    },
    /// Left-button release at 1-based (`col`, `row`) — only emitted while mouse
    /// mode is on. Ends a tile selection (and copies it).
    MouseRelease {
        col: u16,
        row: u16,
    },
    Quit,
    /// Detach the attached terminal and leave the session running —
    /// `Ctrl+A d`, in a session started `--attachable` (W5).
    Detach,
}

/// The scanner's arming state: idle, prefix seen (command pending), an arrow
/// escape mid-parse after a prefixed `ESC`, or an SGR-mouse escape mid-parse
/// (only reached while mouse mode is on).
#[derive(Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Idle,
    Armed,
    /// Prefix + `ESC` seen; expecting `[`.
    ArrowEsc,
    /// Prefix + `ESC [` seen; expecting the final letter `A`/`B`/`C`/`D`.
    ArrowCsi,
    /// Bare `ESC` seen with mouse mode on; expecting `[` to continue a possible
    /// SGR mouse sequence (anything else is forwarded verbatim).
    MouseEsc,
    /// Bare `ESC [` seen with mouse mode on; expecting `<` (SGR mouse) — else
    /// forward verbatim.
    MouseCsi,
    /// Inside an SGR mouse sequence (`ESC [ <` seen); accumulating
    /// `Cb;Cx;Cy` until the terminating `M` (press) or `m` (release).
    MouseParams,
}

#[derive(Debug, Default)]
pub struct PrefixScanner {
    state: State,
    /// Whether mouse mode is on. Only when on does a *bare* `ESC` begin SGR
    /// mouse detection; off, bare escapes forward immediately (0.1 behavior), so
    /// a lone ESC keypress is never delayed for a TUI in the pane.
    mouse: bool,
    /// Accumulates the `Cb;Cx;Cy` digits of an in-progress SGR mouse sequence.
    mouse_buf: Vec<u8>,
}

impl PrefixScanner {
    pub fn new() -> Self {
        Self::default()
    }

    /// True when a prefix has been seen and a command (or arrow) is pending.
    pub fn armed(&self) -> bool {
        self.state != State::Idle
    }

    /// Turn mouse-sequence interception on or off. Kept in sync with the host's
    /// actual mouse capture (`rawterm::Terminal::set_mouse`) so the scanner only
    /// intercepts `ESC [ <` sequences when the terminal is really sending them.
    pub fn set_mouse(&mut self, on: bool) {
        self.mouse = on;
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Action> {
        let mut actions = Vec::new();
        let mut run: Vec<u8> = Vec::new();
        let mut flush = |run: &mut Vec<u8>, actions: &mut Vec<Action>| {
            if !run.is_empty() {
                actions.push(Action::Forward(std::mem::take(run)));
            }
        };
        for &b in bytes {
            match self.state {
                State::ArrowEsc => {
                    // After `Ctrl+A ESC`, a `[` continues the arrow sequence;
                    // anything else aborts (swallowed — the prefix is spent).
                    self.state = if b == b'[' {
                        State::ArrowCsi
                    } else {
                        State::Idle
                    };
                    continue;
                }
                State::ArrowCsi => {
                    self.state = State::Idle;
                    if let Some(dir) = arrow_dir(b) {
                        flush(&mut run, &mut actions);
                        actions.push(Action::MoveFocus(dir));
                    }
                    continue;
                }
                State::Armed => {
                    self.state = State::Idle;
                    match b {
                        PREFIX => run.push(PREFIX), // literal Ctrl+A
                        0x1b => {
                            // Prefixed ESC: begin an arrow sequence.
                            self.state = State::ArrowEsc;
                        }
                        b'n' | b'N' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::NextPane);
                        }
                        b'p' | b'P' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::PrevPane);
                        }
                        b'c' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::NewPane);
                        }
                        b'!' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::NewShellPane);
                        }
                        b'x' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::KillPane);
                        }
                        b'q' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::Quit);
                        }
                        b'd' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::Detach);
                        }
                        b'"' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::SplitH);
                        }
                        b'%' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::SplitV);
                        }
                        b'z' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::Zoom);
                        }
                        b'm' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::ToggleMouse);
                        }
                        b'b' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::ToggleBoard);
                        }
                        b':' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::OpenPrompt);
                        }
                        b'o' | b'O' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::ToggleOverview);
                        }
                        b'a' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::ToggleLog);
                        }
                        b'?' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::AskFocused);
                        }
                        b'h' => push_move(Dir::Left, &mut run, &mut actions, &mut flush),
                        b'j' => push_move(Dir::Down, &mut run, &mut actions, &mut flush),
                        b'k' => push_move(Dir::Up, &mut run, &mut actions, &mut flush),
                        b'l' => push_move(Dir::Right, &mut run, &mut actions, &mut flush),
                        d @ b'1'..=b'9' => {
                            flush(&mut run, &mut actions);
                            actions.push(Action::SwitchTo((d - b'1') as usize));
                        }
                        _ => {} // unknown command: swallow prefix and byte
                    }
                }
                State::MouseEsc => {
                    // Bare `ESC` (mouse mode): only `[` continues toward an SGR
                    // mouse sequence; anything else is a normal escape — forward
                    // the `ESC` and re-handle this byte as an idle byte.
                    if b == b'[' {
                        self.state = State::MouseCsi;
                    } else {
                        run.push(0x1b);
                        self.state = State::Idle;
                        if b == PREFIX {
                            self.state = State::Armed;
                        } else {
                            run.push(b);
                        }
                    }
                    continue;
                }
                State::MouseCsi => {
                    // `ESC [` (mouse mode): `<` confirms SGR mouse; else forward
                    // `ESC [` and re-handle this byte.
                    if b == b'<' {
                        self.mouse_buf.clear();
                        self.state = State::MouseParams;
                    } else {
                        run.push(0x1b);
                        run.push(b'[');
                        self.state = State::Idle;
                        if b == PREFIX {
                            self.state = State::Armed;
                        } else {
                            run.push(b);
                        }
                    }
                    continue;
                }
                State::MouseParams => {
                    // Accumulate `Cb;Cx;Cy` until the terminator: `M` = press or
                    // motion, `m` = release. We act on left press / drag /
                    // release (click, tile selection) and the wheel.
                    if b == b'M' || b == b'm' {
                        if let Some((cb, col, row)) = parse_sgr_mouse(&self.mouse_buf) {
                            let action = if b == b'm' {
                                is_left_press(cb).then_some(Action::MouseRelease { col, row })
                            } else if is_left_press(cb) {
                                Some(Action::MouseClick { col, row })
                            } else if is_left_drag(cb) {
                                Some(Action::MouseDrag { col, row })
                            } else {
                                wheel_dir(cb).map(|up| Action::MouseScroll { up, col, row })
                            };
                            if let Some(a) = action {
                                flush(&mut run, &mut actions);
                                actions.push(a);
                            }
                        }
                        self.mouse_buf.clear();
                        self.state = State::Idle;
                    } else if self.mouse_buf.len() < 32 {
                        // Bound the buffer so a malformed stream can't grow it.
                        self.mouse_buf.push(b);
                    }
                    continue;
                }
                State::Idle => {
                    if b == PREFIX {
                        self.state = State::Armed;
                    } else if self.mouse && b == 0x1b {
                        self.state = State::MouseEsc;
                    } else {
                        run.push(b);
                    }
                }
            }
        }
        flush(&mut run, &mut actions);
        actions
    }
}

/// Parse an SGR mouse body `Cb;Cx;Cy` into `(button_flags, col, row)`. Columns
/// and rows are 1-based terminal cells. Returns `None` on a malformed body.
fn parse_sgr_mouse(buf: &[u8]) -> Option<(u32, u16, u16)> {
    let s = std::str::from_utf8(buf).ok()?;
    let mut parts = s.split(';');
    let cb: u32 = parts.next()?.parse().ok()?;
    let col: u16 = parts.next()?.parse().ok()?;
    let row: u16 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None; // extra fields → not a well-formed mouse report
    }
    Some((cb, col, row))
}

/// True when an SGR button code is a plain **left-button** event (button bits
/// `00`) that is neither pointer **motion** (bit 5, `0x20`) nor a **wheel**
/// event (bit 6, `0x40`) — i.e. a real left click, not a drag or scroll.
fn is_left_press(cb: u32) -> bool {
    cb & 0b0110_0011 == 0
}

/// True when an SGR button code is pointer **motion** (bit 5) with the **left**
/// button held (button bits `00`), not a wheel event — a left drag.
fn is_left_drag(cb: u32) -> bool {
    cb & 0b0100_0011 == 0 && cb & 0x20 != 0
}

/// If `cb` is a **wheel** event (bit 6, `0x40`, set) and not pointer motion
/// (bit 5, `0x20`, clear), return `Some(up)` — `up == true` for wheel-up
/// (button 64) and `false` for wheel-down (button 65). The low bit selects the
/// direction; modifier bits (2–4) are ignored. `None` for non-wheel events.
fn wheel_dir(cb: u32) -> Option<bool> {
    if cb & 0x40 != 0 && cb & 0x20 == 0 {
        Some(cb & 0x01 == 0)
    } else {
        None
    }
}

/// Emit a focus-move action, flushing any pending forward run first.
fn push_move(
    dir: Dir,
    run: &mut Vec<u8>,
    actions: &mut Vec<Action>,
    flush: &mut impl FnMut(&mut Vec<u8>, &mut Vec<Action>),
) {
    flush(run, actions);
    actions.push(Action::MoveFocus(dir));
}

/// Encode a complete synthesised left click as a single SGR mouse string:
/// press (`M`) immediately followed by release (`m`), both at the same
/// 1-based `(col, row)`. Writing this one string to the child PTY is
/// equivalent to the terminal reporting a full click; release-triggered
/// handlers (hyperlinks, buttons) fire because they receive the `m` event.
pub fn encode_sgr_click(col: usize, row: usize) -> String {
    format!("\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m")
}

/// Encode one scroll-wheel notch as an SGR mouse report at 1-based
/// `(col, row)`: button `64` is wheel up, `65` wheel down. Press only — a wheel
/// notch has no release.
pub fn encode_sgr_wheel(up: bool, col: usize, row: usize) -> String {
    let notch = if up { 64 } else { 65 };
    format!("\x1b[<{notch};{col};{row}M")
}

/// Map an arrow CSI final byte to a direction.
fn arrow_dir(b: u8) -> Option<Dir> {
    match b {
        b'A' => Some(Dir::Up),
        b'B' => Some(Dir::Down),
        b'C' => Some(Dir::Right),
        b'D' => Some(Dir::Left),
        _ => None,
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    fn scan(bytes: &[u8]) -> Vec<Action> {
        let mut s = PrefixScanner::new();
        s.set_mouse(true);
        s.feed(bytes)
    }

    #[test]
    fn wheel_up_and_down_parse_to_scroll() {
        // SGR: `ESC [ < 64 ; col ; row M` = wheel up; 65 = wheel down.
        assert_eq!(
            scan(b"\x1b[<64;12;7M"),
            vec![Action::MouseScroll {
                up: true,
                col: 12,
                row: 7
            }]
        );
        assert_eq!(
            scan(b"\x1b[<65;3;20M"),
            vec![Action::MouseScroll {
                up: false,
                col: 3,
                row: 20
            }]
        );
    }

    #[test]
    fn wheel_with_modifiers_still_scrolls() {
        // Ctrl+wheel-up: button 64 + 0x10 = 80; still a wheel-up.
        assert_eq!(
            scan(b"\x1b[<80;1;1M"),
            vec![Action::MouseScroll {
                up: true,
                col: 1,
                row: 1
            }]
        );
    }

    #[test]
    fn left_click_is_not_a_scroll() {
        assert_eq!(
            scan(b"\x1b[<0;5;5M"),
            vec![Action::MouseClick { col: 5, row: 5 }]
        );
    }

    #[test]
    fn scroll_only_when_mouse_mode_on() {
        // Mouse off: the sequence is forwarded verbatim, never a scroll.
        let mut s = PrefixScanner::new();
        let out = s.feed(b"\x1b[<64;12;7M");
        assert!(matches!(out.as_slice(), [Action::Forward(_)]));
    }

    #[test]
    fn prefix_bang_opens_a_shell_pane() {
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(&[PREFIX, b'!']), vec![Action::NewShellPane]);
    }

    #[test]
    fn prefix_b_toggles_the_board() {
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(&[PREFIX, b'b']), vec![Action::ToggleBoard]);
    }

    #[test]
    fn prefix_colon_opens_the_command_prompt() {
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(&[PREFIX, b':']), vec![Action::OpenPrompt]);
    }

    #[test]
    fn prefix_a_toggles_the_log() {
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(&[PREFIX, b'a']), vec![Action::ToggleLog]);
    }

    #[test]
    fn prefix_l_still_moves_focus_right() {
        // The log is on `a`; `l` remains vim-style focus-right (hjkl).
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(&[PREFIX, b'l']), vec![Action::MoveFocus(Dir::Right)]);
    }

    #[test]
    fn prefix_o_toggles_the_overview() {
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(&[PREFIX, b'o']), vec![Action::ToggleOverview]);
    }

    #[test]
    fn prefix_capital_n_p_o_act_like_lower_case() {
        // Caps Lock or a held Shift must not make switching go dead.
        for (key, want) in [
            (b'N', Action::NextPane),
            (b'P', Action::PrevPane),
            (b'O', Action::ToggleOverview),
        ] {
            let mut s = PrefixScanner::new();
            assert_eq!(s.feed(&[PREFIX, key]), vec![want]);
            // Without the prefix it is text for the pane.
            assert_eq!(s.feed(&[key]), vec![Action::Forward(vec![key])]);
        }
    }

    #[test]
    fn prefix_capitals_never_kill_quit_or_detach() {
        for key in [b'X', b'Q', b'D'] {
            let mut s = PrefixScanner::new();
            assert_eq!(s.feed(&[PREFIX, key]), vec![]);
        }
    }

    #[test]
    fn prefix_question_mark_asks_the_focused_pane() {
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(&[PREFIX, b'?']), vec![Action::AskFocused]);
        // A bare `?` is text for the pane.
        assert_eq!(s.feed(b"?"), vec![Action::Forward(b"?".to_vec())]);
    }

    #[test]
    fn encode_sgr_click_contains_press_and_release() {
        use super::encode_sgr_click;
        // The combined string must contain both the press (`M`) and release
        // (`m`) sequences at the specified coords — red-when-broken: removing
        // either half from encode_sgr_click fails this assertion.
        assert_eq!(
            encode_sgr_click(5, 3),
            "\x1b[<0;5;3M\x1b[<0;5;3m",
            "must be press then release"
        );
        assert_eq!(encode_sgr_click(1, 1), "\x1b[<0;1;1M\x1b[<0;1;1m");
        assert_eq!(encode_sgr_click(80, 24), "\x1b[<0;80;24M\x1b[<0;80;24m");
    }

    #[test]
    fn encode_sgr_wheel_round_trips_through_the_scanner() {
        use super::encode_sgr_wheel;
        assert_eq!(encode_sgr_wheel(true, 12, 7), "\x1b[<64;12;7M");
        assert_eq!(encode_sgr_wheel(false, 1, 1), "\x1b[<65;1;1M");
        // What atrium forwards is exactly what it parses as the same notch.
        let mut s = PrefixScanner::new();
        s.set_mouse(true);
        assert_eq!(
            s.feed(encode_sgr_wheel(false, 3, 4).as_bytes()),
            vec![Action::MouseScroll {
                up: false,
                col: 3,
                row: 4
            }]
        );
    }

    #[test]
    fn prefix_m_toggles_mouse() {
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(&[PREFIX, b'm']), vec![Action::ToggleMouse]);
    }

    #[test]
    fn mouse_toggle_changes_scanner_interception() {
        // Mouse off (default): SGR sequence is forwarded verbatim.
        let mut s = PrefixScanner::new();
        let out = s.feed(b"\x1b[<0;5;3M");
        assert!(
            matches!(out.as_slice(), [Action::Forward(_)]),
            "mouse off: forward"
        );
        // Enable — now intercepted as a click.
        s.set_mouse(true);
        let out = s.feed(b"\x1b[<0;5;3M");
        assert_eq!(out, vec![Action::MouseClick { col: 5, row: 3 }]);
        // Disable again — back to forwarding.
        s.set_mouse(false);
        let out = s.feed(b"\x1b[<0;5;3M");
        assert!(
            matches!(out.as_slice(), [Action::Forward(_)]),
            "mouse off again: forward"
        );
    }
}

/// The prefix scanner: commands, arrows and the mouse.
#[cfg(test)]
mod tests {
    use super::{Action, Dir, PrefixScanner};

    // --- prefix scanner ---------------------------------------------------------

    #[test]
    fn plain_bytes_pass_through_untouched() {
        let mut s = PrefixScanner::new();
        assert_eq!(
            s.feed(b"hello \x1b[A world"),
            vec![Action::Forward(b"hello \x1b[A world".to_vec())]
        );
    }

    #[test]
    fn prefix_commands_are_recognized() {
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(b"\x01n"), vec![Action::NextPane]);
        assert_eq!(s.feed(b"\x01p"), vec![Action::PrevPane]);
        assert_eq!(s.feed(b"\x01c"), vec![Action::NewPane]);
        assert_eq!(s.feed(b"\x01x"), vec![Action::KillPane]);
        assert_eq!(s.feed(b"\x01q"), vec![Action::Quit]);
        assert_eq!(s.feed(b"\x01d"), vec![Action::Detach]);
        assert_eq!(s.feed(b"\x013"), vec![Action::SwitchTo(2)]);
    }

    #[test]
    fn double_prefix_sends_literal_ctrl_a() {
        let mut s = PrefixScanner::new();
        assert_eq!(
            s.feed(b"a\x01\x01b"),
            vec![Action::Forward(b"a\x01b".to_vec())]
        );
    }

    #[test]
    fn prefix_survives_chunk_boundaries() {
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(b"ab\x01"), vec![Action::Forward(b"ab".to_vec())]);
        assert!(s.armed());
        assert_eq!(s.feed(b"n"), vec![Action::NextPane]);
        assert!(!s.armed());
    }

    #[test]
    fn unknown_command_swallows_prefix_and_byte() {
        // `.` is not a bound command, so the prefix and it are both swallowed.
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(b"a\x01.b"), vec![Action::Forward(b"ab".to_vec())]);
    }

    #[test]
    fn tiling_commands_are_recognized() {
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(b"\x01\""), vec![Action::SplitH]);
        assert_eq!(s.feed(b"\x01%"), vec![Action::SplitV]);
        assert_eq!(s.feed(b"\x01z"), vec![Action::Zoom]);
        assert_eq!(s.feed(b"\x01h"), vec![Action::MoveFocus(Dir::Left)]);
        assert_eq!(s.feed(b"\x01j"), vec![Action::MoveFocus(Dir::Down)]);
        assert_eq!(s.feed(b"\x01k"), vec![Action::MoveFocus(Dir::Up)]);
        assert_eq!(s.feed(b"\x01l"), vec![Action::MoveFocus(Dir::Right)]);
    }

    #[test]
    fn prefixed_arrow_keys_move_focus() {
        // Ctrl+A then ESC [ C  -> move focus right; the whole three-byte arrow
        // sequence is consumed as one command, and nothing leaks to the pane.
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(b"\x01\x1b[C"), vec![Action::MoveFocus(Dir::Right)]);
        assert_eq!(s.feed(b"\x01\x1b[A"), vec![Action::MoveFocus(Dir::Up)]);
        assert_eq!(s.feed(b"\x01\x1b[B"), vec![Action::MoveFocus(Dir::Down)]);
        assert_eq!(s.feed(b"\x01\x1b[D"), vec![Action::MoveFocus(Dir::Left)]);
    }

    #[test]
    fn prefixed_arrow_survives_chunk_boundaries() {
        // The arrow's bytes arrive one per read; the state machine holds across.
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(b"\x01"), vec![]);
        assert!(s.armed());
        assert_eq!(s.feed(b"\x1b"), vec![]);
        assert_eq!(s.feed(b"["), vec![]);
        assert_eq!(s.feed(b"C"), vec![Action::MoveFocus(Dir::Right)]);
        assert!(!s.armed());
    }

    #[test]
    fn bare_arrow_keys_still_forward_to_the_pane() {
        // Without a prefix, arrows are ordinary bytes for the child (0.1 behavior).
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(b"\x1b[C"), vec![Action::Forward(b"\x1b[C".to_vec())]);
    }

    #[test]
    fn commands_split_surrounding_forwards_in_order() {
        let mut s = PrefixScanner::new();
        assert_eq!(
            s.feed(b"ls\r\x01ncat\r"),
            vec![
                Action::Forward(b"ls\r".to_vec()),
                Action::NextPane,
                Action::Forward(b"cat\r".to_vec()),
            ]
        );
    }

    // --- mouse mode (Ctrl+A m + SGR click parsing) ------------------------------

    #[test]
    fn ctrl_a_m_toggles_mouse() {
        let mut s = PrefixScanner::new();
        assert_eq!(s.feed(b"\x01m"), vec![Action::ToggleMouse]);
    }

    #[test]
    fn mouse_off_forwards_sgr_sequences_untouched() {
        // Default (mouse off): a bare SGR-looking sequence is just forwarded to the
        // pane, and a lone ESC is never intercepted/delayed.
        let mut s = PrefixScanner::new();
        assert_eq!(
            s.feed(b"\x1b[<0;5;9M"),
            vec![Action::Forward(b"\x1b[<0;5;9M".to_vec())]
        );
    }

    #[test]
    fn mouse_on_left_press_becomes_a_click() {
        let mut s = PrefixScanner::new();
        s.set_mouse(true);
        assert_eq!(
            s.feed(b"\x1b[<0;12;7M"),
            vec![Action::MouseClick { col: 12, row: 7 }]
        );
    }

    #[test]
    fn mouse_on_release_and_wheel_and_drag_are_not_clicks() {
        let mut s = PrefixScanner::new();
        s.set_mouse(true);
        // A left release ends a tile selection; it is not a click.
        assert_eq!(
            s.feed(b"\x1b[<0;12;7m"),
            vec![Action::MouseRelease { col: 12, row: 7 }]
        );
        // Wheel-up is not a click — it scrolls the hovered tile (the scroll feature).
        assert_eq!(
            s.feed(b"\x1b[<64;1;1M"),
            vec![Action::MouseScroll {
                up: true,
                col: 1,
                row: 1
            }]
        );
        // A left drag extends a tile selection; it is not a click.
        assert_eq!(
            s.feed(b"\x1b[<32;1;1M"),
            vec![Action::MouseDrag { col: 1, row: 1 }]
        );
        // Other buttons' drags and releases are still ignored.
        assert_eq!(s.feed(b"\x1b[<34;1;1M"), vec![]); // right-button drag
        assert_eq!(s.feed(b"\x1b[<2;1;1m"), vec![]); // right-button release
    }

    #[test]
    fn mouse_on_still_forwards_a_real_arrow_key() {
        // With mouse on, a non-mouse escape (arrow key ESC [ C) still reaches the pane.
        let mut s = PrefixScanner::new();
        s.set_mouse(true);
        assert_eq!(s.feed(b"\x1b[C"), vec![Action::Forward(b"\x1b[C".to_vec())]);
    }

    #[test]
    fn mouse_click_survives_chunk_boundaries() {
        let mut s = PrefixScanner::new();
        s.set_mouse(true);
        assert_eq!(s.feed(b"\x1b[<0;3"), vec![]);
        assert_eq!(s.feed(b";4M"), vec![Action::MouseClick { col: 3, row: 4 }]);
    }
}
