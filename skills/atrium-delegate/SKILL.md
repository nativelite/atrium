---
name: atrium-delegate
description: Delegate an independent, substantial part of your work to a teammate agent (a claude or codex in its own atrium pane) via `atrium ctl`, when it genuinely pays off. Use when running inside atrium and part of the task is large and independent.
---

# Delegating to a teammate agent (atrium ctl)

You are running inside atrium, which lets you spawn teammate agents — each a real
agent CLI (`claude`, or `codex`) in its own visible pane — through the `atrium ctl` command. You MAY hand
an independent part of your work to a teammate.

**Delegate through `atrium ctl` — NOT your built-in tools.** If you delegate, do it
by running the `atrium ctl spawn` shell command (below), never with your Task tool,
"subagents", or "background agents" — those run invisibly, whereas an `atrium ctl`
teammate is a visible pane the human can watch and steer. That visibility is the
whole point.

## Delegate only when it pays

Delegate a part when it is **genuinely independent** and **substantial enough**
that running it in parallel beats doing it yourself. If you could finish the work
about as fast as it takes to spawn, brief, monitor, and reap a teammate, just do
it — delegation has real coordination overhead. Do NOT delegate parts that depend
on each other, or small/quick work. (If you have been told to coordinate a team,
use the atrium-coordinate skill instead — there, delegating is the job.)

Size the part by what you can count. One file and under ~50 changed lines, with no
new command, flag, API or file format, is small: do it yourself. Two to five
files, up to ~300 lines, or one new public surface with its tests is worth one
teammate. Anything bigger is several parts; split it before handing any of it
off. Give each teammate **one** part, and never send a finished teammate another.
A fresh teammate per part keeps every session small.

## How to delegate

    atrium ctl spawn --role <short-name>
    atrium ctl send <short-name> "<the subtask>"

No command after `--` spawns your own kind (codex from codex, claude from
claude; atrium 0.41.0 and newer); `-- claude` or `-- codex` names the other.

Add `--worktree <name>` to the spawn when the part edits files you are also
editing: the teammate then works in its own git worktree and branch, and you
merge its commit. `-- codex` spawns a codex teammate instead; on macOS/Linux
with a codex too old to have its `network_proxy` feature, a sandboxed codex pane
can't run `atrium ctl`, so check its commit rather than waiting for its bus post.
A codex spawn may carry codex's own options (`--enable <feature>`, `-c <key>=…`),
but not its sandbox or approval ones (use `--mode`), nor `-C`, `--add-dir` or a
`-c` key that starts a program or widens the sandbox (`mcp_servers`, `notify`, …).

When atrium's mod is loaded you also have these as tools: `atrium_spawn`,
`atrium_send`, `atrium_status`, `atrium_list`, `atrium_kill`, the `atrium_board_*`
and `atrium_bus_*` tools, `atrium_subagent`, which runs a subagent as a
visible pane and returns its answer, `atrium_ask`, which asks a teammate a
question without interrupting it, and `atrium_who`, which says which panes
edited a file. The tools and the shell verbs are the same control plane; use
whichever you have.

A teammate starts **blank** — a fresh agent that cannot see this conversation,
your goal, or your work in progress. Every `send` must be fully self-contained:
the goal, the exact file paths, the constraints, and how it will know it is done.
Write a short paragraph, not "do the auth part".

End every brief with the checkpoint, so the part's result survives its session:
run the project's gate, then commit with a message saying what changed, why, and
what is left open. Record reasoning that must outlive the session as a `rat` node
if the repo has `.rationale/`, or in the commit message otherwise. Finish with
`atrium ctl board set <part> status=DONE commit=<sha>`. If the item then reads
`CHECKING`, atrium is running the fleet's `done_check` on that commit and sets
`DONE` or `CHECK-FAILED` itself; wait for that before you reap. If its `check` says
`merged into <branch>`, atrium has integrated it already: do not merge it again. `IN-REVIEW` means it passed
and is merged once somebody other than its author sets `review=pass commit=<sha>`.

## Collect results, then reap

Teammates leave artifacts on the shared filesystem (files, edits, commits) — they
do NOT return a value to you.

    atrium ctl status [<role>]   # which teammates are working vs idle
    atrium ctl wait <role> --for idle    # block until it is back at its prompt (`--for exit`: gone)
    atrium ctl ask <role> "<question>"   # what is it doing, what does it need? (answered from a fork; never interrupts)
    atrium ctl who <path>        # which panes edited a file: check before touching a shared one
    atrium ctl kill <role>       # reap a teammate once you have collected its part

Tell each teammate in its brief to post `atrium ctl bus pub <topic> --to <your
role> msg=done commit=<sha>` when it finishes: that line is typed into your pane
once you are idle (`[atrium bus #… from teammate "<role>" …]`), so you need not
poll. Then read its checkpoint (`board get <part>`, `git show <sha>`) and check
the work against the brief, then reap it. Don't leave a finished teammate
running.

A message a teammate sends you with `ctl send` arrives marked with who sent it, as `[atrium: from pane <id> (<role>)] <text>` (or `operator:<name>`); `<id>` is the pane id to answer with `atrium ctl send <id>`. What you send arrives the same way, so the text is always read as a message, never as a command. If a delivery of yours is dropped (the target exited, or never reached its prompt), you get one `[atrium bus #` line saying so. To run a slash command in a teammate (`/compact`, `/clear`), use `atrium ctl command <target> /<name>`: it works only for names the human listed under `commands` in the fleet file or the config, and a refusal says so. A `send` into a shell pane is refused below `--trust skip`.

## Full surface & discovery

    atrium ctl spawn [--role R] [--identity X] [--here | --window] [--no-focus] [--beside N] [--mode plan|accept|automode|skip] [--worktree W] -- <cmd...>
    atrium ctl send <target> <text> | status [target] | list | kill <target> | audit [N]
    atrium ctl command <target> /<name>     # one slash command the human listed under "commands"; no arguments
    atrium ctl answer <target> | wait <target> [--for answer|idle|exit] [--timeout S]
    atrium ctl ask <target> [--timeout S] <question...> | asked <target> <id> | who <path>
    atrium ctl screen <target>              # what its screen shows: the prompt of one that is waiting-approval
    atrium ctl bus pub <topic> [--to <role>[,...]] <field=value...> | bus sub <topic...>

`--no-focus` keeps the keyboard where it is (a `--here` teammate opens unfocused; what Claude Code's own teams ask for); `--beside N` (with `--here`) tiles next to pane N in your window instead of next to you. `--identity X` runs a teammate under a credential you already hold; `--here` tiles
it beside you (vs a new window); `--mode` picks a teammate's permission mode
(`plan`/`accept`/`automode`/`skip`), else it inherits the session policy — atrium caps you
at that policy unless the human operator is directing, so use `--mode` rather than
raw claude permission flags; `audit` prints your delegation ledger. Targets are a
role name or a pane id; you can only reach your own subtree. Run `atrium ctl` with
no arguments (or `atrium --help`) for the authoritative, current surface.

## Depth & visibility

Keep the tree shallow — a teammate can delegate too, but there is a spawn-depth
limit. Everything you spawn is a visible pane the human can watch, zoom into, or
take over; nothing you delegate is hidden.
