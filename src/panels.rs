use crate::*;

/// The coordination state the overlays read: the agents' sessions, the shared
/// board, and the bus.
#[derive(Clone, Copy)]
pub(crate) struct Coord<'a> {
    pub(crate) world: &'a atrium::vendors::AgentState,
    pub(crate) board: &'a atrium::board::Board,
    pub(crate) bus: &'a atrium::bus::Bus,
    /// The bar's spending figure, and whether it wants attention.
    pub(crate) spend: Option<&'a (String, bool)>,
}

/// Render the full-screen coordination overlay (`Ctrl+A b`): the shared **board**
/// (durable "what is true") on top, a divider, then the **bus** feed (recent
/// events + any open `decision_needed` escalations, "what just happened") below.
/// Hides the cursor, clears, and positions every line with absolute CUP (no
/// scrolling); the bar row is left for the status bar.
pub(crate) fn render_board_panel(
    board: &atrium::board::Board,
    bus: &atrium::bus::Bus,
    rows: u16,
    cols: u16,
    feed_scroll: usize,
    decision_sel: usize,
) -> String {
    let mut out = String::from("\x1b[?25l");
    let decisions = bus.pending_decisions();
    let has_detail = !decisions.is_empty();
    let sel = decision_sel.min(decisions.len().saturating_sub(1));
    out.push_str(&format!(
        "\x1b[1;1H\x1b[1;38;5;37m  board + bus\x1b[0m  \x1b[2m(Ctrl+A b to close · live)\x1b[0m{}",
        if has_detail {
            format!(
                "  \x1b[1;38;5;11m{} decision{} awaiting you\x1b[0m  \x1b[2m· j/k select · r resolve · g go to agent\x1b[0m",
                decisions.len(),
                if decisions.len() == 1 { "" } else { "s" }
            )
        } else {
            String::new()
        }
    ));
    out.push_str(&format!(
        "\x1b[2;1H\x1b[38;5;238m{}\x1b[0m",
        "\u{2500}".repeat(cols as usize)
    ));

    // The bar lives on `rows`. When a decision is selected, reserve the bottom
    // four rows for a detail bar (divider + 3 content rows) that shows its full,
    // wrapped question — so a truncated one-liner never hides what's being asked.
    let content_last = rows.saturating_sub(1);
    let usable_last = if has_detail {
        content_last.saturating_sub(4).max(3)
    } else {
        content_last
    };

    // Split the usable rows (3..=usable_last) between the board (top) and the
    // bus region (bottom). Defensive on tiny terminals: sections shrink.
    let region = usable_last.saturating_sub(2);
    let feed_h = (region / 2).clamp(3.min(region), region);
    let board_last = usable_last.saturating_sub(feed_h + 1).max(3);

    render_board_rows(&mut out, board, board_last);

    // The bus divider, then the open decisions (selectable), then the scrollable
    // FYI history below them.
    let div_row = board_last + 1;
    out.push_str(&format!(
        "\x1b[{div_row};1H\x1b[38;5;238m\u{2500}\u{2500} \x1b[0m\x1b[1;38;5;37mbus\x1b[0m \x1b[38;5;238m{}\x1b[0m",
        "\u{2500}".repeat((cols as usize).saturating_sub(7))
    ));
    let after_decisions =
        render_decisions_block(&mut out, &decisions, sel, div_row + 1, usable_last);
    render_fyi_feed(
        &mut out,
        bus,
        &decisions,
        after_decisions,
        usable_last,
        feed_scroll,
    );

    if has_detail {
        render_decision_detail(&mut out, decisions.get(sel), content_last, cols);
    }
    out
}

/// Draw the open decisions as a selectable list from `first_row` down, the
/// selected one marked with a bright `▶` and bolded. Returns the next free row
/// (where the FYI feed begins). Decisions past the space are dropped — the detail
/// bar still shows the selected one in full.
pub(crate) fn render_decisions_block(
    out: &mut String,
    decisions: &[&atrium::bus::Event],
    sel: usize,
    first_row: u16,
    last_row: u16,
) -> u16 {
    let mut row = first_row;
    for (i, d) in decisions.iter().enumerate() {
        if row > last_row {
            break;
        }
        let body = feed_line(d);
        let body = body.trim_start(); // drop the leading indent; we add our own marker
        if i == sel {
            out.push_str(&format!(
                "\x1b[{row};1H \x1b[1;38;5;11m\u{25B6}\x1b[0m \x1b[1m{body}\x1b[0m"
            ));
        } else {
            out.push_str(&format!("\x1b[{row};1H   {body}"));
        }
        row += 1;
    }
    row
}

/// The detail bar for the selected decision: a divider, then its seq + source
/// persona, then the full question wrapped across up to two rows — so a long
/// question that truncates in the list is always fully readable here.
pub(crate) fn render_decision_detail(
    out: &mut String,
    decision: Option<&&atrium::bus::Event>,
    last_row: u16,
    cols: u16,
) {
    let div_row = last_row.saturating_sub(3);
    out.push_str(&format!(
        "\x1b[{div_row};1H\x1b[38;5;238m\u{2500}\u{2500} \x1b[0m\x1b[1;38;5;11mselected decision\x1b[0m \x1b[38;5;238m{}\x1b[0m",
        "\u{2500}".repeat((cols as usize).saturating_sub(20))
    ));
    let Some(d) = decision else { return };
    let from = d.from.as_deref().unwrap_or("?");
    // Head row: seq + who raised it + the action hints.
    out.push_str(&format!(
        "\x1b[{};1H  \x1b[1;38;5;11m#{}\x1b[0m from \x1b[1m{from}\x1b[0m  \x1b[2m·  r resolve  ·  g go to {from}  ·  esc close\x1b[0m",
        div_row + 1,
        d.seq
    ));
    // The full question, preferring a `q=` field, else all fields joined, wrapped
    // across the two remaining rows (truncated with … only if it overflows both).
    let question = d
        .fields
        .iter()
        .find(|(k, _)| k.as_str() == "q")
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| {
            d.fields
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("  ")
        });
    let width = (cols as usize).saturating_sub(4).max(8);
    for (j, line) in wrap_to(&question, width, 2).into_iter().enumerate() {
        out.push_str(&format!("\x1b[{};1H  {line}", div_row + 2 + j as u16));
    }
}

/// Word-wrap `text` to `width` columns across at most `max_lines` lines; if it
/// still overflows, the last line ends with `…`. Whitespace-collapsing — good
/// enough for a one-shot question, not a general typesetter.
#[expect(
    clippy::while_let_on_iterator,
    reason = "after the loop `words` is reused via `peek()` to detect overflow, which a `for` would consume"
)]
pub(crate) fn wrap_to(text: &str, width: usize, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut words = text.split_whitespace().peekable();
    while let Some(w) = words.next() {
        if cur.is_empty() {
            cur = w.to_string();
        } else if cur.chars().count() + 1 + w.chars().count() <= width {
            cur.push(' ');
            cur.push_str(w);
        } else {
            lines.push(std::mem::take(&mut cur));
            cur = w.to_string();
            if lines.len() == max_lines {
                break;
            }
        }
    }
    if lines.len() < max_lines && !cur.is_empty() {
        lines.push(cur);
    }
    // Overflow: more words remain than fit → mark the last line truncated.
    if words.peek().is_some() {
        if let Some(last) = lines.last_mut() {
            let keep = width.saturating_sub(1);
            let trimmed: String = last.chars().take(keep).collect();
            *last = format!("{trimmed}…");
        }
    }
    lines
}

/// One row of the merged activity log: a timestamp, a colored source glyph, who,
/// and what.
pub(crate) struct LogRow {
    pub(crate) ts: u64,
    pub(crate) glyph: &'static str,
    pub(crate) who: String,
    pub(crate) text: String,
}

/// Merge the bus, the board, and each agent's latest action into one activity
/// log, sorted oldest→newest. The bus is the bulk (every event, already stamped
/// and attributed); the board contributes each current entry at its last-update
/// time; agsess contributes each agent's most recent action, attributed to the
/// persona via the pane that owns its session.
pub(crate) fn collect_log(
    windows: &[Window],
    world: &atrium::vendors::AgentState,
    board: &atrium::board::Board,
    bus: &atrium::bus::Bus,
) -> Vec<LogRow> {
    let mut rows: Vec<LogRow> = Vec::new();
    for e in bus.tail(atrium::bus::RING_CAP) {
        let glyph = match e.kind {
            atrium::bus::Kind::DecisionNeeded => "\x1b[1;38;5;11m!\x1b[0m",
            atrium::bus::Kind::Fyi => "\x1b[38;5;37m\u{00B7}\x1b[0m",
        };
        let fields = e
            .fields
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ");
        rows.push(LogRow {
            ts: e.ts_ms,
            glyph,
            who: e.from.clone().unwrap_or_else(|| "?".to_string()),
            text: format!("{}  {}", e.topic, fields),
        });
    }
    for (key, entry) in board.list() {
        let status = entry.fields.get("status").cloned().unwrap_or_default();
        rows.push(LogRow {
            ts: entry.updated_ms,
            glyph: "\x1b[38;5;10m\u{25C6}\x1b[0m",
            who: entry.updated_by.clone().unwrap_or_default(),
            text: format!("board {key} = {status}"),
        });
    }
    for s in world.sessions() {
        if let Some(ts) = s.last_ts_ms {
            if s.last_action.is_empty() {
                continue;
            }
            let who = windows
                .iter()
                .flat_map(|w| &w.panes)
                .find(|p| p.session_id.as_deref() == Some(s.id.as_str()))
                .and_then(|p| p.role.clone())
                .unwrap_or_else(|| format!("session {}", &s.id[..s.id.len().min(6)]));
            rows.push(LogRow {
                ts,
                glyph: "\x1b[38;5;39m\u{25B8}\x1b[0m",
                who,
                text: s.last_action.clone(),
            });
        }
    }
    rows.sort_by_key(|r| r.ts);
    rows
}

/// Compact "time ago" for a log stamp — timezone-free and zero-dep: `12s`, `3m`,
/// `2h`, `4d`.
pub(crate) fn ago(now_ms: u64, ts_ms: u64) -> String {
    let secs = now_ms.saturating_sub(ts_ms) / 1000;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

/// The activity-log panel (`Ctrl+A l`): the merged [`collect_log`] rendered
/// newest-at-the-bottom (tailing), scrollable up for history. `scroll` is how
/// many events back from the newest the window is shifted.
pub(crate) fn render_log_panel(
    windows: &[Window],
    coord: Coord<'_>,
    rows: u16,
    cols: u16,
    scroll: usize,
    now_ms: u64,
) -> String {
    let Coord {
        world, board, bus, ..
    } = coord;
    let mut out = String::from("\x1b[?25l");
    let log = collect_log(windows, world, board, bus);
    out.push_str(&format!(
        "\x1b[1;1H\x1b[1;38;5;37m  activity log\x1b[0m  \x1b[2m(Ctrl+A l to close · live · {} events · PgUp/PgDn scroll)\x1b[0m",
        log.len()
    ));
    out.push_str(&format!(
        "\x1b[2;1H\x1b[38;5;238m{}\x1b[0m",
        "\u{2500}".repeat(cols as usize)
    ));
    let content_last = rows.saturating_sub(1);
    let first_row = 3u16;
    if first_row > content_last {
        return out;
    }
    if log.is_empty() {
        out.push_str(&format!(
            "\x1b[{first_row};1H  \x1b[2m(nothing yet — the bus, board, and agent actions land here)\x1b[0m"
        ));
        return out;
    }
    let mut cap = (content_last - first_row + 1) as usize;
    // Reserve the bottom row for a scroll hint when the log overflows the panel.
    let scrollable = log.len() > cap;
    let hint = if scrollable && cap > 0 {
        cap -= 1;
        let scroll = scroll.min(log.len() - cap);
        let older = log.len() - cap - scroll;
        Some(format!(
            "\x1b[2m  \u{2195} PgUp/PgDn · {older} older ↑ · {scroll} newer ↓\x1b[0m"
        ))
    } else {
        None
    };
    // Newest at the bottom: the window ends `scroll` events before the newest.
    let scroll = scroll.min(log.len().saturating_sub(cap));
    let start = log.len().saturating_sub(cap).saturating_sub(scroll);
    for (i, r) in log[start..(start + cap).min(log.len())].iter().enumerate() {
        let row = first_row + i as u16;
        let stamp = format!("{:>4}", ago(now_ms, r.ts));
        let who: String = r.who.chars().take(16).collect();
        // Budget the variable text so the visible line fits `cols` (the prefix is
        // "  " + stamp(4) + " " + glyph(1) + " " + who + " · ").
        let head = 2 + 4 + 1 + 1 + 1 + who.chars().count() + 3;
        let budget = (cols as usize).saturating_sub(head).max(4);
        let text: String = r.text.chars().take(budget).collect();
        out.push_str(&format!(
            "\x1b[{row};1H  \x1b[2m{stamp}\x1b[0m {} \x1b[1m{who}\x1b[0m \x1b[2m·\x1b[0m {text}",
            r.glyph
        ));
    }
    if let Some(h) = hint {
        out.push_str(&format!("\x1b[{content_last};1H\x1b[K{h}"));
    }
    out
}

/// Draw the board entries into `out`, from row 3 down to `last_row` (inclusive),
/// with an overflow hint if there are more than fit.
pub(crate) fn render_board_rows(out: &mut String, board: &atrium::board::Board, last_row: u16) {
    use atrium::ctl::{hyperlink, is_url, status_glyph, status_sgr};
    let entries = board.list();
    if entries.is_empty() {
        out.push_str(
            "\x1b[3;1H  \x1b[2m(board empty — set one:  atrium ctl board set launch status=WIP owner=you)\x1b[0m",
        );
        return;
    }
    let key_w = entries
        .iter()
        .map(|(k, _)| k.len())
        .max()
        .unwrap_or(4)
        .clamp(4, 24);
    let mut row = 3u16;
    let total = entries.len();
    for (i, (key, e)) in entries.iter().enumerate() {
        if row > last_row {
            out.push_str(&format!(
                "\x1b[{row};1H  \x1b[2m… {} more (resize taller)\x1b[0m",
                total - i
            ));
            break;
        }
        let status = e.fields.get("status").map(String::as_str);
        let color = status.map(status_sgr).unwrap_or("\x1b[0m");
        let glyph = status.map(status_glyph).unwrap_or("\u{00B7}");
        let status_label = status
            .map(|st| format!("{color}{st}\x1b[0m  "))
            .unwrap_or_default();
        let mut fields = String::new();
        for (f, v) in &e.fields {
            if f == "status" {
                continue;
            }
            let rendered = if is_url(v) {
                hyperlink(v, v)
            } else {
                v.clone()
            };
            fields.push_str(&format!("\x1b[2m{f}=\x1b[0m{rendered}  "));
        }
        let by = e
            .updated_by
            .as_deref()
            .map(|b| format!("\x1b[2m(by {b})\x1b[0m"))
            .unwrap_or_default();
        out.push_str(&format!(
            "\x1b[{row};1H  {color}{glyph}\x1b[0m \x1b[1m{key:<kw$}\x1b[0m  {status_label}{fields}{by}",
            kw = key_w,
        ));
        row += 1;
    }
}

/// Draw the scrollable FYI history into `out`, from `first_row` down to
/// `last_row`, newest first (dim `·`), excluding the open decisions shown in
/// their own block above. URLs render as clickable OSC-8 links; a bottom-row
/// hint shows the scroll offset when the history overflows.
pub(crate) fn render_fyi_feed(
    out: &mut String,
    bus: &atrium::bus::Bus,
    decisions: &[&atrium::bus::Event],
    first_row: u16,
    last_row: u16,
    scroll: usize,
) {
    if first_row > last_row {
        return;
    }
    let mut cap = (last_row - first_row + 1) as usize;
    let open_seqs: std::collections::BTreeSet<u64> = decisions.iter().map(|e| e.seq).collect();

    // The scrollable FYI history: every non-decision event, newest first (open
    // decisions are shown in their own block above and excluded here).
    let fyi: Vec<String> = bus
        .tail(atrium::bus::RING_CAP)
        .into_iter()
        .rev()
        .filter(|e| !open_seqs.contains(&e.seq))
        .map(feed_line)
        .collect();

    // When the history overflows the space, reserve the bottom row for a scroll
    // hint so the offset is legible and the affordance is discoverable.
    let scrollable = fyi.len() > cap;
    let hint = if scrollable && cap > 0 {
        cap -= 1;
        let start = scroll.min(fyi.len().saturating_sub(cap));
        let newer = start;
        let older = fyi.len().saturating_sub(start + cap);
        Some(format!(
            "\x1b[2m  \u{2195} PgUp/PgDn scroll · {newer} newer · {older} older\x1b[0m"
        ))
    } else {
        None
    };

    // Window into the FYI history at the (clamped) scroll offset.
    let start = if fyi.len() > cap {
        scroll.min(fyi.len() - cap)
    } else {
        0
    };
    let shown: Vec<String> = fyi.into_iter().skip(start).take(cap).collect();

    if shown.is_empty() && decisions.is_empty() {
        out.push_str(&format!(
            "\x1b[{first_row};1H  \x1b[2m(no events — publish one:  atrium ctl bus pub deploy msg=shipping)\x1b[0m"
        ));
        return;
    }
    for (i, line) in shown.into_iter().enumerate() {
        let row = first_row + i as u16;
        out.push_str(&format!("\x1b[{row};1H{line}"));
    }
    if let Some(h) = hint {
        out.push_str(&format!("\x1b[{last_row};1H\x1b[K{h}"));
    }
}

/// One bus event as a panel line: `! deploy  msg=ship it?  (from dev_1)`. A
/// `decision_needed` event gets an amber `!` and bold topic; an FYI a dim `·`.
pub(crate) fn feed_line(e: &atrium::bus::Event) -> String {
    use atrium::bus::Kind;
    use atrium::ctl::{hyperlink, is_url};
    let (glyph, topic_sgr) = match e.kind {
        Kind::DecisionNeeded => ("\x1b[1;38;5;11m!\x1b[0m", "\x1b[1;38;5;11m"),
        Kind::Fyi => ("\x1b[2m·\x1b[0m", "\x1b[1m"),
    };
    let fields = e
        .fields
        .iter()
        .map(|(f, v)| {
            let rendered = if is_url(v) {
                hyperlink(v, v)
            } else {
                v.clone()
            };
            format!("\x1b[2m{f}=\x1b[0m{rendered}")
        })
        .collect::<Vec<_>>()
        .join("  ");
    let from = e
        .from
        .as_deref()
        .map(|f| format!("  \x1b[2m(from {f})\x1b[0m"))
        .unwrap_or_default();
    // A decision shows its seq so it can be cleared with `bus resolve <seq>`
    // after you answer it in the agent's pane; FYIs carry no actionable id.
    let seq_tag = match e.kind {
        Kind::DecisionNeeded => format!("\x1b[38;5;11m#{}\x1b[0m ", e.seq),
        Kind::Fyi => String::new(),
    };
    format!(
        "  {glyph} {seq_tag}{topic_sgr}{}\x1b[0m  {fields}{from}",
        e.topic
    )
}

pub(crate) fn draw_startup_splash(
    out: &mut impl std::io::Write,
    rows: u16,
    cols: u16,
    frame: usize,
) {
    const SPIN: [char; 8] = ['⣾', '⣽', '⣻', '⢿', '⡿', '⣟', '⣯', '⣷'];
    let (rows, cols) = (rows as usize, cols as usize);
    if rows < 3 || cols < 10 {
        return;
    }
    let spin = SPIN[frame % SPIN.len()];
    let g = atrium::theme::SPLASH_GRADIENT;
    const TAG: &str = "where your agents gather";
    // Frame chrome: a dim steel-indigo wall; the roof is gradient-lit instead
    // (an atrium is a court open to the sky, so the roof reads as a skylight).
    const STEEL: &str = "\x1b[38;2;96;104;156m";

    // The spaced per-letter wordmark ("a t r i u m", 11 visible cols) — the
    // small-terminal fallback. Escapes never count toward width.
    let spaced = || -> String {
        let mut s = String::new();
        for (i, ch) in ['a', 't', 'r', 'i', 'u', 'm'].iter().enumerate() {
            if i > 0 {
                s.push_str("\x1b[0m ");
            }
            let (r, gr, b) = g[i];
            s.push_str(&format!("\x1b[1;38;2;{r};{gr};{b}m{ch}"));
        }
        s.push_str("\x1b[0m");
        s
    };
    // The bold half-block wordmark, one gradient stop per letter, two rows,
    // visible width 23.
    const TOP: [&str; 6] = ["▄▀█", "▀█▀", "█▀█", "█", "█ █", "█▀▄▀█"];
    const BOT: [&str; 6] = ["█▀█", "░█░", "█▀▄", "█", "█▄█", "█░▀░█"];
    let block_row = |set: &[&str; 6]| -> String {
        let mut s = String::new();
        for (i, cell) in set.iter().enumerate() {
            if i > 0 {
                s.push(' ');
            }
            let (r, gr, b) = g[i];
            s.push_str(&format!("\x1b[1;38;2;{r};{gr};{b}m{cell}"));
        }
        s.push_str("\x1b[0m");
        s
    };
    // The dim tagline, padded to exactly `w` visible cols.
    let tag_line = |w: usize| -> (String, usize) {
        let pad = w.saturating_sub(TAG.chars().count());
        let (l, r) = (pad / 2, pad - pad / 2);
        (
            format!(
                "{}\x1b[2;38;2;150;154;170m{TAG}\x1b[0m{}",
                " ".repeat(l),
                " ".repeat(r)
            ),
            w,
        )
    };
    // The spinner line: spin(1) + 2 spaces + "starting your agent…"(20) = 23.
    let spin_line = || -> (String, usize) {
        (
            format!("\x1b[38;2;60;230;255m{spin}  starting your agent…\x1b[0m"),
            23,
        )
    };

    // Build the richest variant that fits, as `(visible_line, visible_width)`
    // pairs; a single centered emit follows.
    let lines: Vec<(String, usize)> = if cols >= 33 && rows >= 12 {
        // Full framed "court": bold wordmark + tagline inside heavy walls, a
        // gradient skylight roof (cut-corner accents), the spinner beneath.
        const INNER: usize = 29; // content cols between the two walls
        const W: usize = INNER + 2; // 31 total incl. the wall glyphs
        let wall = |inner: String| (format!("{STEEL}┃\x1b[0m{inner}{STEEL}┃\x1b[0m"), W);
        let blank = || wall(" ".repeat(INNER));
        let pad3 = |row: String| format!("   {row}   "); // 23 + 6 = 29 = INNER
                                                         // Roof: `┏╸`, a gradient-swept dashed skylight, `╺┓`.
        let dashes = INNER - 2;
        let mut roof = format!("{STEEL}┏╸\x1b[0m");
        for i in 0..dashes {
            let (r, gr, b) = g[(i * 6) / dashes.max(1)];
            roof.push_str(&format!("\x1b[38;2;{r};{gr};{b}m┈"));
        }
        roof.push_str(&format!("{STEEL}╺┓\x1b[0m"));
        let (tag, _) = tag_line(INNER);
        vec![
            (roof, W),
            blank(),
            wall(pad3(block_row(&TOP))),
            wall(pad3(block_row(&BOT))),
            blank(),
            wall(tag),
            blank(),
            (format!("{STEEL}┗{}┛\x1b[0m", "━".repeat(INNER)), W),
            (String::new(), 0),
            spin_line(),
        ]
    } else if cols >= 25 && rows >= 6 {
        // Medium: bold wordmark + tagline + spinner, no frame.
        vec![
            (block_row(&TOP), 23),
            (block_row(&BOT), 23),
            (String::new(), 0),
            tag_line(TAG.chars().count()),
            (String::new(), 0),
            spin_line(),
        ]
    } else {
        // Small: the spaced wordmark (+ tagline if it fits) + spinner.
        let mut v = vec![(spaced(), 11)];
        if rows >= 5 && cols >= TAG.chars().count() {
            v.push((String::new(), 0));
            v.push(tag_line(TAG.chars().count()));
        }
        v.push((String::new(), 0));
        v.push(spin_line());
        v
    };

    // Appended into the tick's single synchronized frame (with the bar), NOT a
    // frame of its own — so the whole screen repaints atomically. No `?2026`/
    // flush here: the caller wraps the composite in `SYNC_BEGIN`/`SYNC_END` and
    // flushes once. `?25l` hides the cursor so it doesn't blink next to the
    // spinner; the agent restores it (`?25h`) at the handoff in the drain.
    let top = (rows.saturating_sub(lines.len()) / 2).max(1);
    let _ = write!(out, "\x1b[?25l");
    for (i, (line, w)) in lines.iter().enumerate() {
        let col = (cols.saturating_sub(*w) / 2) + 1;
        let _ = write!(out, "\x1b[{};{col}H{line}", top + i);
    }
}

/// Turn a panel frame written for a cleared screen into one that redraws in
/// place. Every row the frame positions to (`ESC [ r ; c H`) gets `ESC [ K`
/// (clear to end of line) after its content, and every screen row the frame
/// never positioned to is blanked, so stale content is wiped without a
/// full-screen `2J`. The overview has drawn this way since 0.3x; the board, log
/// and ask overlays cleared the screen on every repaint, which the Windows
/// console host turns into a visible flash and a ~16 ms frame.
pub(crate) fn redraw_in_place(frame: &str, rows: u16) -> String {
    let rows = rows as usize;
    let mut out = String::with_capacity(frame.len() + rows * 10);
    let mut written = vec![false; rows + 1];
    let mut open_row = false;
    let mut rest = frame;
    while let Some(i) = rest.find("[") {
        let after = &rest[i + 2..];
        let end = after
            .find(|c: char| !(c.is_ascii_digit() || c == ';'))
            .unwrap_or(after.len());
        let params = &after[..end];
        let is_cup = after[end..].starts_with('H') && params.contains(';');
        if !is_cup {
            out.push_str(&rest[..i + 2]);
            rest = &rest[i + 2..];
            continue;
        }
        out.push_str(&rest[..i]);
        if open_row {
            out.push_str("[K");
        }
        if let Some(r) = params
            .split(';')
            .next()
            .and_then(|r| r.parse::<usize>().ok())
        {
            if (1..=rows).contains(&r) {
                written[r] = true;
            }
        }
        open_row = true;
        let seq = i + 2 + end + 1;
        out.push_str(&rest[i..seq]);
        rest = &rest[seq..];
    }
    out.push_str(rest);
    if open_row {
        out.push_str("[K");
    }
    for (r, done) in written.iter().enumerate().skip(1) {
        if !done {
            out.push_str(&format!("[{r};1H[K"));
        }
    }
    out
}

#[cfg(test)]
mod tests;
