//! Passthrough filter: terminate host-level mode negotiations at atrium.
//!
//! A pane's ConPTY asks *its host* to switch input to win32-input-mode by
//! emitting `ESC[?9001h`. atrium is that host — if the request tunnels
//! through to atrium's own terminal, *that* terminal flips atrium's stdin into
//! win32-encoded key sequences and every hotkey goes dark (this exact bug
//! shipped the first e2e run). The filter removes such host-level mode
//! sequences from the passthrough stream, chunk-split-safely; everything
//! else passes untouched.
//!
//! atrium also **owns the alternate screen** (tmux-style): it enters the alt
//! buffer at startup and restores it on exit. A hosted app (claude, vim) that
//! toggles the alt buffer itself — `ESC[?1049h/l`, or the older `?1047`/`?47`
//! — would fight atrium's own alt screen, so on exit atrium's `\x1b[?1049l` would
//! leave the hosted app's last frame on screen instead of the user's original
//! shell. We strip the pane's alt-screen enter/leave here so panes render into
//! atrium's buffer and never toggle the real terminal's; atrium alone owns it.
//!
//! Finally, atrium **owns the terminal window**. A pane's ConPTY announces its
//! size to *its host* by emitting an XTWINOPS resize, `ESC [ 8 ; H ; W t` (and a
//! full-screen app may move/resize/iconify the window with the rest of the
//! `ESC [ … t` family). atrium is that host — if such a sequence tunnels through to
//! the real terminal, the terminal window itself resizes to the pane's size
//! (measured: a 70-row Windows Terminal shrank to 67 the instant a pane started).
//! We strip the whole `ESC [ <params> t` window-manipulation family from the
//! passthrough; atrium already knows and sets each pane's size.
//!
//! The same goes for the **keyboard encoding**. An app may ask its terminal for
//! the Kitty keyboard protocol (`ESC [ > … u` and friends) or xterm's
//! modifyOtherKeys (`ESC [ > 4 ; … m`). A terminal that agrees sends Ctrl+A as
//! an escape sequence instead of byte `0x01`, for atrium's own hotkeys too, so
//! these stop here as win32-input-mode does (see [`keyboard`]).

/// The host-level mode sequences we terminate at atrium. Every entry shares the
/// `ESC [ ? … (h|l)` shape but the numeric parameter — and thus the length —
/// varies, so the matcher is length-agnostic (see [`Passthrough::feed`]).
const STRIP: &[&[u8]] = &[
    // win32-input-mode enable / disable (the original hotkey-eating bug).
    b"\x1b[?9001h",
    b"\x1b[?9001l",
    // Mouse tracking — atrium owns the real terminal's mouse state. A hosted app
    // (claude does this) that turns reporting on would otherwise flip the outer
    // terminal into it, and the user loses native text selection: click-drag
    // becomes a mouse report to the app instead of a selection. atrium keeps mouse
    // capture OFF by default precisely so selection works, and `Ctrl+A m` is the
    // documented way to turn it on — at which point atrium enables it on the real
    // terminal itself and routes events to the pane. The pane's own request is
    // still observed (the emulator is fed the unfiltered stream, so
    // `Pane::mouse_wanted` still tracks it); it just no longer reaches the user's
    // terminal. Both the X10/normal/button/any-event modes and the extended
    // coordinate encodings are terminated, enable and disable alike, so a pane
    // can never leave the terminal in a state atrium did not set.
    b"\x1b[?1000h",
    b"\x1b[?1000l",
    b"\x1b[?1002h",
    b"\x1b[?1002l",
    b"\x1b[?1003h",
    b"\x1b[?1003l",
    b"\x1b[?1005h",
    b"\x1b[?1005l",
    b"\x1b[?1006h",
    b"\x1b[?1006l",
    b"\x1b[?1015h",
    b"\x1b[?1015l",
    b"\x1b[?1016h",
    b"\x1b[?1016l",
    // Alternate screen buffer enter / leave — atrium owns the alt screen.
    b"\x1b[?1049h",
    b"\x1b[?1049l",
    b"\x1b[?1047h",
    b"\x1b[?1047l",
    b"\x1b[?47h",
    b"\x1b[?47l",
];

/// The longest sequence in [`STRIP`] — the most bytes we may need to hold at a
/// chunk boundary before a candidate can be resolved.
const MAX_LEN: usize = 8; // "\x1b[?1049h" / "\x1b[?9001h"

/// How a `rest` slice (starting at an ESC) relates to the XTWINOPS
/// A pane's own title escape, `ESC ] 0|1|2 ; … BEL|ST`. In passthrough the
/// child's bytes reach the host terminal, so a child's title (claude's tab
/// title, ConPTY re-emitting it as `OSC 0`) would fight the one atrium sets
/// (`attention`). Only `Ps` 0, 1 and 2 are title ops; `OSC 52` (clipboard),
/// `OSC 8` (links) and the rest pass. An unterminated title under 512 bytes
/// is held for the next chunk; anything longer is passed, not buffered.
enum Osc {
    Strip(usize),
    Hold,
    No,
}

/// Longest title escape held across a chunk boundary.
const OSC_HOLD_MAX: usize = 512;

fn osc(rest: &[u8]) -> Osc {
    if rest.get(1) != Some(&b']') {
        return Osc::No;
    }
    // `Ps`: digits up to `;`. `10` is not `1`: the whole number decides.
    let mut j = 2;
    let mut ps: u32 = 0;
    let mut digits = 0;
    while let Some(&b) = rest.get(j) {
        if b.is_ascii_digit() {
            ps = ps.saturating_mul(10).saturating_add((b - b'0') as u32);
            digits += 1;
            j += 1;
            if digits > 4 {
                return Osc::No;
            }
        } else {
            break;
        }
    }
    match rest.get(j) {
        None => return Osc::Hold,
        Some(&b';') => {}
        Some(_) => return Osc::No,
    }
    if digits == 0 || ps > 2 {
        return Osc::No;
    }
    // The payload ends at BEL or ST (`ESC \`).
    let mut k = j + 1;
    while k < rest.len() {
        match rest[k] {
            0x07 => return Osc::Strip(k + 1),
            0x1B if rest.get(k + 1) == Some(&b'\\') => return Osc::Strip(k + 2),
            0x1B if k + 1 == rest.len() => break,
            _ => {}
        }
        k += 1;
    }
    if rest.len() < OSC_HOLD_MAX {
        Osc::Hold
    } else {
        Osc::No
    }
}

/// window-manipulation family, `ESC [ <digits/semicolons> t`.
enum Xt {
    /// A complete `ESC [ … t` of this many bytes — strip it.
    Strip(usize),
    /// A prefix that could still grow into one — hold for the next chunk.
    Hold,
    /// Not a window-manipulation sequence — leave it to the rest of the filter.
    No,
}

/// Longest XTWINOPS parameter run we'll hold before giving up (real ones are
/// short, e.g. `8;68;280`); bounds the hold so a long unrelated CSI can't stall.
const XT_MAX_PARAMS: usize = 24;

/// Classify `rest` (guaranteed to start with `ESC`) against the `ESC [ … t`
/// window-op family. Only digits and `;` are allowed between `[` and the final
/// `t`; any other final byte (an SGR `m`, a cursor `H`, the alt-screen `?…h`) is
/// [`Xt::No`] so the normal filter handles it.
fn xtwinops(rest: &[u8]) -> Xt {
    match rest.get(1) {
        None => return Xt::Hold,  // lone ESC: could become `ESC [ … t`
        Some(&b'[') => {}         // a CSI — inspect the params
        Some(_) => return Xt::No, // ESC-something-else
    }
    let mut j = 2;
    while let Some(&b) = rest.get(j) {
        match b {
            b'0'..=b'9' | b';' => {
                j += 1;
                if j - 2 > XT_MAX_PARAMS {
                    return Xt::No; // implausibly long — not XTWINOPS
                }
            }
            b't' => return Xt::Strip(j + 1),
            _ => return Xt::No, // some other CSI final byte
        }
    }
    Xt::Hold // ran out of bytes mid-params; may still end in `t`
}

/// How a `rest` slice relates to the keyboard-encoding requests.
enum Kbd {
    /// A complete request of this many bytes: strip it.
    Strip(usize),
    /// A prefix that could still grow into one: hold for the next chunk.
    Hold,
    /// Not a keyboard request.
    No,
}

/// Longest parameter run of a keyboard request (real ones are a few bytes, e.g.
/// `4;2`); bounds the hold, like [`XT_MAX_PARAMS`].
const KBD_MAX_PARAMS: usize = 24;

/// Classify `rest` (guaranteed to start with `ESC`) against the requests that
/// change how the terminal encodes keys:
///
/// - Kitty keyboard protocol: `ESC [ > … u` push, `ESC [ < … u` pop,
///   `ESC [ = … u` set, and the `ESC [ ? u` query. The query goes too: the real
///   terminal would answer that it supports the protocol, which is not true of
///   a pane. Unanswered, an app takes the protocol as unsupported.
/// - xterm's modifyOtherKeys and its siblings: `ESC [ > … m`.
///
/// The private marker is what tells these from restore-cursor (`ESC [ u`) and
/// colours (`ESC [ … m`), which have none.
fn keyboard(rest: &[u8]) -> Kbd {
    match rest.get(1) {
        None => return Kbd::Hold,
        Some(&b'[') => {}
        Some(_) => return Kbd::No,
    }
    let marker = match rest.get(2) {
        None => return Kbd::Hold,
        Some(&m @ (b'<' | b'=' | b'>' | b'?')) => m,
        Some(_) => return Kbd::No,
    };
    for (n, &b) in rest[3..].iter().enumerate() {
        match b {
            b'0'..=b'9' | b';' | b':' if n < KBD_MAX_PARAMS => {}
            b'u' => return Kbd::Strip(3 + n + 1),
            b'm' if marker == b'>' => return Kbd::Strip(3 + n + 1),
            _ => return Kbd::No,
        }
    }
    Kbd::Hold
}

/// Stateful stream filter; keep one per pane.
#[derive(Debug, Default)]
pub struct Passthrough {
    pending: Vec<u8>,
}

impl Passthrough {
    pub fn new() -> Self {
        Self::default()
    }

    /// Filter the next chunk; returns the bytes to forward. A partial
    /// candidate sequence at the chunk end is held until resolved.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<u8> {
        self.pending.extend_from_slice(chunk);
        let buf = std::mem::take(&mut self.pending);
        let mut out = Vec::with_capacity(buf.len());
        let mut i = 0;
        while i < buf.len() {
            let Some(esc_off) = buf[i..].iter().position(|&b| b == 0x1B) else {
                out.extend_from_slice(&buf[i..]);
                return out;
            };
            out.extend_from_slice(&buf[i..i + esc_off]);
            i += esc_off;
            let rest = &buf[i..];
            // Window-manipulation ops (`ESC [ … t`) are stripped so a pane can
            // never resize/move the real terminal window. Disjoint from `STRIP`
            // (those are `ESC [ ? …`), so check it first.
            match xtwinops(rest) {
                Xt::Strip(n) => {
                    i += n;
                    continue;
                }
                Xt::Hold => {
                    self.pending = rest.to_vec();
                    return out;
                }
                Xt::No => {}
            }
            // Keyboard-encoding requests: a pane must not change how the real
            // terminal sends keys, or the prefix key stops being `0x01`.
            match keyboard(rest) {
                Kbd::Strip(n) => {
                    i += n;
                    continue;
                }
                Kbd::Hold => {
                    self.pending = rest.to_vec();
                    return out;
                }
                Kbd::No => {}
            }
            // A pane's own title (`ESC ] 0/1/2 ; … BEL`) is stripped so the host
            // shows the title atrium sets, never a child's.
            match osc(rest) {
                Osc::Strip(n) => {
                    i += n;
                    continue;
                }
                Osc::Hold => {
                    self.pending = rest.to_vec();
                    return out;
                }
                Osc::No => {}
            }
            // If `rest` is a strict prefix of any strip sequence (and could
            // still grow into it once more bytes arrive), hold it for the next
            // chunk. Only ever holds < MAX_LEN bytes.
            if rest.len() < MAX_LEN
                && STRIP
                    .iter()
                    .any(|seq| seq.len() > rest.len() && seq.starts_with(rest))
            {
                self.pending = rest.to_vec();
                return out;
            }
            // A full match strips the whole sequence; longest match wins so a
            // shorter prefix never eats part of a longer one.
            if let Some(seq) = STRIP
                .iter()
                .filter(|seq| rest.starts_with(seq))
                .max_by_key(|seq| seq.len())
            {
                i += seq.len();
                continue;
            }
            // A different escape: emit the ESC and move on.
            out.push(0x1B);
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_all(seq: &[&[u8]]) -> Vec<u8> {
        let mut f = Passthrough::new();
        let mut out = Vec::new();
        for chunk in seq {
            out.extend(f.feed(chunk));
        }
        out
    }

    #[test]
    fn strips_the_conpty_window_resize() {
        // The exact sequence a pane's ConPTY emits at startup: hide cursor,
        // resize the window to 68x280, home. Only the resize is removed.
        let input = b"\x1b[?25l\x1b[8;68;280t\x1b[HMicrosoft Windows";
        assert_eq!(
            feed_all(&[input]),
            b"\x1b[?25l\x1b[HMicrosoft Windows".to_vec()
        );
    }

    #[test]
    fn strips_the_whole_winop_family() {
        // move (3), pixel-resize (4), maximize (9;1), iconify (2) — all gone.
        let input = b"a\x1b[3;10;20tb\x1b[4;600;800tc\x1b[9;1td\x1b[2te";
        assert_eq!(feed_all(&[input]), b"abcde".to_vec());
    }

    #[test]
    fn resize_split_across_chunks_is_still_stripped() {
        assert_eq!(feed_all(&[b"X\x1b[8;", b"68;2", b"80tY"]), b"XY".to_vec());
    }

    #[test]
    fn leaves_ordinary_csi_untouched() {
        // SGR, cursor moves, erase, and a device query all end in non-`t` finals.
        let input = b"\x1b[0m\x1b[1;44H\x1b[2K\x1b[38;2;70;235;255mhi\x1b[H";
        assert_eq!(feed_all(&[input]), input.to_vec());
    }

    #[test]
    fn mouse_tracking_requests_are_terminated_at_atrium() {
        // A hosted agent that turns on mouse reporting must not flip the *real*
        // terminal into it: that is what stops the user selecting text with the
        // mouse, which atrium documents as working by default. `sh` never asks, so
        // the symptom appeared only once an agent pane was open.
        let modes: &[&[u8]] = &[
            b"\x1b[?1000h",
            b"\x1b[?1002h",
            b"\x1b[?1003h",
            b"\x1b[?1005h",
            b"\x1b[?1006h",
            b"\x1b[?1015h",
            b"\x1b[?1016h",
        ];
        for m in modes {
            let mut chunk = b"a".to_vec();
            chunk.extend_from_slice(m);
            chunk.extend_from_slice(b"b");
            assert_eq!(
                feed_all(&[&chunk]),
                b"ab".to_vec(),
                "not stripped: {:?}",
                String::from_utf8_lossy(m)
            );
        }
        // The matching disables too, so a pane cannot leave the real terminal in
        // a state atrium did not put it in.
        assert_eq!(feed_all(&[b"a\x1b[?1006lb"]), b"ab".to_vec());
        // Chunk-split safe, like every other stripped mode.
        assert_eq!(feed_all(&[b"a\x1b[?10", b"00hb"]), b"ab".to_vec());
    }

    #[test]
    fn keyboard_protocol_requests_are_terminated_at_atrium() {
        // Captured from Claude Code 2.1.325 in a ConPTY with `WT_SESSION` set:
        // pop, push (flags 5), modifyOtherKeys 2, then the support query. Any
        // one that reaches the real terminal turns Ctrl+A into an escape
        // sequence (`ESC[97;5u`), which the prefix scanner never sees.
        assert_eq!(
            feed_all(&[b"a\x1b[<u\x1b[>5u\x1b[>4;2mb\x1b[?uc"]),
            b"abc".to_vec()
        );
        for seq in [
            &b"\x1b[>1u"[..],
            b"\x1b[>u",
            b"\x1b[<1u",
            b"\x1b[=5;1u",
            b"\x1b[=0u",
            b"\x1b[>4m",
            b"\x1b[>4;0m",
            b"\x1b[>4;1m",
            b"\x1b[>m",
        ] {
            let input = [b"a", seq, b"b"].concat();
            assert_eq!(feed_all(&[&input]), b"ab".to_vec(), "{seq:?}");
        }
    }

    #[test]
    fn keyboard_protocol_requests_are_stripped_at_every_split() {
        let input = b"pre\x1b[<u\x1b[>5u\x1b[>4;2mmid\x1b[=5;1u\x1b[?upost";
        for cut in 0..=input.len() {
            assert_eq!(
                feed_all(&[&input[..cut], &input[cut..]]),
                b"premidpost".to_vec(),
                "cut at {cut}"
            );
        }
        let bytes: Vec<&[u8]> = input.chunks(1).collect();
        assert_eq!(feed_all(&bytes), b"premidpost".to_vec(), "byte by byte");
    }

    #[test]
    fn keyboard_lookalikes_pass_untouched() {
        // Restore cursor, colours (`:` subparameters too), the version and
        // device queries, a mode query, a cursor-style CSI with an
        // intermediate, and an over-long run that is no keyboard request.
        let input = b"\x1b[s\x1b[u\x1b[m\x1b[4m\x1b[4;2m\x1b[38;2;1;2;3m\x1b[4:3m\x1b[>0q\x1b[>c\x1b[?2026$p\x1b[?2026h\x1b[?25l\x1b[2 q\x1b[>11111111111111111111111111111111u";
        assert_eq!(feed_all(&[input]), input.to_vec());
        let bytes: Vec<&[u8]> = input.chunks(1).collect();
        assert_eq!(feed_all(&bytes), input.to_vec(), "byte by byte");
    }

    #[test]
    fn still_strips_alt_screen_and_win32_input() {
        assert_eq!(
            feed_all(&[b"\x1b[?1049h\x1b[?9001hkeep\x1b[?1049l"]),
            b"keep".to_vec()
        );
    }

    #[test]
    fn a_panes_title_change_is_stripped() {
        for seq in [
            &b"\x1b]0;claude\x07"[..],
            b"\x1b]1;icon\x07",
            b"\x1b]2;title\x07",
            b"\x1b]2;title\x1b\\",
        ] {
            let mut f = Passthrough::new();
            let mut input = b"a".to_vec();
            input.extend_from_slice(seq);
            input.extend_from_slice(b"b");
            assert_eq!(f.feed(&input), b"ab", "{seq:?}");
        }
    }

    #[test]
    fn osc_52_and_osc_8_pass_through() {
        let mut f = Passthrough::new();
        let clip = b"\x1b]52;c;aGk=\x07";
        assert_eq!(f.feed(clip), clip.to_vec());
        let link = b"\x1b]8;;https://x\x07text\x1b]8;;\x07";
        assert_eq!(f.feed(link), link.to_vec());
    }

    #[test]
    fn title_split_across_chunks_is_still_stripped() {
        let mut f = Passthrough::new();
        let mut out = f.feed(b"x\x1b]2;half");
        assert_eq!(out, b"x");
        out = f.feed(b" title\x07y");
        assert_eq!(out, b"y");
    }

    #[test]
    fn osc_10_is_not_osc_1() {
        let mut f = Passthrough::new();
        let fg = b"\x1b]10;?\x07";
        assert_eq!(f.feed(fg), fg.to_vec());
    }

    // --- passthrough filter -----------------------------------------------------

    #[test]
    fn filter_strips_win32_input_mode_requests() {
        let mut f = Passthrough::new();
        assert_eq!(f.feed(b"a\x1b[?9001hb\x1b[?9001lc"), b"abc".to_vec());
    }

    #[test]
    fn filter_passes_other_escapes_untouched() {
        let mut f = Passthrough::new();
        let input = b"\x1b[31mred\x1b[?25l\x1b[?9001x\x1b[2J";
        assert_eq!(f.feed(input), input.to_vec());
    }

    #[test]
    fn filter_survives_splits_at_every_boundary() {
        let input = b"pre\x1b[?9001hmid\x1b[?9001lpost\x1b[?900";
        for cut in 0..=input.len() {
            let mut f = Passthrough::new();
            let mut out = f.feed(&input[..cut]);
            out.extend(f.feed(&input[cut..]));
            // trailing partial candidate is held, everything else is clean
            assert_eq!(out, b"premidpost".to_vec(), "cut at {cut}");
        }
    }

    #[test]
    fn filter_strips_alt_screen_toggles() {
        // atrium owns the alt screen: a pane's alt-buffer enter/leave — the modern
        // ?1049 and the legacy ?1047 / ?47 — must never reach the real terminal.
        let mut f = Passthrough::new();
        assert_eq!(
            f.feed(b"a\x1b[?1049hb\x1b[?1049lc\x1b[?1047hd\x1b[?1047le\x1b[?47hf\x1b[?47lg"),
            b"abcdefg".to_vec()
        );
    }

    #[test]
    fn filter_strips_alt_screen_across_every_split() {
        // Each alt-screen sequence must survive a cut at any byte boundary; the
        // shorter ?47 has to co-exist with the longer ?1047/?1049 in the matcher.
        let input = b"pre\x1b[?1049hmid\x1b[?47lpost\x1b[?1047hend\x1b[?104";
        for cut in 0..=input.len() {
            let mut f = Passthrough::new();
            let mut out = f.feed(&input[..cut]);
            out.extend(f.feed(&input[cut..]));
            // The trailing "\x1b[?104" is an unresolved prefix, held back.
            assert_eq!(out, b"premidpostend".to_vec(), "cut at {cut}");
        }
    }

    #[test]
    fn filter_does_not_eat_a_prefix_that_resolves_to_a_non_strip_sequence() {
        // "\x1b[?104" is a prefix of "\x1b[?1049h" but "\x1b[?104x" is not any
        // strip sequence — it must pass through intact once resolved, even across
        // a split at the ambiguous boundary.
        let input = b"\x1b[?104x";
        for cut in 0..=input.len() {
            let mut f = Passthrough::new();
            let mut out = f.feed(&input[..cut]);
            out.extend(f.feed(&input[cut..]));
            assert_eq!(out, input.to_vec(), "cut at {cut}");
        }
    }
}
