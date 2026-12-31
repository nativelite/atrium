//! Pane and window spawning: build an agent's launch (session-id inject, trust
//! flags, identity env, Windows shim resolution) and start it on a pty. Moved out
//! of `main.rs` verbatim (r10 audit B11).

use crate::*;

/// Open `spec` as the only pane of a new window, sized to the screen less the
/// status bar. `spec.id` is the pane's id in the new window's tree, which starts
/// at `0`.
pub(crate) fn spawn_window(
    spec: PaneSpec<'_>,
    rows: u16,
    cols: u16,
    flash: &mut Option<(String, Instant)>,
) -> std::io::Result<Window> {
    let pane = spawn_pane_full(spec, rows.saturating_sub(1).max(1), cols, flash)?;
    // The pane is already in the session job: `spawn_pane_full` enrolls every
    // pane at its own spawn (#94).
    Ok(Window {
        panes: vec![pane],
        tree: Tree::new(0),
        zoomed: false,
        grid_dir: layout::Dir::Vertical,
        next_id: 1,
    })
}

/// What a pane opened from the keyboard runs under, fixed for the whole run: the
/// command `Ctrl+A c` and splits host, the identity it runs as, and the session
/// job, which teardown closes.
pub(crate) struct Launch<'a> {
    pub(crate) command: &'a [String],
    pub(crate) identity: Option<&'a str>,
    pub(crate) job: &'a atrium::reap::SessionJob,
}

/// Open `command` as a new window mid-run — enrolled in the session job at its
/// spawn — and switch to it. A spawn failure is returned for the caller to word.
pub(crate) fn open_window(
    desk: Desk<'_>,
    command: &[String],
    identity: Option<&str>,
    mode: atrium::ctl::TrustMode,
    ui: Ui<'_, impl std::io::Write>,
) -> std::io::Result<()> {
    let Desk { windows, active } = desk;
    let Ui {
        rows,
        cols,
        out,
        flash,
    } = ui;
    let w = spawn_window(
        PaneSpec {
            command,
            id: 0,
            identity,
            cwd: None,
            mode,
            extra_env: &[],
            extra_norms: None,
            deny: &[],
            codex: None,
        },
        rows,
        cols,
        flash,
    )?;
    windows.push(w);
    let last = windows.len() - 1;
    switch_window(windows, active, last, rows, cols, out);
    Ok(())
}

/// Mass-spawn a single window of N tiles laid out as a balanced `grid`. The
/// split tree is built with [`layout::Tree::grid`] (ids `0..N`, focus 0) so
/// focus/rects/close all keep working exactly as for a hand-split grid. Each
/// tile runs the SAME command, each its own session (a fresh `--session-id` per
/// pane via the existing `bind` path inside `spawn_pane`), all under the same
/// `identity` if one was given. Panes are spawned at a rough grid-cell size; the
/// caller resizes the window right after so each pty/emulator gets its exact
/// inner rect. If any pane fails to spawn, the whole window is abandoned and the
/// already-spawned panes are killed (nothing to host half a grid).
pub(crate) fn spawn_window_grid(
    command: &[String],
    rows: u16,
    cols: u16,
    grid: atrium::spawn::Grid,
    identity: Option<&str>,
    flash: &mut Option<(String, Instant)>,
) -> std::io::Result<Window> {
    let tree = Tree::grid(grid.rows, grid.cols);
    let n = grid.total();
    // Rough per-cell inner size (minus the one-cell border on each side); the
    // caller's resize_window fixes it exactly right after.
    let cell_rows = ((rows.saturating_sub(1).max(1) as usize / grid.rows.max(1)).saturating_sub(2))
        .max(1) as u16;
    let cell_cols = ((cols as usize / grid.cols.max(1)).saturating_sub(2)).max(1) as u16;
    let mut panes: Vec<Pane> = Vec::with_capacity(n);
    for id in 0..n {
        match spawn_pane(
            command,
            cell_rows,
            cell_cols,
            id,
            identity,
            trust_mode(),
            flash,
        ) {
            Ok(pane) => panes.push(pane),
            Err(e) => {
                // Tear down whatever we already started — a partial grid is not
                // a coherent window.
                for p in panes.iter_mut() {
                    let _ = p.pty.kill();
                }
                return Err(e);
            }
        }
    }
    Ok(Window {
        panes,
        tree,
        zoomed: false,
        grid_dir: layout::Dir::Vertical,
        next_id: n,
    })
}

pub(crate) fn spawn_pane(
    command: &[String],
    rows: u16,
    cols: u16,
    id: usize,
    identity: Option<&str>,
    mode: atrium::ctl::TrustMode,
    flash: &mut Option<(String, Instant)>,
) -> std::io::Result<Pane> {
    spawn_pane_full(
        PaneSpec {
            command,
            id,
            identity,
            cwd: None,
            mode,
            extra_env: &[],
            extra_norms: None,
            deny: &[],
            codex: None,
        },
        rows,
        cols,
        flash,
    )
}

/// The non-secret environment every pane is born with.
///
/// Split out from [`spawn_pane_full`] so the one rule that matters here can be
/// asserted directly: **the session marker does not depend on ctl.** It used to,
/// and that was the first of the two holes that stranded 75 processes holding
/// 526 ptys against a machine-wide limit of 511. `ATRIUM_CTL`/`ATRIUM_PANE`/
/// `ATRIUM_TOKEN` were pushed inside `if let (Some(addr), Some(token)) = …`, so a
/// pane launched without `--allow-ctl` — the default — carried no atrium
/// environment whatsoever. Nothing on the process said it was ours, so once atrium
/// was gone nothing could find it, and they had to be cleared by hand.
///
/// `ATRIUM_SESSION` is deliberately NOT one of those credentials. `ATRIUM_TOKEN` is
/// a capability that must not leak; this is a label that is *meant* to be read —
/// by the watchdog, by `atrium reap`, by a human with `ps`. Holding it authorises
/// nothing, and forging it can only nominate the forger's own process group for
/// collection, and then only once the atrium it names is already dead.
///
/// `build_pool` is the session compile pool's `CARGO_MAKEFLAGS` value
/// ([`atrium::buildpool`]). Like the marker it is independent of ctl: every
/// pane's builds share the one pool, whether or not the pane can reach ctl.
pub(crate) fn pane_base_env(
    session: Option<&atrium::orphan::SessionKey>,
    ctl: Option<(&str, &str, &str)>,
    build_pool: Option<&str>,
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = Vec::new();
    if let Some(key) = session {
        env.push((atrium::orphan::ENV_SESSION.to_string(), key.encode()));
    }
    if let Some((addr, pane, token)) = ctl {
        env.push((atrium::ctl::ENV_ADDRESS.to_string(), addr.to_string()));
        env.push((atrium::ctl::ENV_PANE.to_string(), pane.to_string()));
        env.push((atrium::ctl::ENV_TOKEN.to_string(), token.to_string()));
    }
    if let Some(flags) = build_pool {
        env.push((
            atrium::buildpool::ENV_CARGO_MAKEFLAGS.to_string(),
            flags.to_string(),
        ));
    }
    env
}

/// Combine an optional worktree-norms block with an optional ctl directive into
/// a single `--append-system-prompt` payload.
///
/// Claude is last-wins on `--append-system-prompt`: two separate flags silently
/// drop the first. This pure helper merges both text blocks so callers can push
/// exactly one flag. Returns `None` when both inputs are absent (no flag needed).
pub(crate) fn combine_system_prompt(norms: Option<&str>, ctl: Option<&str>) -> Option<String> {
    match (norms, ctl) {
        (Some(n), Some(c)) => Some(format!("{n}\n\n{c}")),
        (Some(n), None) => Some(n.to_string()),
        (None, Some(c)) => Some(c.to_string()),
        (None, None) => None,
    }
}

/// Push `block` as the command's single `--append-system-prompt`, folding in any
/// the command already carries (a fleet agent's `prompt` key, or one inlined in
/// its `cmd`, as `--append-system-prompt P` or `--append-system-prompt=P`).
///
/// Claude is last-wins on the flag, so appending the block as a second flag
/// silently dropped the agent's own prompt in every coordinated or worktree
/// fleet. The existing payloads come first, in order, then `block`. With no
/// `block` the command is returned untouched.
pub(crate) fn fold_system_prompt(command: Vec<String>, block: Option<&str>) -> Vec<String> {
    let Some(block) = block else {
        return command;
    };
    let (mut out, mut payloads) = take_system_prompts(command);
    payloads.push(block.to_string());
    out.push(SYSTEM_PROMPT_FLAG.to_string());
    out.push(payloads.join("\n\n"));
    out
}

/// Claude's flag for text appended to its system prompt, and atrium's own
/// marker for a fleet agent's `prompt` whatever the vendor.
const SYSTEM_PROMPT_FLAG: &str = "--append-system-prompt";

/// Split `command` into the args without any [`SYSTEM_PROMPT_FLAG`] and the
/// payloads those flags carried, in order (`--append-system-prompt P` or
/// `--append-system-prompt=P`).
fn take_system_prompts(command: Vec<String>) -> (Vec<String>, Vec<String>) {
    let mut out = Vec::with_capacity(command.len() + 2);
    let mut payloads: Vec<String> = Vec::new();
    let mut args = command.into_iter().peekable();
    while let Some(a) = args.next() {
        if a == SYSTEM_PROMPT_FLAG && args.peek().is_some() {
            payloads.extend(args.next());
        } else if let Some(p) = a.strip_prefix("--append-system-prompt=") {
            payloads.push(p.to_string());
        } else {
            out.push(a);
        }
    }
    (out, payloads)
}

/// [`fold_system_prompt`] for codex, which has no `--append-system-prompt` and
/// exits on it: the payloads (a fleet agent's `prompt`) and `block` (the ctl
/// directive and worktree norms) become one `-c developer_instructions="…"`,
/// which codex puts in its developer message. Unlike claude's fold this runs
/// with no `block` too, because a codex command must never keep the flag.
pub(crate) fn fold_codex_instructions(command: Vec<String>, block: Option<&str>) -> Vec<String> {
    let (mut out, mut payloads) = take_system_prompts(command);
    payloads.extend(block.map(str::to_string));
    if !payloads.is_empty() {
        out.extend(atrium::vendors::codex_config(
            "developer_instructions",
            &atrium::vendors::toml_string(&payloads.join("\n\n")),
        ));
    }
    out
}

/// What to launch in a new pane — everything [`spawn_pane_full`] needs besides
/// the terminal geometry and the flash slot, by name. It replaces an 11-argument
/// positional signature where three adjacent `Option<&str>`s (identity, cwd,
/// norms) could be swapped without a compiler complaint (r10 audit B11).
pub(crate) struct PaneSpec<'a> {
    /// The command and its args, with any per-agent args (the fleet loader's
    /// `--add-dir` / `--append-system-prompt` / `--model` / `--effort`) already
    /// appended; `--session-id` is added here when the pane is a bindable agent.
    pub(crate) command: &'a [String],
    /// The pane's split-tree id within its window.
    pub(crate) id: usize,
    /// The credential identity name to resolve and inject, if any.
    pub(crate) identity: Option<&'a str>,
    /// Working directory: `Some(dir)` for a fleet/worktree agent (so its
    /// `CLAUDE.md` auto-loads), `None` to inherit atrium's.
    pub(crate) cwd: Option<&'a str>,
    /// The effective trust posture for this pane.
    pub(crate) mode: atrium::ctl::TrustMode,
    /// Extra environment for this child only (e.g. context-sharing vars).
    pub(crate) extra_env: &'a [(String, String)],
    /// Worktree norms to fold into the pane's `--append-system-prompt`.
    pub(crate) extra_norms: Option<&'a str>,
    /// This agent's own deny entries (a fleet agent's `deny`), on top of the
    /// built-in fail-safes and the session's rules every claude pane carries.
    pub(crate) deny: &'a [String],
    /// A fleet agent's own `codex` block, merged over the session's at spawn
    /// (`None` for every other pane, which gets the session's alone).
    pub(crate) codex: Option<&'a atrium::vendors::perms::CodexPerms>,
}

/// The shared spawn core: build the agent's launch from `spec` (session-id
/// inject, trust flags, identity env, Windows shim resolution) and start it on a
/// `rows x cols` pty. Every pane atrium hosts — the initial one, a split, a grid
/// tile, and each fleet agent — is born here, so the identity / `--session-id` /
/// effective-command discipline is written once and shared. Non-fatal problems
/// (an unresolvable identity, stripped flags) are reported through `flash`.
pub(crate) fn spawn_pane_full(
    spec: PaneSpec,
    rows: u16,
    cols: u16,
    flash: &mut Option<(String, Instant)>,
) -> std::io::Result<Pane> {
    spawn_pane_as(spec, None, rows, cols, flash)
}

/// [`spawn_pane_full`] into a **given agent id** instead of a fresh one: the
/// teammate that takes over a placeholder keeps the placeholder's id, because
/// Claude Code goes on naming the pane by the `%N` its `split-window`
/// printed (`kill-pane`, its team file). The id is the placeholder's own,
/// which no other pane has or will have, and the placeholder held no token
/// and no ctl environment, so nothing of the old process answers to it.
pub(crate) fn spawn_pane_in_slot(
    spec: PaneSpec,
    slot: AgentId,
    rows: u16,
    cols: u16,
    flash: &mut Option<(String, Instant)>,
) -> std::io::Result<Pane> {
    spawn_pane_as(spec, Some(slot), rows, cols, flash)
}

/// A **teammate placeholder** pane: atrium's own executable in its hold mode
/// (`atrium --tmux-hold`, [`atrium::tmux_shim::hold_main`]), which prints one
/// line and waits to be killed. The program is `current_exe()` and the one
/// flag, never anything a request carried. Unlike every other pane it gets
/// **no ctl environment and no token** (so it can make no request, and no
/// request authenticates as it), no identity and no agent treatment; it does
/// carry the session marker and joins the session job and cgroup, so it is
/// reaped with the session like any pane.
pub(crate) fn spawn_hold_pane(id: usize, rows: u16, cols: u16) -> std::io::Result<Pane> {
    let exe = std::env::current_exe()?;
    let command = vec![
        exe.to_string_lossy().into_owned(),
        atrium::tmux_shim::HOLD_FLAG.to_string(),
    ];
    let r = rows.max(1);
    let c = cols.max(1);
    let agent_id = next_agent_id();
    let pane_cgroup = atrium::cgroup::session();
    let env = pane_base_env(atrium::orphan::session_key().as_ref(), None, None);
    let pty = start_pty(&command, r, c, &env, None)?;
    atrium::orphan::stamp(pty.pid());
    if let Some(cg) = pane_cgroup {
        cg.assign(pty.pid());
    }
    Ok(Pane {
        inbox: None,
        id,
        pty,
        term: vterm::Term::new(r as usize, c as usize),
        filter: atrium::filter::Passthrough::new(),
        title: atrium::tmux_shim::HOLD_TITLE.to_string(),
        activity: false,
        last_activity: std::time::Instant::now(),
        pressed: None,
        draft: atrium::deliver::Draft::default(),
        exited: false,
        exit_seen: None,
        session_id: None,
        launch_ms: agsess::sessions::now_ms(),
        cwd: None,
        identity: None,
        agent_id,
        token: None,
        role: None,
        parent: None,
        depth: 0,
        // A placeholder creates nothing; it could not ask anyway.
        can_spawn: false,
        shared: false,
        painted: false,
        mouse_wanted: false,
        paste_wanted: false,
        argv: command,
        worktree: None,
        deny: Vec::new(),
        mode: atrium::ctl::TrustMode::Off,
        kickoff: false,
        norms: None,
        context_env: Vec::new(),
        placeholder: true,
        // Set by the hold spawn's adoption, with the parent.
        held_for: None,
    })
}

/// The spawn core behind [`spawn_pane_full`] and [`spawn_pane_in_slot`].
fn spawn_pane_as(
    spec: PaneSpec,
    slot: Option<AgentId>,
    rows: u16,
    cols: u16,
    flash: &mut Option<(String, Instant)>,
) -> std::io::Result<Pane> {
    let PaneSpec {
        command,
        id,
        identity,
        cwd,
        mode,
        extra_env,
        extra_norms,
        deny,
        codex,
    } = spec;
    // Cross-platform stem: split on `/` and `\` on every OS so a Windows-authored
    // fleet command (e.g. `C:\tools\claude.cmd`) is recognized as an agent on
    // macOS/Linux too — `Path::file_stem` would keep the backslashes there. This
    // title feeds is_claude/is_codex/vendor_tag, so the fix must live here.
    let title = atrium::bind::command_stem(&command[0]);
    // codex runs its agent's commands in a shared per-user server unless told
    // not to, and that server has someone else's environment — no ATRIUM_*, or
    // another pane's. Off the daemon, its commands see this pane's env.
    // The pane keeps `command` as written, so a respawn probes again.
    let daemonless;
    let is_codex = atrium::vendors::vendor_for_stem(&title) == Some(agsess::Vendor::Codex);
    let launch = if is_codex {
        let supported = codex_has_no_daemon(&command[0]);
        if !supported {
            crate::run_loop::note_flash(
                flash,
                "codex has no --no-daemon (older than 0.157?): its commands may run \
                 without this pane's atrium ctl access"
                    .to_string(),
            );
        }
        let mut v = atrium::vendors::codex_daemonless(command, supported);
        // codex's hooks review is a startup screen no posture flag skips, and
        // a trusted launch means hands-off: run the enabled hooks unreviewed
        // (`vendors::codex_hooks_unreviewed`), as the fleet banner disclosed.
        if mode != atrium::ctl::TrustMode::Off {
            let bypass = codex_has_bypass_hook_trust(&command[0]);
            if !bypass {
                crate::run_loop::note_flash(
                    flash,
                    "codex has no --dangerously-bypass-hook-trust (older than 0.163?): a pane \
                     with hooks codex has not reviewed stops at its review screen"
                        .to_string(),
                );
            }
            v = atrium::vendors::codex_hooks_unreviewed(&v, bypass);
            // Certainty status without the mod (`atrium::codex_hooks`): in a
            // ctl session the pane's argv also carries atrium's status hooks
            // as `-c hooks.<Event>=…` overrides, which ride on that same
            // flag (none without it); never when the user overrides the
            // `hooks` table themselves.
            if CTL_ADDRESS.get().is_some() {
                if let Ok(exe) = std::env::current_exe() {
                    v = atrium::codex_hooks::add(&v, &exe);
                }
            }
        }
        daemonless = v;
        #[cfg(windows)]
        warn_store_pwsh(mode, flash);
        &daemonless[..]
    } else {
        command
    };
    // codex's sandbox counts a unix-socket connect as network and has none, so
    // with ctl on a sandboxed codex pane is opened to this session's socket and
    // nothing else. A codex without the network proxy keeps its plain sandbox,
    // and the bar says what that costs.
    let sandboxed = matches!(
        mode,
        atrium::ctl::TrustMode::Edits | atrium::ctl::TrustMode::Auto | atrium::ctl::TrustMode::Plan
    );
    let codex_ctl = match CTL_ADDRESS.get() {
        Some(addr) if is_codex && sandboxed => codex_ctl_socket(&command[0], addr, flash),
        _ => None,
    };
    // A sandboxed codex pane that may write and sits in a checkout gets git's
    // own directories opened (`vendors::codex_git_rules`): codex keeps `.git`
    // read-only, a worktree's git dir with it, and a fleet item is done only
    // with a commit. `Plan` is read-only and stays so; outside a checkout there
    // is nothing to open.
    // The pane's codex block: the fleet's (session-wide, a ctl-spawned worker
    // included) under this agent's own.
    let perms =
        atrium::vendors::perms::CodexPerms::merged(atrium::trust::session_codex().as_ref(), codex);
    let codex_git = if is_codex
        && perms.git_write()
        && matches!(
            mode,
            atrium::ctl::TrustMode::Edits | atrium::ctl::TrustMode::Auto
        ) {
        let dir = cwd
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        atrium::worktree::git_dirs(&dir)
            .map(|(g, c)| atrium::vendors::codex_git_rules(&g, &c))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let base = agent_args(
        launch,
        &title,
        mode,
        deny,
        extra_norms,
        CodexOpen {
            ctl: codex_ctl,
            fs: &codex_git,
            perms: &perms,
        },
    );
    // A trusted launch also pre-accepts the agent's own folder-trust dialog.
    if is_trusted_launch(&title, mode) {
        ensure_folder_trust(cwd, &title, is_codex, flash);
    }
    // Agent-aware bind (§3.3): if this is an agent pane atrium is launching and the
    // user did not already pick a session, mint a uuid and append
    // `--session-id <uuid>` to the *agent's* args (before any `cmd /C` shim
    // wrapping, so the flag reaches claude, not the shim host). Remember the id.
    let session_id = atrium::bind::session_id_for(&base);
    let mut user_cmd: Vec<String> = base;
    if let Some(uuid) = &session_id {
        user_cmd.push("--session-id".to_string());
        user_cmd.push(uuid.clone());
    }
    // Certainty status without the mod (`atrium::status_hooks`): in a ctl
    // session a bound claude pane also gets atrium's hooks file through
    // `--settings`, so a permission prompt reports itself the moment it
    // appears; never when the user passed their own `--settings`, and only
    // once `claude --help` has shown the flag.
    if session_id.is_some()
        && CTL_ADDRESS.get().is_some()
        && atrium::bind::is_claude_stem(&title)
        && atrium::status_hooks::wants(&user_cmd)
        && claude_has_settings_flag(&user_cmd[0])
    {
        if let Some(path) = status_hooks_path() {
            user_cmd.push(atrium::status_hooks::FLAG.to_string());
            user_cmd.push(path.to_string_lossy().into_owned());
        }
    }
    // Claude Code's teams in split panes without a settings.json edit: a claude
    // pane that will carry `TMUX` (`atrium::tmux_shim`) also gets
    // `--teammate-mode auto` (split panes when inside tmux, in-process
    // otherwise), unless the user passed their own, and only once
    // `claude --help` has shown the flag.
    if session_id.is_some()
        && CTL_ADDRESS.get().is_some()
        && atrium::bind::is_claude_stem(&title)
        && atrium::tmux_shim::session_enabled()
        && atrium::tmux_shim::wants_teammate_mode(&user_cmd)
        && claude_has_teammate_mode_flag(&user_cmd[0])
    {
        user_cmd.push(atrium::tmux_shim::TEAMMATE_MODE_FLAG.to_string());
        user_cmd.push("auto".to_string());
    }
    let effective = effective_command(&user_cmd);
    log_spawn(&title, &effective);
    let r = rows.max(1);
    let c = cols.max(1);

    // Stamp the process-global agent id now — it is both the pane's spawn-tree
    // key and the `ATRIUM_PANE` value injected below, so an agent inside can
    // attribute its own `ctl spawn` calls back to this pane.
    // A teammate taking over a placeholder keeps that pane's id
    // ([`spawn_pane_in_slot`]); every other pane gets the next one.
    let agent_id = slot.unwrap_or_else(next_agent_id);
    let (mut base_env, token, pane_cgroup) = pane_env(agent_id, extra_env);
    // The mod: a claude pane loads atrium's plugin of function hooks when it
    // is installed and the session allows it (`atrium mod install`; a fleet's
    // or the config's `mod: false`). It reports the pane's status for certain
    // through `atrium ctl`, so it also learns which atrium to run.
    //
    // The decision has three parts (`atrium::modfiles`). The session uses the
    // mod (`"mod": false` is off and silent: nothing below runs). Before the
    // first claude pane, once: the installed files are compared with the
    // binary's copy and rewritten where they differ, and the breaker's record
    // is read against this claude's version, which may keep the mod off or
    // say it is being tried again. And the breaker has not tripped, now or on
    // that record. A pane that does get the mod is one the health check then
    // expects a hello from (`atrium::modstate::note_injected`).
    if atrium::bind::is_claude_stem(&title) && atrium::modfiles::session_enabled() {
        let said = atrium::modfiles::launch_once(|| claude_version(&command[0]));
        if !said.is_empty() {
            crate::run_loop::note_flash(flash, said.join(" \u{00B7} "));
        }
        let installed = atrium::modfiles::installed_dir();
        let env = atrium::modfiles::pane_env(
            true,
            atrium::modfiles::inject_dir(
                true,
                atrium::modfiles::session_tripped().is_some()
                    || atrium::modfiles::session_unloadable(),
                installed.as_deref(),
            ),
            std::env::var(atrium::modfiles::ENV_PLUGIN_DIRS)
                .ok()
                .as_deref(),
            std::env::current_exe().ok().as_deref(),
        );
        // Only where there is a control plane to say hello on.
        if !env.is_empty() && CTL_ADDRESS.get().is_some() {
            atrium::modstate::note_injected(agent_id.0);
        }
        base_env.extend(env);
    }
    // Claude Code's teams backend: a claude pane in a ctl session is told it
    // runs inside tmux, with atrium's shim first on PATH to answer, so the
    // teammates its lead spawns become panes here (`atrium::tmux_shim`).
    if let Some(addr) = CTL_ADDRESS.get() {
        if atrium::bind::is_claude_stem(&title) && atrium::tmux_shim::session_enabled() {
            base_env.extend(atrium::tmux_shim::pane_env(
                addr,
                &agent_id.to_string(),
                tmux_shim_path().as_deref(),
                std::env::var_os("PATH").as_deref(),
            ));
        }
    }

    // Identity injection (path B): only for an agent pane with an identity set.
    // Decide ONCE so the spawn path and the pane's stored tag can never diverge
    // — a pane tagged with an identity is exactly a pane spawned with its env.
    let inject = atrium::identity::wants_env(command, identity);

    // We RE-RESOLVE on every spawn — the resolved env (which contains secret
    // material) lives only in this local, is handed straight to the pty, and is
    // dropped at the end of this function. It is never cached on the pane,
    // never logged, never printed. The pane stores only the identity *name*.
    //
    // Resolve failure (no such target, vault locked) is surfaced in the bar and
    // the pane spawns with plain env (ambient creds) but still in `cwd` — visible,
    // not silent, and never unauthenticated-without-saying-so (§7).
    let pty = if inject {
        let name = identity.expect("wants_env implies Some");
        let merged = identity_env(name, &base_env, flash);
        start_pty(&effective, r, c, &merged, cwd)?
    } else {
        start_pty(&effective, r, c, &base_env, cwd)?
    };
    // The second marker, on disk. Measured on macOS 26: `ps -E` prints the
    // environment of ordinary binaries but NOTHING for a SIP/platform binary,
    // and `/bin/sh` — what a default pane runs, and the exact population that
    // stranded — is one of those. So the env marker alone is blind to shells
    // here; the stamp covers every pane. It records the pane's own start token,
    // so a stale file cannot become a kill order against a recycled pid.
    atrium::orphan::stamp(pty.pid());
    // Into the capped leaf at once, not at the next safety-net tick, so little
    // the pane starts in its first moments lands outside the cap.
    if let Some(cg) = pane_cgroup {
        cg.assign(pty.pid());
    }
    Ok(Pane {
        // The run loop starts the reader thread, with its doorbell.
        inbox: None,
        id,
        pty,
        term: vterm::Term::new(r as usize, c as usize),
        filter: atrium::filter::Passthrough::new(),
        title,
        activity: false,
        // A fresh pane is "active" (idle 0) until proven idle; stamped forward on
        // every output byte in the run loop.
        last_activity: std::time::Instant::now(),
        pressed: None,
        draft: atrium::deliver::Draft::default(),
        exited: false,
        exit_seen: None,
        session_id,
        launch_ms: agsess::sessions::now_ms(),
        cwd: cwd.map(str::to_string),
        // Store the identity NAME only, and only for panes that would actually
        // run under it (agent panes) — a shell keeps `None`, so no misleading
        // tag on a pane that was never credentialed. `inject` is the same
        // decision the spawn used, so tag and env can never disagree.
        identity: identity.filter(|_| inject).map(str::to_string),
        agent_id,
        token,
        // Spawn-tree fields default to "root pane the human opened"; the ctl
        // spawn handler overrides role/parent/depth for a ctl-created worker.
        role: None,
        parent: None,
        depth: 0,
        can_spawn: true,
        shared: false,
        painted: false,
        mouse_wanted: false,
        paste_wanted: false,
        argv: command.to_vec(),
        worktree: None,
        deny: deny.to_vec(),
        mode,
        // The fleet launcher marks a kickoff after spawn; nothing else has one.
        kickoff: false,
        norms: extra_norms.map(str::to_string),
        context_env: atrium::context::restorable_env(extra_env),
        placeholder: false,
        held_for: None,
    })
}

/// Does this pane launch under a trust posture: a vendor atrium maps trust
/// flags for, at any mode but `Off`. The one definition, shared by the trust
/// flags ([`agent_args`]) and claude's folder-trust pre-accept, so the two
/// cannot drift.
fn is_trusted_launch(title: &str, mode: atrium::ctl::TrustMode) -> bool {
    let is_claude = atrium::bind::is_claude_stem(title);
    let is_codex = atrium::vendors::vendor_for_stem(title) == Some(agsess::Vendor::Codex);
    (is_claude || is_codex) && mode != atrium::ctl::TrustMode::Off
}

/// What a codex pane's sandbox is opened to beyond its posture: the control
/// socket its commands may reach ([`codex_ctl_socket`]), its git dirs
/// ([`atrium::vendors::codex_git_rules`]) and its `codex` block, the
/// session's under its own ([`atrium::vendors::perms::CodexPerms`]).
pub(crate) struct CodexOpen<'a> {
    pub(crate) ctl: Option<&'a str>,
    pub(crate) fs: &'a [atrium::vendors::CodexFsRule],
    pub(crate) perms: &'a atrium::vendors::perms::CodexPerms,
}

/// The agent's launch argv before the session id: `command` plus the trust
/// flags for `mode`, the deny list and the folded system prompt, each for the
/// vendors that take them. `codex` is what a codex pane's sandbox is opened
/// to beyond its posture ([`CodexOpen`]).
fn agent_args(
    command: &[String],
    title: &str,
    mode: atrium::ctl::TrustMode,
    deny: &[String],
    extra_norms: Option<&str>,
    codex: CodexOpen<'_>,
) -> Vec<String> {
    // Permission posture for an agent pane (never a shell pane):
    //   Edits (`--trust`)          → `--permission-mode acceptEdits` + a safe
    //                                dev-command allowlist; dangerous commands
    //                                still prompt, visibly, in the pane.
    //   Auto (`automode`)          → `--permission-mode auto` (claude's auto mode:
    //                                hands-off edits + commands, its own guardrails).
    //   Skip (`skip`)              → `--dangerously-skip-permissions` (full bypass;
    //                                the human confirmed it at launch).
    //   Plan (`plan`)              → `--permission-mode plan` (read-only).
    // `mode` is the *effective* mode for this pane: the session policy for the
    // panes atrium opens itself, or — for a ctl spawn — the per-spawn `--mode` after
    // the operator-elevate / worker-cap governance in `apply_ctl`.
    // `--session-id`, `--append-system-prompt`, and the ~/.claude.json folder-trust
    // gate (`ensure_folder_trust`) are all Claude Code CLI specifics — injecting them into another
    // vendor would break its launch — so the narrow `is_claude` test gates them.
    // The **trust posture** now maps per vendor: claude gets its `--permission-mode`
    // flags, codex gets its own `--ask-for-approval`/`--sandbox` flags (§`--trust`
    // is vendor-aware). Any other agent still launches with its command untouched.
    // The broad `is_agent_stem` continues to govern vendor-neutral treatment like
    // the identity-env decision (`wants_env`, in `spawn_pane_full`).
    let is_claude = atrium::bind::is_claude_stem(title);
    let is_codex = atrium::vendors::vendor_for_stem(title) == Some(agsess::Vendor::Codex);
    let trusted_launch = is_trusted_launch(title, mode);
    let mut base: Vec<String> = if trusted_launch {
        let mut v = command.to_vec();
        if is_claude {
            match mode {
                atrium::ctl::TrustMode::Edits => {
                    v.extend(atrium::trust::accept_edits_args(
                        &atrium::trust::extra_allow_from_env(),
                    ));
                }
                atrium::ctl::TrustMode::Auto => {
                    v.push("--permission-mode".to_string());
                    v.push("auto".to_string());
                }
                atrium::ctl::TrustMode::Skip => {
                    v.push(atrium::ctl::SKIP_PERMISSIONS_FLAG.to_string());
                }
                atrium::ctl::TrustMode::Plan => {
                    v.push("--permission-mode".to_string());
                    v.push("plan".to_string());
                }
                atrium::ctl::TrustMode::Off => unreachable!("trusted_launch implies not Off"),
            }
        } else if is_codex {
            // codex's approval/sandbox flags — its analog of the above. Guarded by
            // `is_codex` (not a bare `else`) so that if the claude/codex stem sets
            // ever overlap or a third vendor is added, codex flags reach ONLY a
            // codex pane — never silently some other agent's command.
            v.extend(atrium::trust::codex_args(
                mode,
                codex.ctl,
                codex.fs,
                codex.perms,
            ));
        }
        v
    } else {
        command.to_vec()
    };
    // Every claude pane, at every trust posture, carries the deny list: the
    // built-in fail-safes, the session's rules (so a ctl-spawned worker is held to
    // the fleet's rules too) and the agent's own. Appended after the trust flags
    // and before the folded system prompt, which terminates the variadic list —
    // the same placement `--allowedTools` relies on.
    if is_claude {
        base.extend(claude_deny_args(
            &atrium::trust::session_deny(),
            &atrium::modstate::session_subagents().0,
            deny,
        ));
    }
    // When the ctl channel is live, teach every agent pane — the initial one and
    // ctl-spawned workers alike — to delegate through `atrium ctl` (visible panes)
    // instead of its own invisible Task/background-agents tool. This is the
    // dependable layer: it is always in the agent's context (via
    // `--append-system-prompt`), so reliable delegation no longer hinges on a
    // skill happening to surface. Appended after any trust flags so it terminates
    // the `--allowedTools` list cleanly rather than being read as one of its values.
    // Combine any worktree-specific norms with the ctl directive into a SINGLE
    // --append-system-prompt block via combine_system_prompt. Claude is last-wins
    // on this flag — two separate pushes silently drop the first. codex gets the
    // same block as its one `-c developer_instructions`, also last-wins.
    if is_claude || is_codex {
        // The directive names the agent's own kind as the teammate to spawn:
        // a codex lead is told `-- codex` and codex's own flags to leave out.
        let directive;
        let ctl = if CTL_ADDRESS.get().is_some() {
            let vendor = if is_codex {
                agsess::Vendor::Codex
            } else {
                agsess::Vendor::ClaudeCode
            };
            directive = atrium::ctl::agent_ctl_directive(vendor);
            Some(directive.as_str())
        } else {
            None
        };
        // Folded, not pushed: a fleet agent's own prompt is already in `base`.
        let block = combine_system_prompt(extra_norms, ctl);
        base = if is_claude {
            fold_system_prompt(base, block.as_deref())
        } else {
            fold_codex_instructions(base, block.as_deref())
        };
    }
    base
}

/// Pre-accept the agent's *folder-trust* dialog for the pane's working
/// directory (`cwd`, else atrium's) — a separate gate the permission posture
/// does NOT cover. claude keeps it per-dir in ~/.claude.json
/// ([`atrium::trust::ensure_trusted_in`]); codex in ~/.codex/config.toml
/// ([`atrium::trust::ensure_codex_trusted`]). Without this a trusted launch in
/// an untrusted folder still blocks on "trust this folder?".
///
/// The caller decides *when*: only for an agent pane whose mode is not `Off`
/// (any trusted posture, Plan and Auto included). This sets only the trust bit,
/// only for this one directory; a parse/IO problem is flashed and the pane
/// spawns anyway.
fn ensure_folder_trust(
    cwd: Option<&str>,
    title: &str,
    is_codex: bool,
    flash: &mut Option<(String, Instant)>,
) {
    let dir = cwd
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let done = if is_codex {
        atrium::trust::ensure_codex_trusted(&dir)
    } else {
        // An aliased claude with its own config dir keeps its trust map there.
        let config_dir = atrium::bind::alias_config_dir(title);
        atrium::trust::ensure_trusted_in(config_dir, &dir)
    };
    if let Err(e) = done {
        crate::run_loop::note_flash(flash, format!("folder-trust: {e}"));
    }
}

/// Windows: a sandboxed codex pane runs its commands through `pwsh` when one is
/// on PATH, and its restricted token cannot start the Microsoft Store build of
/// it (`CreateProcessAsUserW` fails with `Access is denied`), so every command
/// the agent runs fails before it starts, `atrium ctl` included. Nothing in the
/// pane can fix that, so the bar says what will: a non-packaged PowerShell 7
/// ahead of the Store one on PATH, or no sandbox (`skip`). Resolved the way the
/// launch is (PATH x PATHEXT), so the warning names the `pwsh` codex will find.
#[cfg(windows)]
fn warn_store_pwsh(mode: atrium::ctl::TrustMode, flash: &mut Option<(String, Instant)>) {
    if mode == atrium::ctl::TrustMode::Skip || mode == atrium::ctl::TrustMode::Off {
        return;
    }
    let resolved = effective_command(&["pwsh".to_string()]);
    let path = std::path::Path::new(&resolved[0]);
    if atrium::vendors::is_store_pwsh(Some(path)) {
        crate::run_loop::note_flash(
            flash,
            "codex's sandbox can't start the Store PowerShell (pwsh in WindowsApps): \
             its commands will fail; install PowerShell 7 (winget install \
             Microsoft.PowerShell) ahead of it, or spawn codex with --mode skip"
                .to_string(),
        );
    }
}

/// Does this codex take `--no-daemon`? Asked once per program per session, of
/// its own `--help` (resolved the way the launch will be, shims included). A
/// codex that cannot answer in 2s counts as not having it: the launch then runs
/// as written, which is what every codex did before.
fn codex_has_no_daemon(program: &str) -> bool {
    codex_probe(program, &["--help"], |out| {
        out.contains(atrium::vendors::CODEX_NO_DAEMON)
    })
}

/// Does this codex take `--dangerously-bypass-hook-trust`
/// ([`atrium::vendors::codex_hooks_unreviewed`])? Asked of its `--help` like
/// [`codex_has_no_daemon`], and cached with it. The fleet preflight asks too,
/// so the banner can say what the launch will do.
pub(crate) fn codex_has_bypass_hook_trust(program: &str) -> bool {
    codex_probe(program, &["--help"], |out| {
        out.contains(atrium::vendors::CODEX_BYPASS_HOOK_TRUST)
    })
}

/// Does this codex have the network proxy that enforces a profile's network
/// rules ([`atrium::vendors::codex_ctl_sandbox`])? Asked, like
/// [`codex_has_no_daemon`], of its own `codex features list`: a row that starts
/// with the feature's name. A codex without it keeps the plain `--sandbox`.
/// Windows never asks: its pipe admits the sandbox as is ([`codex_ctl_socket`]).
#[cfg_attr(
    windows,
    allow(
        dead_code,
        reason = "only the unix spawn arm asks; Windows admits the sandbox as is"
    )
)]
fn codex_has_network_proxy(program: &str) -> bool {
    codex_probe(program, &["features", "list"], |out| {
        out.lines()
            .any(|l| l.split_whitespace().next() == Some(atrium::vendors::CODEX_NETWORK_PROXY))
    })
}

/// The control socket a sandboxed codex pane should be let reach, or `None`
/// (with the reason on the bar) when this codex or platform can't be opened to
/// it. On unix `addr` is the socket's path and the network proxy enforces the
/// allowance.
#[cfg(unix)]
fn codex_ctl_socket<'a>(
    program: &str,
    addr: &'a str,
    flash: &mut Option<(String, Instant)>,
) -> Option<&'a str> {
    if codex_has_network_proxy(program) {
        return Some(addr);
    }
    crate::run_loop::note_flash(
        flash,
        "codex has no network_proxy feature: its sandbox blocks atrium ctl in this \
         pane (update codex, or spawn it with --mode skip)"
            .to_string(),
    );
    None
}

/// Windows: nothing to let through. codex's sandbox there is a restricted
/// token, not a network filter, and a named pipe is not network to it; what
/// kept a sandboxed `atrium ctl` out was the pipe's own DACL, which the
/// listener now opens to this logon session (`ipc::sys_windows`). The pane
/// keeps its plain `--sandbox`, and ctl works from it.
#[cfg(windows)]
fn codex_ctl_socket<'a>(
    _program: &str,
    _addr: &'a str,
    _flash: &mut Option<(String, Instant)>,
) -> Option<&'a str> {
    None
}

/// Run `program args…` once per program and args per session, capped at 2s,
/// cache its stdout, and answer what `has` says of it. The output is what is
/// cached, not the answer: two questions of the same `--help` (the daemon
/// flag, the hooks flag) share one run and each get their own answer. No
/// answer in time, or no program, counts as `false`.
fn codex_probe(program: &str, args: &[&str], has: impl Fn(&str) -> bool) -> bool {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    let key = format!("{program}\0{}", args.join(" "));
    if let Some(known) = seen.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return known.as_deref().is_some_and(&has);
    }
    let mut cmd = vec![program.to_string()];
    cmd.extend(args.iter().map(|a| a.to_string()));
    let argv = effective_command(&cmd);
    let output = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()
        .and_then(|mut child| {
            let by = Instant::now() + std::time::Duration::from_secs(2);
            while matches!(child.try_wait(), Ok(None)) {
                if Instant::now() >= by {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let mut out = String::new();
            std::io::Read::read_to_string(child.stdout.as_mut()?, &mut out).ok()?;
            Some(out)
        });
    let known = output.as_deref().is_some_and(&has);
    seen.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, output);
    known
}

/// Append the exact command a pane launches to `ATRIUM_SPAWN_LOG`, when set.
fn log_spawn(title: &str, effective: &[String]) {
    // Opt-in spawn diagnostic: `ATRIUM_SPAWN_LOG=<file>` appends the exact command
    // (post trust-flags, post shim) atrium launches for each pane, so a "why isn't
    // this pane in the mode I expected" question is answered by data, not guesses.
    if let Ok(path) = std::env::var("ATRIUM_SPAWN_LOG") {
        if !path.is_empty() {
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                let _ = writeln!(f, "[{title}] {}", effective.join(" "));
            }
        }
    }
}

/// The pane's non-secret environment, its ctl capability token (if OS entropy
/// allowed one) and the capped cgroup it joins once spawned.
fn pane_env(
    agent_id: AgentId,
    extra_env: &[(String, String)],
) -> (
    Vec<(String, String)>,
    Option<String>,
    Option<&'static atrium::cgroup::PaneCgroup>,
) {
    // ctl env (non-secret): when the control channel is on, every pane learns
    // the endpoint (`ATRIUM_CTL`) and its own id (`ATRIUM_PANE`). This is the base
    // env; identity secrets (if any) are merged on top for this one spawn.
    // A per-pane capability token: 32 bytes of OS CSPRNG entropy (hex), so a
    // sibling pane cannot guess or brute-force it. Injected as ATRIUM_TOKEN and
    // stored on the pane; the ctl server authenticates a request by matching it.
    // Peer-credential binding at the ipc layer (same-user endpoint) is the second
    // gate underneath this token — see `ipc.rs`.
    // No token means OS entropy failed. Fail CLOSED: this pane gets no ctl
    // environment at all, so it simply has no control-plane access. The old
    // behaviour minted a guessable token from non-crypto ids and injected it
    // anyway, which is strictly worse — a sibling pane could then forge it.
    // `\r\n` because atrium is in raw mode here.
    let token = atrium::uid::token();
    if token.is_none() {
        eprint!(
            "atrium: warning: OS entropy unavailable; this pane is starting WITHOUT \
             ctl access rather than with a guessable capability token\r\n"
        );
    }
    let pane_id = agent_id.to_string();
    // The session compile pool, created on the first spawn if the fleet path
    // hasn't already sized it.
    let build_pool = atrium::buildpool::init(None).map(|p| p.makeflags());
    // Linux: take the panes' capped cgroup BEFORE the first pane exists — a pane
    // inherits atrium's cgroup, and atrium can only take one it's alone in.
    let pane_cgroup = atrium::cgroup::session();
    let mut base_env = pane_base_env(
        atrium::orphan::session_key().as_ref(),
        match (CTL_ADDRESS.get(), token.as_ref()) {
            (Some(addr), Some(tok)) => Some((addr.as_str(), pane_id.as_str(), tok.as_str())),
            _ => None,
        },
        build_pool.as_deref(),
    );
    base_env.extend_from_slice(extra_env);
    (base_env, token, pane_cgroup)
}

/// The `--disallowedTools` a claude pane is launched with: the built-in
/// fail-safes and the session's rules, the agent's own, and under a `deny`
/// subagent policy the subagent tool itself
/// (`atrium::modstate::subagent_deny`). That last one is a rule Claude Code
/// enforces: the mod's refusal of the tool is only as good as the mod, and a
/// pane's mod can fail.
pub(crate) fn claude_deny_args(
    session: &[String],
    subagents: &str,
    agent: &[String],
) -> Vec<String> {
    let mut session = session.to_vec();
    session.extend(
        atrium::modstate::subagent_deny(subagents)
            .iter()
            .map(|t| t.to_string()),
    );
    atrium::trust::deny_args(&session, agent)
}

/// What `claude --version` prints (its first line), asked once per session
/// like the flags below and shared with the teammate-mode gate's run. The mod's
/// breaker keys its record on it (`atrium::modfiles::TripRecord`). `None` when
/// the program gave no answer in time.
pub(crate) fn claude_version(program: &str) -> Option<String> {
    let seen = std::cell::RefCell::new(None);
    codex_probe(program, &["--version"], |out| {
        *seen.borrow_mut() = out.lines().next().map(|l| l.trim().to_string());
        true
    });
    seen.into_inner().filter(|v| !v.is_empty())
}

/// Does this claude take `--settings`? Asked of its `--help` once per session,
/// like the codex flags.
pub(crate) fn claude_has_settings_flag(program: &str) -> bool {
    codex_probe(program, &["--help"], |out| out.contains("--settings"))
}

/// Does this claude take `--teammate-mode`? The option is hidden from
/// `--help` (2.1.289 defines it with `hideHelp()`), so the answer is its
/// version: 2.1.50 or newer, with the `--help` text as a fallback should the
/// option ever be listed. Both probes are cached per session.
pub(crate) fn claude_has_teammate_mode_flag(program: &str) -> bool {
    codex_probe(program, &["--version"], |out| {
        atrium::tmux_shim::version_at_least(out, atrium::tmux_shim::TEAMMATE_MODE_SINCE)
    }) || codex_probe(program, &["--help"], |out| {
        out.contains(atrium::tmux_shim::TEAMMATE_MODE_FLAG)
    })
}

/// atrium's status-hooks file, written once per process on the first claude
/// spawn of a ctl session (`atrium::status_hooks::ensure`); `None` when it
/// cannot be written, in which case the pane gets no `--settings` and its
/// status comes from agsess as before.
fn status_hooks_path() -> Option<std::path::PathBuf> {
    static HOOKS: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    HOOKS
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            let root = atrium::session_store::state_root()?;
            atrium::status_hooks::ensure(&exe, &root).ok()
        })
        .clone()
}

/// The tmux shim's path, placed once per process on the first claude spawn of
/// a ctl session (`atrium::tmux_shim::ensure`). `None` when it cannot be
/// placed (no state root, an unwritable directory): the pane then gets no
/// `TMUX` at all rather than one that points at nothing.
fn tmux_shim_path() -> Option<std::path::PathBuf> {
    static SHIM: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    SHIM.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let root = atrium::session_store::state_root()?;
        atrium::tmux_shim::ensure(&exe, &root).ok()
    })
    .clone()
}

/// Merge the identity `name`'s resolved credentials over `base_env` for one
/// spawn; a name that fails to resolve is flashed and left out.
fn identity_env(
    name: &str,
    base_env: &[(String, String)],
    flash: &mut Option<(String, Instant)>,
) -> Vec<(String, String)> {
    // An identity may be a comma-separated list (`work,hf`) so one agent gets
    // several keys at once — each resolves to its own env var(s) and they are
    // merged. A later entry that maps to the same var wins. The resolved env
    // holds secret values: merged with the (non-secret) ctl base env for this
    // one spawn, then dropped — never formatted, logged, or stored.
    let mut merged = base_env.to_vec();
    let mut failed: Vec<String> = Vec::new();
    for part in name.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        match akey::resolve(part) {
            Ok(env) => merged.extend(env),
            // Names only in the message (akey's error carries the typed name,
            // never a secret); one bad name doesn't sink the others.
            Err(_) => failed.push(part.to_string()),
        }
    }
    if !failed.is_empty() {
        crate::run_loop::note_flash(
            flash,
            format!(
                "identity {:?} unresolved — running without {}",
                failed.join(","),
                if merged.len() == base_env.len() {
                    "credentials"
                } else {
                    "those"
                }
            ),
        );
    }
    merged
}

/// The **names** of the variables the identity `name` sets, and nothing of
/// their values: what a teammate launch must leave out of its "dropped and
/// different" comparison. The resolved values are credentials; they are
/// dropped here, in this function, and never compared with anything a
/// request carried. A name that does not resolve gives nothing; the spawn is
/// what reports that.
pub(crate) fn identity_names(name: &str) -> Vec<String> {
    name.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter_map(|part| akey::resolve(part).ok())
        .flatten()
        .map(|(var, _secret)| var)
        .collect()
}

/// Start `effective` on a `r x c` pty with `env` in `cwd`.
fn start_pty(
    effective: &[String],
    r: u16,
    c: u16,
    env: &[(String, String)],
    cwd: Option<&str>,
) -> std::io::Result<pty::Pty> {
    // Windows: the pane is created SUSPENDED and joins the session job before it
    // runs a single instruction. Assigned after an ordinary spawn, anything it
    // started first — `claude.cmd` is a cmd.exe that starts node at once — would
    // sit outside the job for good: outside the memory ceiling, and not killed
    // with atrium. The job is also session-wide now, so a fleet's panes, which
    // spawn before the run loop, are enrolled here like every other pane.
    #[cfg(windows)]
    let spawn = pty::Pty::spawn_suspended;
    #[cfg(not(windows))]
    let spawn = pty::Pty::spawn_full;
    let argrefs: Vec<&str> = effective[1..].iter().map(String::as_str).collect();
    let pty = spawn(&effective[0], &argrefs, r, c, env, cwd)?;
    #[cfg(windows)]
    let pty = {
        // A failed assign degrades to a pane outside the job (as before, R1),
        // never a refused pane. A failed resume would leave a pane that never
        // starts, so that one is fatal for this spawn.
        let mut pty = pty;
        atrium::reap::SessionJob::session().assign(pty.pid());
        if let Err(e) = pty.resume() {
            let _ = pty.kill();
            return Err(e);
        }
        pty
    };
    Ok(pty)
}

/// Strip embedded newlines from a shell-arg before it is forwarded through a
/// `cmd /C` shim.  `cmd.exe` builds the command line by concatenating all argv
/// tokens and then parses that string line-by-line, so a bare `\n` acts as a
/// line delimiter and silently drops every token that follows it — that is how
/// `--permission-mode auto` and `--session-id` vanished from fleet panes that
/// received a multi-line kickoff prompt in r8.
///
/// `CreateProcessW` and POSIX `exec` pass argv literally, so they must NOT use
/// this sanitization (a multi-line prompt is valid and meaningful there).
pub(crate) fn sanitize_shim_arg(s: &str) -> String {
    // Collapse CRLF first so it counts as one space, then lone CR and LF.
    s.replace("\r\n", " ").replace(['\r', '\n'], " ")
}

/// The argv atrium spawns for `command` given where it `resolved` on PATH.
///
/// A resolved `.cmd`/`.bat` shim (npm-installed CLIs, Claude Code included) is
/// spawned directly: `pty` runs batch targets under `cmd.exe /c` with cmd-safe
/// argument encoding (`pty::cmdline`), so `&`, `|`, `%` and quotes in a prompt,
/// branch name or fleet arg arrive intact. Newlines are the one thing cmd.exe
/// cannot carry, so shim args still collapse them ([`sanitize_shim_arg`]).
/// Other resolved programs get their full path; an unresolved command is left
/// for the spawn to report.
pub(crate) fn assemble_command(
    command: &[String],
    resolved: Option<std::path::PathBuf>,
) -> Vec<String> {
    match resolved {
        Some(path) => {
            let shim = atrium::resolve::needs_shell(&path);
            let mut v = vec![path.to_string_lossy().into_owned()];
            v.extend(command[1..].iter().map(|a| {
                if shim {
                    sanitize_shim_arg(a)
                } else {
                    a.clone()
                }
            }));
            v
        }
        None => command.to_vec(),
    }
}

/// On Windows, resolve the command the way the shell would (PATH x PATHEXT);
/// see [`assemble_command`] for what is spawned.
#[cfg(windows)]
pub(crate) fn effective_command(command: &[String]) -> Vec<String> {
    use atrium::resolve;
    let dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let exts: Vec<String> = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
        .split(';')
        .filter(|e| !e.is_empty())
        .map(str::to_string)
        .collect();
    assemble_command(command, resolve::resolve(&command[0], &dirs, &exts))
}

/// Off Windows there is no PATH/PATHEXT resolution or batch shim: the command is
/// spawned as given (the same unresolved branch of [`assemble_command`]).
#[cfg(not(windows))]
pub(crate) fn effective_command(command: &[String]) -> Vec<String> {
    assemble_command(command, None)
}

#[cfg(test)]
mod tests;
