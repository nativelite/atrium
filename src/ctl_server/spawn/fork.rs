//! `ctl spawn --fork-of`: a worker that starts on a copy of another pane's
//! conversation.

use super::super::dispatch::{scope_denied, CtlSession};
use super::super::panes::{ctl_candidates, is_claude_pane, pane_by_agent, pane_by_agent_mut};
use super::super::sends::{queue_send, SendOrigin, SentBy};
use crate::*;
use atrium::ctl;

/// The pane a fork copies.
#[derive(Debug)]
pub(super) struct Source {
    session: String,
    argv: Vec<String>,
    /// Said in the spawn's reply when the source is too large to save much.
    pub(super) warning: Option<String>,
}

/// The pane `target` names, if `caller` may fork it: the reach of `ctl send`,
/// a live claude pane, with a known session id.
pub(super) fn source(
    windows: &[Window],
    world: &atrium::vendors::AgentState,
    target: &str,
    caller: Option<AgentId>,
    privileged: bool,
) -> Result<Source, ctl::Reply> {
    let id = ctl::resolve_target(target, &ctl_candidates(windows))
        .map_err(|e| ctl::reply_err(&format!("--fork-of: {e}")))?;
    if let Some(deny) = scope_denied(windows, caller, privileged, id) {
        return Err(deny);
    }
    let refuse = |why: &str| ctl::reply_err(&format!("--fork-of: pane {id} {why}"));
    let pane = pane_by_agent(windows, id)
        .filter(|p| !p.exited)
        .ok_or_else(|| refuse("has exited"))?;
    if !is_claude_pane(pane) {
        return Err(refuse("is not a claude pane"));
    }
    if !pane.shared {
        return Err(refuse(
            "is not shared: its forks would take its role for their own. Start it with \
             `spawn --shared`, or \"shared\": true in the fleet file",
        ));
    }
    let session = pane
        .session_id
        .clone()
        .ok_or_else(|| refuse("has no known session id"))?;
    let warning = world
        .context_tokens_for(Some(&session))
        .and_then(atrium::cost::large_source)
        .map(|why| format!("warning: pane {id} {why}"));
    Ok(Source {
        session,
        argv: pane.argv.clone(),
        warning,
    })
}

/// The value the last `flag value` or `flag=value` in `argv` gives.
fn flag_value<'a>(argv: &'a [String], flag: &str) -> Option<&'a str> {
    let mut found = None;
    for (i, a) in argv.iter().enumerate().skip(1) {
        if a == flag {
            found = argv.get(i + 1).map(String::as_str);
        } else if let Some(v) = a.strip_prefix(flag).and_then(|r| r.strip_prefix('=')) {
            found = Some(v);
        }
    }
    found
}

/// claude flags that take the next word as their value.
const CLAUDE_VALUE_FLAGS: &[&str] = &[
    "--model",
    "--effort",
    "--fallback-model",
    "--settings",
    "--setting-sources",
    "--managed-settings",
    "--system-prompt",
    "--system-prompt-file",
    "--append-system-prompt",
    "--append-system-prompt-file",
    "--permission-mode",
    "--permission-prompt-tool",
    "--output-format",
    "--input-format",
    "--json-schema",
    "--session-id",
    "--agent",
    "--agents",
    "--max-turns",
    "--max-budget-usd",
    "--name",
    "--plugin-url",
    "--project-config-root",
    "--proactivity",
    "--teammate-mode",
    "--agent-id",
    "--agent-name",
    "--agent-type",
    "--agent-color",
    "--team-name",
    "--parent-session-id",
    "--lead-verify-key",
];

/// claude flags that take every word up to the next flag.
const CLAUDE_LIST_FLAGS: &[&str] = &[
    "--add-dir",
    "--mcp-config",
    "--allowedTools",
    "--allowed-tools",
    "--disallowedTools",
    "--disallowed-tools",
    "--tools",
    "--betas",
    "--plugin-dir",
    "--plugin-dir-no-mcp",
];

/// What atrium appends to a fork's command, or why the command is refused.
/// `argv` is the vetted command. Pure.
pub(super) fn added_args(argv: &[String], source: &Source) -> Result<Vec<String>, String> {
    let program = argv.first().map(String::as_str).unwrap_or_default();
    if !atrium::bind::is_claude_stem(&atrium::bind::command_stem(program)) {
        return Err(format!("--fork-of runs claude, not {program:?}"));
    }
    if atrium::bind::has_user_session_arg(&argv[1..]) {
        return Err(
            "--fork-of picks the session itself: drop --resume, -r, --continue or -c".to_string(),
        );
    }
    // A positional argument is the agent's first prompt, and a fork's first
    // input has to be its identity. Read the line as claude does: a flag's
    // value is not a prompt, and a list flag takes every word up to the next
    // flag.
    let mut rest = argv[1..].iter().peekable();
    while let Some(a) = rest.next() {
        if a.contains('=') && a.starts_with("--") {
            continue;
        }
        if CLAUDE_LIST_FLAGS.contains(&a.as_str()) {
            while rest.next_if(|w| !w.starts_with('-')).is_some() {}
        } else if CLAUDE_VALUE_FLAGS.contains(&a.as_str()) {
            rest.next();
        } else if !a.starts_with('-') {
            return Err(
                "--fork-of takes no prompt on the command line: send the task with `ctl send`"
                    .to_string(),
            );
        }
    }
    // The cache is shared only within one model.
    let mut added = Vec::new();
    for flag in ["--model", "--effort"] {
        let theirs = flag_value(&source.argv, flag);
        match (flag_value(argv, flag), theirs) {
            (Some(ours), Some(theirs)) if flag == "--model" && ours != theirs => {
                return Err(format!(
                    "--fork-of: --model {ours:?} differs from the source's {theirs:?}; \
                     a fork shares its cache only on the same model"
                ));
            }
            (None, Some(theirs)) => added.extend([flag.to_string(), theirs.to_string()]),
            _ => {}
        }
    }
    added.extend([
        "--resume".to_string(),
        source.session.clone(),
        "--fork-session".to_string(),
    ]);
    Ok(added)
}

/// Where a fork stands: its worktree's name and branch when it has one, and
/// its directory.
struct Place<'a> {
    worktree: Option<(&'a str, &'a str)>,
    dir: &'a str,
}

/// A fork's first input. Pure.
fn identity_text(
    id: AgentId,
    role: Option<&str>,
    place: &Place<'_>,
    spawner: &str,
    can_spawn: bool,
) -> String {
    let role = role.map(|r| format!(", role {r}")).unwrap_or_default();
    let dir = place.dir;
    // A fork keeps its source's system prompt, so the worktree norms atrium
    // passes on the command line do not reach it.
    let commit = if place.worktree.is_some() {
        " Do not cd out of this worktree, and commit only on its branch."
    } else {
        ""
    };
    let spawn = if can_spawn { "may" } else { "may not" };
    let at = match place.worktree {
        Some((name, branch)) => format!("in git worktree {name} at {dir} on branch {branch}"),
        None => format!("working in directory {dir}"),
    };
    format!(
        "You are now pane {id}{role}, {at}. This is your current directory. You were spawned by \
         {spawner}. This conversation was forked from another session: paths and identity from \
         earlier in it belong to that session, and you must not edit those paths. You {spawn} \
         spawn teammates.{commit} Wait for your task."
    )
}

/// Queue the new pane `id` its identity, ahead of anything else: this runs
/// within the spawn request, before any other can name the pane. When it
/// cannot be queued the pane is killed.
pub(super) fn introduce(
    cx: &mut CtlSession<'_>,
    id: AgentId,
    caller: Option<AgentId>,
    operator: Option<&str>,
) -> Result<(), String> {
    let spawner = match (operator, caller.and_then(|c| pane_by_agent(cx.windows, c))) {
        (Some(label), _) => label.to_string(),
        (None, Some(p)) => match p.role.as_deref() {
            Some(role) => format!("pane {} (role {role})", p.agent_id),
            None => format!("pane {}", p.agent_id),
        },
        (None, None) => "atrium".to_string(),
    };
    let pane = pane_by_agent(cx.windows, id).ok_or("the new pane is gone")?;
    let dir = pane.cwd.clone().unwrap_or_else(|| {
        std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_else(|_| ".".to_string())
    });
    // A worktree that was already there may be on another branch than a new
    // one would be, so ask git.
    let branch = pane.worktree.as_ref().map(|_| {
        atrium::worktree::branch_of(std::path::Path::new(&dir))
            .unwrap_or_else(|_| "(unknown)".to_string())
    });
    let place = Place {
        worktree: pane.worktree.as_deref().zip(branch.as_deref()),
        dir: &dir,
    };
    let text = identity_text(id, pane.role.as_deref(), &place, &spawner, pane.can_spawn);
    let by = SentBy {
        pane: caller,
        operator: operator.map(str::to_string),
    };
    // Held to an operator's text rule at any trust: a role or a path with a
    // control character in it would be typed as keys.
    let queued = ctl::vet_send_text(&text, ctl::TextFrom::Operator, ctl::TrustMode::Plan)
        .map_err(str::to_string)
        .and_then(|text| {
            let text = ctl::with_send_header(ctl::Sender::Atrium, &text);
            queue_send(cx.pending, id, text, SendOrigin::Ctl, by)
                .then_some(())
                .ok_or_else(|| "its queue is full".to_string())
        });
    queued.map_err(|why| {
        // Marked dead; the run loop's reap step drops it, as for `kill`.
        if let Some(p) = pane_by_agent_mut(cx.windows, id) {
            let _ = p.pty.kill();
            p.exited = true;
        }
        format!("the fork could not be told who it is, so it was stopped: {why}")
    })
}

#[cfg(test)]
mod tests;
