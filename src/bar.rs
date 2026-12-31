//! The status bar: one themed line at the bottom of the real terminal, drawn
//! around the passthrough stream (cursor saved/restored), naming every pane and
//! flagging activity. A dark slate with a cyan `atrium` signature chip and entries
//! colored by pane state in the shared [`crate::theme`] language (the same colors
//! the tile borders use). Pure string building — testable without a terminal.

use crate::identity;
use ansi::{Color, Style};

/// What a window's bar entry flags, beyond whether it is the active window.
///
/// One value, so the illegal combinations the old three bools allowed
/// (`exited && waiting`, `exited && activity`) cannot be built, and the
/// precedence between them lives in [`Attention::from_facts`] rather than being
/// re-derived by every reader (r10 audit B9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attention {
    /// Every pane's child has exited — a dead window (`!`).
    Exited,
    /// A bound agent is waiting on the human (`WaitingApproval`). Rung 3 of the
    /// attention ladder (§4.2): drives the `?` marker and the fleet
    /// `| N waiting` note. Status only — never any transcript text.
    Waiting,
    /// Output arrived while the window was in the background (`+`).
    Activity,
    /// Nothing to flag (`-`).
    Idle,
}

impl Attention {
    /// Fold a window's independent facts into its one flag. Precedence (§4.2): a
    /// dead child, then an agent waiting on you, then background activity.
    pub fn from_facts(exited: bool, waiting: bool, activity: bool) -> Attention {
        if exited {
            Attention::Exited
        } else if waiting {
            Attention::Waiting
        } else if activity {
            Attention::Activity
        } else {
            Attention::Idle
        }
    }
}

#[derive(Debug, Clone)]
pub struct PaneInfo {
    pub title: String,
    /// This is the window you are looking at (`*` unless something outranks it).
    pub active: bool,
    /// What the entry flags; see [`Attention`].
    pub attention: Attention,
    /// The credential identity **name** the window's agent runs under, if any —
    /// the name the user typed (`work`, `wif:prod`), never the secret. Shown as
    /// a `·<name>` tag next to the window entry (name-only, a11y text always
    /// present; see `identity::IDENTITY_PALETTE` for the tunable color).
    pub identity: Option<String>,
    /// The window's agent **role/persona** (`lead`, `gemini`) when it has one —
    /// a fleet agent's name or a ctl `--role`. Rendered as a `:<role>` suffix on
    /// the entry (`1:claude:lead`) so a decision's `from=lead` maps to a window
    /// number at a glance. `None` (manual panes, shells) ⇒ just `N:title`.
    pub role: Option<String>,
    /// The pane's own title, as its program set it (`OSC 0`/`2`), already
    /// scrubbed and cut by `attention::pane_badge`. Rendered as ` [title]`
    /// after the name, before the marker: `1:claude:lead [fix tests]*`.
    pub badge: Option<String>,
    /// The flag on the pane's mod, from the broker's own state
    /// (`modstate::NOTE_*`): `mod off`, `mod backed out`. Its own segment in
    /// its own colour, after the entry: nothing a pane can write (its title
    /// is the `badge`, in brackets) can be taken for it.
    pub mod_note: Option<&'static str>,
}

/// The color role of a bar segment. Text is identical to [`bar_text`]; only the
/// SGR differs, and escapes never count toward `cols`.
#[derive(Clone)]
enum Role {
    /// The `atrium` wordmark — the cyan signature chip.
    Brand,
    /// A window entry, colored by the pane's state.
    Entry(State),
    /// The `| N waiting` fleet note (amber) or a flash note.
    Note(bool),
    /// The keys hint (dim).
    Keys,
    /// An identity `·name` tag in its per-identity color.
    Identity(String),
    /// The flag on a pane's mod, from the broker's state (amber, like a note).
    ModFlag,
}

/// A window entry's state → its color, sharing the tile-border language.
#[derive(Clone, Copy)]
enum State {
    Active,
    Waiting,
    Exited,
    Activity,
    Idle,
}

/// One visible run of bar text plus its color role. Splitting into roled
/// segments lets the painter color each without bleeding. Segment *text* never
/// contains escapes, so column accounting stays exact.
struct Segment {
    text: String,
    role: Role,
}

/// Build the bar as an ordered list of roled segments.
fn bar_segments(panes: &[PaneInfo], note: &str) -> Vec<Segment> {
    let seg = |text: String, role: Role| Segment { text, role };
    let mut segs = vec![seg(String::from(" atrium "), Role::Brand)];
    for (i, p) in panes.iter().enumerate() {
        // Marker priority (§4.2): a dead child, then a waiting agent (it needs
        // you), then active, then background activity, then idle. `?` slots in
        // between `!` and `*` so an unfocused window whose agent is blocked
        // outranks mere activity but never masks an exit. The entry's *color*
        // tracks the same state, so the bar reads at a glance.
        let (mark, state) = match (p.attention, p.active) {
            (Attention::Exited, _) => ("!", State::Exited),
            (Attention::Waiting, _) => ("?", State::Waiting),
            (_, true) => ("*", State::Active),
            (Attention::Activity, false) => ("+", State::Activity),
            (Attention::Idle, false) => ("-", State::Idle),
        };
        // Append the persona/role as `:role` when it adds information (a fleet
        // agent or ctl `--role`), so the entry reads `1:claude:lead`. Skip it when
        // absent or identical to the title, keeping plain panes as `1:cmd`.
        let name = match &p.role {
            Some(r) if !r.is_empty() && *r != p.title => format!("{}:{}", p.title, r),
            _ => p.title.clone(),
        };
        // The program's own title, when it set one, in brackets after the name.
        let own = match &p.badge {
            // Braces are the mod flag's own (below): a title cannot hold them.
            Some(b) => format!(" [{}]", b.replace(['{', '}'], "")),
            None => String::new(),
        };
        segs.push(seg(
            format!("| {}:{}{}{} ", i + 1, name, own, mark),
            Role::Entry(state),
        ));
        // The flag on the pane's mod: atrium's own words in their own segment,
        // never joined to the title the pane's program chose.
        if let Some(note) = p.mod_note {
            segs.push(seg(format!("{{{note}}} "), Role::ModFlag));
        }
        // The identity name-tag rides next to the window entry — the name only,
        // never the secret. Its own segment so the painter can color it; the
        // `·<name>` text is the load-bearing channel and is always present.
        if let Some(name) = &p.identity {
            // The trailing space belongs to the entry, not the colored tag, so
            // the color stops at the name. Fix up the entry's trailing space by
            // moving it after the tag.
            if let Some(last) = segs.last_mut() {
                if last.text.ends_with(' ') {
                    last.text.pop();
                }
            }
            segs.push(seg(format!("·{name}"), Role::Identity(name.clone())));
            segs.push(seg(String::from(" "), Role::Entry(state)));
        }
    }
    // Fleet note: when any *non-active* window has a waiting agent, count them
    // so a blocked agent in a backgrounded window surfaces even off-screen.
    let waiting = panes
        .iter()
        .filter(|p| p.attention == Attention::Waiting && !p.active)
        .count();
    if waiting > 0 {
        segs.push(seg(format!("| {waiting} waiting "), Role::Note(true)));
    }
    if note.is_empty() {
        segs.push(seg(
            String::from("| ^A c:win !:shell ::run b:board o:overview a:log \":% split hjkl:focus z:zoom x:kill q:quit"),
            Role::Keys,
        ));
    } else {
        segs.push(seg(format!("| {note}"), Role::Note(false)));
    }
    segs
}

/// The visible bar text (no escapes), truncated/padded to `cols`. A
/// non-empty `note` (e.g. a spawn error) replaces the keys help so
/// failures are visible instead of silent. This is the plain-text authority:
/// [`bar_paint`] colors the identity tags but paints exactly this text.
pub fn bar_text(panes: &[PaneInfo], cols: usize, note: &str) -> String {
    let s: String = bar_segments(panes, note)
        .into_iter()
        .map(|seg| seg.text)
        .collect();
    let mut out: String = s.chars().take(cols).collect();
    while out.chars().count() < cols {
        out.push(' ');
    }
    out
}

/// The [`Style`] for a segment's color role — the themed statusline palette.
/// Every style sets the bar background explicitly (so it fills the whole line
/// with no reverse-video gaps), with a per-role foreground; the `atrium` brand is a
/// filled cyan chip, and identity tags keep their per-identity color.
fn role_style(role: &Role) -> Style {
    use crate::theme;
    let on_bar = |fg: Color, bold: bool| Style {
        fg,
        bg: theme::BAR_BG,
        bold,
        ..Style::default()
    };
    match role {
        Role::Brand => Style {
            fg: theme::BRAND_FG,
            bg: theme::BRAND_BG,
            bold: true,
            ..Style::default()
        },
        Role::Entry(State::Active) => on_bar(theme::FOCUSED, true),
        Role::Entry(State::Waiting) => on_bar(theme::WAITING, true),
        Role::Entry(State::Exited) => on_bar(theme::EXITED, false),
        Role::Entry(State::Activity) => on_bar(theme::ACTIVITY, false),
        Role::Entry(State::Idle) => on_bar(theme::IDLE, false),
        Role::Note(true) => on_bar(theme::WAITING, true),
        Role::Note(false) => on_bar(theme::EXITED, false),
        Role::Keys => on_bar(theme::KEYS, false),
        Role::Identity(name) => on_bar(Color::Indexed(identity::palette_index(name)), false),
        Role::ModFlag => on_bar(theme::WAITING, false),
    }
}

/// The escape sequence that paints the themed bar on `row` (1-based): jump to the
/// bar row, then each segment in its role color over the bar's dark background,
/// padded to `cols`, then reset. It leaves the cursor at the end of the bar — the
/// caller repositions the cursor to the pane's tracked position afterward. It
/// deliberately does **not** DECSC/DECRC (`ESC 7`/`ESC 8`) around the paint: that
/// register is shared with the hosted app (claude saves its cursor there for its
/// own popups), and clobbering it left redraw fragments in passthrough. The
/// visible text is exactly [`bar_text`]'s (same truncation/padding); only color
/// escapes differ, and escapes never count toward the `cols` budget.
pub fn bar_paint(panes: &[PaneInfo], row: u16, cols: usize, note: &str) -> String {
    bar_paint_spend(None, panes, row, cols, note)
}

/// [`bar_paint`], with what was spent right after the brand when a budget is
/// set, amber from 80% of a limit on.
pub fn bar_paint_spend(
    spend: Option<&(String, bool)>,
    panes: &[PaneInfo],
    row: u16,
    cols: usize,
    note: &str,
) -> String {
    let mut segs = bar_segments(panes, note);
    if let Some((text, near)) = spend {
        let role = if *near { Role::Note(true) } else { Role::Keys };
        let text = format!("| {text} ");
        segs.insert(1, Segment { text, role });
    }
    let base = Style {
        fg: crate::theme::BAR_FG,
        bg: crate::theme::BAR_BG,
        ..Style::default()
    };
    let base_sgr = base.sgr();
    let mut body = String::new();
    let mut used = 0usize; // visible columns emitted so far
    for seg in segs {
        if used >= cols {
            break;
        }
        // Truncate this segment to the remaining column budget.
        let remaining = cols - used;
        let text: String = seg.text.chars().take(remaining).collect();
        let n = text.chars().count();
        if n == 0 {
            continue;
        }
        // Absolute SGR per segment (each is a full reset+set), so a color can
        // never bleed into the next; the base style is re-applied for padding.
        body.push_str(&role_style(&seg.role).sgr());
        body.push_str(&text);
        used += n;
    }
    // Pad the rest of the line in the base style so the bar fills cols evenly.
    body.push_str(&base_sgr);
    for _ in used..cols {
        body.push(' ');
    }
    format!("\x1b[{row};1H{base_sgr}{body}\x1b[0m")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strip ANSI escapes (`ESC7`/`ESC8` and CSI `ESC[…X`) to recover the visible
    /// glyphs — the a11y/column-accounting authority the painter must preserve.
    fn strip(s: &str) -> String {
        let mut out = String::new();
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            if c != '\x1b' {
                out.push(c);
                continue;
            }
            match it.peek() {
                Some('[') => {
                    it.next();
                    for c2 in it.by_ref() {
                        if c2.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
                Some(_) => {
                    it.next();
                }
                None => {}
            }
        }
        out
    }

    fn pane(title: &str, active: bool, activity: bool) -> PaneInfo {
        PaneInfo {
            title: title.into(),
            active,
            attention: Attention::from_facts(false, false, activity),
            identity: None,
            role: None,
            badge: None,
            mod_note: None,
        }
    }

    #[test]
    fn attention_precedence_is_exit_then_waiting_then_activity() {
        use Attention::*;
        assert_eq!(Attention::from_facts(true, true, true), Exited);
        assert_eq!(Attention::from_facts(false, true, true), Waiting);
        assert_eq!(Attention::from_facts(false, false, true), Activity);
        assert_eq!(Attention::from_facts(false, false, false), Idle);
    }

    #[test]
    fn the_spend_follows_the_brand_and_is_absent_without_a_budget() {
        let panes = [pane("a", true, false)];
        let spend = ("$1.20/$40".to_string(), false);
        let with = strip(&bar_paint_spend(Some(&spend), &panes, 1, 60, ""));
        assert!(with.starts_with(" atrium | $1.20/$40 | 1:a"), "{with}");
        assert_eq!(with.chars().count(), 60);
        assert_eq!(
            bar_paint_spend(None, &panes, 1, 60, ""),
            bar_paint(&panes, 1, 60, "")
        );
    }

    #[test]
    fn painted_visible_text_equals_bar_text() {
        // The theme adds only color — the visible glyphs (and thus every column)
        // must be byte-for-byte what `bar_text` promises.
        let panes = vec![pane("claude", true, false), pane("cmd", false, true)];
        for cols in [20usize, 40, 80, 200] {
            let painted = bar_paint(&panes, 24, cols, "");
            assert_eq!(strip(&painted), bar_text(&panes, cols, ""), "cols={cols}");
        }
    }

    #[test]
    fn every_state_color_is_distinct() {
        // The whole point of the follow-up: states must be told apart at a glance.
        let sgr = |st| role_style(&Role::Entry(st)).sgr();
        let all = [
            sgr(State::Active),
            sgr(State::Waiting),
            sgr(State::Exited),
            sgr(State::Activity),
            sgr(State::Idle),
        ];
        for i in 0..all.len() {
            for j in (i + 1)..all.len() {
                assert_ne!(all[i], all[j], "states {i} and {j} share a color");
            }
        }
    }

    #[test]
    fn role_renders_as_a_persona_suffix() {
        // A fleet agent's role shows as `N:claude:role`; a plain pane (no role,
        // or role == title) stays `N:title`.
        let mut agent = pane("claude", true, false);
        agent.role = Some("lead".into());
        let plain = pane("cmd", false, false);
        let text = bar_text(&[agent, plain], 80, "");
        assert!(text.contains("1:claude:lead"), "persona suffix: {text}");
        assert!(text.contains("2:cmd"), "plain pane keeps its title: {text}");
        assert!(
            !text.contains("2:cmd:"),
            "no dangling colon on a roleless pane: {text}"
        );
    }

    #[test]
    fn the_mod_flag_is_its_own_segment_and_a_title_cannot_spell_it() {
        // The broker's flag: after the entry, in braces, in the note colour.
        let mut flagged = pane("claude", true, false);
        flagged.mod_note = Some("mod backed out");
        let text = bar_text(&[flagged.clone()], 80, "");
        assert!(text.contains("| 1:claude* {mod backed out} "), "{text}");
        let segs = bar_segments(&[flagged], "");
        let flag = segs
            .iter()
            .find(|s| s.text == "{mod backed out} ")
            .expect("the flag is a segment of its own");
        assert!(matches!(flag.role, Role::ModFlag));
        // A pane whose program titles itself like the flag gets its title in
        // brackets, in the entry's colour, with the braces taken out: it is
        // not the flag, and no segment of the flag's role exists for it.
        let mut liar = pane("claude", true, false);
        liar.badge = crate::attention::pane_badge(Some("x] {mod off} [y"), "claude");
        let segs = bar_segments(&[liar.clone()], "");
        assert!(!segs.iter().any(|s| matches!(s.role, Role::ModFlag)));
        let text = bar_text(&[liar], 80, "");
        assert!(!text.contains("{mod off}"), "{text}");
        // No flag, no segment.
        let segs = bar_segments(&[pane("claude", true, false)], "");
        assert!(!segs.iter().any(|s| matches!(s.role, Role::ModFlag)));
    }

    #[test]
    fn a_panes_own_title_is_a_bracketed_badge_before_the_marker() {
        // The program's title rides after the name (and the role) and before
        // the state marker; a pane without one is unchanged.
        let mut agent = pane("claude", true, false);
        agent.role = Some("lead".into());
        agent.badge = crate::attention::pane_badge(Some("fix tests"), "claude");
        let plain = pane("cmd", false, false);
        let text = bar_text(&[agent, plain], 80, "");
        assert!(text.contains("1:claude:lead [fix tests]*"), "{text}");
        assert!(
            text.contains("2:cmd-"),
            "no brackets without a title: {text}"
        );
        // Cut by `pane_badge`, and the bar still truncates to its width.
        let mut long = pane("claude", true, false);
        long.badge = crate::attention::pane_badge(Some(&"t".repeat(40)), "claude");
        let text = bar_text(&[long], 80, "");
        assert!(
            text.contains(&format!("1:claude [{}\u{2026}]*", "t".repeat(23))),
            "{text}"
        );
        assert_eq!(
            bar_text(&[pane("claude", true, false)], 12, "")
                .chars()
                .count(),
            12
        );
    }

    #[test]
    fn brand_is_a_filled_bold_chip() {
        let s = role_style(&Role::Brand);
        assert_eq!(s.bg, crate::theme::BRAND_BG);
        assert_eq!(s.fg, crate::theme::BRAND_FG);
        assert!(s.bold);
    }

    // --- bar --------------------------------------------------------------------

    fn info(title: &str, active: bool, activity: bool, exited: bool) -> PaneInfo {
        PaneInfo {
            title: title.into(),
            active,
            attention: Attention::from_facts(exited, false, activity),
            identity: None,
            role: None,
            badge: None,
            mod_note: None,
        }
    }

    /// A window whose bound agent is waiting on the human.
    fn waiting_info(title: &str, active: bool) -> PaneInfo {
        PaneInfo {
            title: title.into(),
            active,
            attention: Attention::Waiting,
            identity: None,
            role: None,
            badge: None,
            mod_note: None,
        }
    }

    #[test]
    fn bar_shows_every_pane_with_markers() {
        let text = bar_text(
            &[
                info("claude", true, false, false),
                info("cmd", false, true, false),
                info("sh", false, false, true),
            ],
            120,
            "",
        );
        assert!(text.contains("1:claude*"), "{text}");
        assert!(text.contains("2:cmd+"), "{text}");
        assert!(text.contains("3:sh!"), "{text}");
        assert!(text.contains("^A"), "{text}");
        assert_eq!(text.chars().count(), 120);
    }

    #[test]
    fn bar_truncates_and_pads_to_width() {
        let panes = vec![info("a-very-long-title", true, false, false); 6];
        assert_eq!(bar_text(&panes, 40, "").chars().count(), 40);
        assert_eq!(bar_text(&[], 10, "").chars().count(), 10);
    }

    #[test]
    fn bar_note_replaces_keys_help() {
        let panes = [info("claude", true, false, false)];
        let text = bar_text(&panes, 120, "cannot start \"claude\": not found");
        assert!(text.contains("cannot start"), "{text}");
        assert!(!text.contains("c:new"), "{text}");
    }

    #[test]
    fn bar_waiting_agent_shows_question_marker() {
        // A backgrounded window whose agent is blocked: `?` marker, not `-`/`+`.
        let text = bar_text(
            &[
                info("cmd", true, false, false),
                waiting_info("claude", false),
            ],
            120,
            "",
        );
        assert!(text.contains("2:claude?"), "{text}");
        assert!(text.contains("| 1 waiting"), "fleet note missing: {text}");
    }

    #[test]
    fn bar_exit_outranks_waiting_marker() {
        // Priority: `!` (exited) beats `?` (waiting) beats `*`/`+`/`-`.
        // A waiting agent in a window whose children have all exited: exit wins.
        let mut p = waiting_info("claude", false);
        p.attention = Attention::from_facts(true, true, false);
        let text = bar_text(&[p], 120, "");
        assert!(text.contains("1:claude!"), "exit should win: {text}");
        // An exited window is a dead child, not a live waiter: it neither shows `?`
        // nor counts toward the fleet note.
        assert!(!text.contains("waiting"), "exited is not a waiter: {text}");
    }

    #[test]
    fn bar_waiting_in_active_window_gets_no_fleet_note() {
        // The fleet note surfaces waiters you are NOT looking at. A waiting agent
        // in the *active* window needs no count — you are already there.
        let text = bar_text(&[waiting_info("claude", true)], 120, "");
        assert!(text.contains("1:claude?"), "{text}");
        assert!(
            !text.contains("waiting |") && !text.contains("| 1 waiting"),
            "{text}"
        );
    }

    #[test]
    fn bar_counts_multiple_backgrounded_waiters() {
        let text = bar_text(
            &[
                info("cmd", true, false, false),
                waiting_info("claude", false),
                waiting_info("claude", false),
            ],
            160,
            "",
        );
        assert!(text.contains("| 2 waiting"), "{text}");
    }

    #[test]
    fn bar_shows_identity_name_tag_next_to_the_window_entry() {
        // A window whose agent runs under the `work` identity shows `·work` next to
        // its entry — the name only, never a secret, and the text is always present.
        let mut p = info("claude", true, false, false);
        p.identity = Some("work".into());
        let text = bar_text(&[p], 120, "");
        assert!(
            text.contains("1:claude*·work"),
            "identity tag missing: {text}"
        );
    }

    #[test]
    fn bar_wif_identity_reads_apart_from_static() {
        let mut p = info("claude", true, false, false);
        p.identity = Some("wif:prod".into());
        let text = bar_text(&[p], 120, "");
        assert!(text.contains("·wif:prod"), "wif tag missing: {text}");
    }

    #[test]
    fn bar_paint_colors_the_identity_tag_as_text_not_a_chip() {
        // The `·<name>` tag must read as colored *text* — the identity color as the
        // foreground over the bar's themed background — NOT a reverse-video filled
        // chip. (The themed statusline sets an explicit bg per segment; a segment's
        // SGR is an absolute `reset + fg + bg`.) The text must stay intact regardless
        // of color (a11y).
        let mut p = info("claude", true, false, false);
        p.identity = Some("work".into());
        let painted = bar_paint(&[p], 25, 120, "");

        // Palette color for "work" maps via `sgr()` to a `90 + (n-8)` fg param
        // (12 -> 94, 13 -> 95). The tag's SGR is an absolute run beginning `reset +
        // fg` (then the themed bar bg); assert on that prefix so the test doesn't
        // couple to the exact bg truecolor value.
        let idx = crate::identity::palette_index("work");
        let fg_param = 90 + (idx - 8) as u16;
        let tag_prefix = format!("\x1b[0;{fg_param}");
        assert!(
            painted.contains(&tag_prefix),
            "tag should be colored text (reset+fg); prefix {tag_prefix:?} not in {painted:?}"
        );
        // It must NOT be the old reverse-video chip form (`0;7;<fg>`), a filled block.
        let chip_sgr = format!("\x1b[0;7;{fg_param}");
        assert!(
            !painted.contains(&chip_sgr),
            "tag must not be a reverse-video chip; found {chip_sgr:?} in {painted:?}"
        );

        // The `·work` text is present and intact (the load-bearing a11y channel).
        assert!(
            painted.contains("·work"),
            "colored tag text missing: {painted:?}"
        );

        // A fresh absolute SGR reset begins right after the tag text, so neither the
        // color nor any attribute bleeds into the following segment.
        assert!(
            painted.contains("·work\x1b[0;"),
            "next segment not reset after the tag: {painted:?}"
        );
    }
}
