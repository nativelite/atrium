# atrium

**tmux for coding agents.** A multi-agent terminal that runs your own CLIs, a
coding agent, a shell, in switchable, splittable panes with an **agent-aware**
status bar and borders, so a whole grid of agents stays legible at a glance.

Built entirely on the nativelite stack (`pty` + `rawterm` + `ansi` + `vterm` +
`agsess`): **zero third-party dependencies**, all the way down.

```
┌ 1:claude ─────────────────┐┌ 2:claude ? ───────────────┐
│ (focused: full fidelity)  ││ (its agent is waiting on   │
│                           ││  you, its border is yellow)│
└───────────────────────────┘└───────────────────────────┘
 atrium | 1:claude* | 2:claude? | 3:cmd- | 1 waiting | ^A c:win …
```

---

## Contents

- [Why atrium](#why-atrium)
- [Install](#install)
- [Quickstart](#quickstart)
- [Concepts: windows, panes, and the status chrome](#concepts)
- [Running many agents at once](#running-many-agents-at-once)
- [Coordinating agents: the control plane](#coordinating-agents-the-control-plane)
- [Reference](#reference): keys, commands, environment, config
- [Design and scope](#design-and-scope)
- [Development](#development)

For the full breakdown covering the complete `ctl` reference, the security model,
the architecture, and orphan reaping, see the [`docs/`](docs/) guide.

---

## Why atrium

Run more than one coding agent and the terminal falls apart: you lose track of
which agent is working, which is blocked waiting on you, and which finished ten
minutes ago. Tabs don't help; a backgrounded agent is invisible.

atrium gives every agent a **pane** and reads each one's **real status** (working
/ waiting on you / idle) straight from the agent's own session, so the chrome
tells you where to look. Then it lets one human, through a couple of coordinator
agents, drive a whole bench of workers, every one a visible, killable pane.

It does this with **no third-party code**: the pseudo-terminals, the VT parser,
the screen diffing, and the status reader are all nativelite crates.

## Install

```bash
cargo install atrium
```

That builds and installs the `atrium` command from crates.io. To build from a
local checkout instead:

```bash
git clone https://github.com/nativelite/atrium && cd atrium
cargo install --path .
```

Requires a recent stable Rust toolchain. Windows is the reference platform
(ConPTY); macOS and Linux run too (see [Design and scope](#design-and-scope)).

### Prerequisite: a linker

atrium has no third-party crates and no build script, but like every Rust
program it is linked by the platform's C toolchain, which `rustup` does not
install. Without one the build ends with ``linker `cc` not found`` (or
`link.exe` / `gcc` not found) after every crate compiled fine. Install it once:

| Platform | Install |
|---|---|
| Windows (default `-msvc` toolchain) | [Build Tools for Visual Studio](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the **Desktop development with C++** workload (what `rustup-init` asks for), then open a new terminal |
| Windows (`-gnu` toolchain) | MinGW-w64 `gcc` on `PATH` (for example `pacman -S mingw-w64-ucrt-x86_64-gcc` in MSYS2) |
| WSL / Ubuntu / Debian | `sudo apt install build-essential` |
| Fedora | `sudo dnf install gcc` |
| macOS | `xcode-select --install` |

The error names `cc` only on a Unix toolchain, so seeing it on a Windows
machine means the build ran inside WSL (install `build-essential` there), or a
`linker = "cc"` left in `~/.cargo/config.toml` or `RUSTFLAGS` overrides the
Windows default: remove it. `cargo install` keeps the failed build in a
temporary directory, so re-running it after the toolchain is in place starts
clean.

A build from a clone also needs the nativelite crates `Cargo.toml` names by
path (`../abus`, `../pty-rs`, …) checked out beside the atrium directory;
`cargo install atrium` from crates.io needs none of that.

### Set up the coordination skills

The control plane and fleets rely on three Claude Code skills that teach a hosted
`claude` how to use `atrium ctl`. **Without them, an agent does not know the
control plane exists**, so install them before running `--allow-ctl` sessions or
`atrium fleet up`. The easiest way is the nativelite marketplace:

```
/plugin marketplace add nativelite/marketplace
/plugin install atrium@nativelite
```

Or copy the skill folders by hand from this repo's [`skills/`](skills/):

```bash
cp -r skills/atrium-delegate skills/atrium-coordinate skills/atrium-fleet ~/.claude/skills/
# Windows: copy the three folders under skills\
#          into %USERPROFILE%\.claude\skills\
```

Codex reads the same marketplace and the same skill format:

```
codex plugin marketplace add nativelite/marketplace
codex plugin add atrium@nativelite
```

or copy the three folders into `~/.agents/skills/`. A codex pane also gets
atrium's ctl directive from atrium itself; how its sandbox reaches the control
plane is in [codex panes](docs/trust-and-security.md#codex-panes).

- **`atrium-delegate`**: an agent hands off a substantial *independent* piece of
  work when it genuinely pays, and does small or dependent work inline.
- **`atrium-coordinate`**: casts an agent as a coordinator that splits a task
  across a team, delegates every part, monitors, collects, and reaps.
- **`atrium-fleet`**: designs, configures and runs a saved `atrium.fleet.json` —
  the instruction layer for `atrium fleet up`, including what the resource
  budget and the preflight warnings mean.

Plain single-pane use (`atrium claude`) needs neither.

### Install the mod

atrium carries a small Claude Code plugin, **the mod**, inside its binary. It is
offered, never installed silently: the first start with a person at it asks
once, before the terminal is taken, `Install the atrium mod? [Y/n]`, after
saying what the mod is, what it gives, what it changes and where your answer
will be kept. Enter means yes and writes the mod's folder. Nothing of the mod is
written without a yes; the answer itself, yes or no, is kept: as `"mod": true`
or `"mod": false` in `config.json` (that one key and no other byte), or in
`mod.answer` beside it when there is no config file or it cannot be edited that
narrowly. atrium then does not ask again.

Nothing is asked, installed or recorded when nobody is there to see the
question: stdin or stderr is not a terminal, `ATRIUM_YES` is set, the fleet is
headless, or this atrium was started inside an atrium pane. Nor is anything
asked when `claude` is not on `PATH`, when a mod with atrium's marker is already
installed, or when the folder is yours to manage: `ATRIUM_MOD` names it, the
config's `"mod"` is an object (`{ "path": … }`), or the mod folder itself is a
git checkout. A config directory that merely sits inside a larger repository
(dotfiles) is asked like any other.

Once installed, every claude pane atrium spawns loads it, and the pane's status comes
from the engine itself instead of from a transcript inference: the yellow border
appears the instant a permission prompt does, a turn that ends on an API error
shows red, and the overview shows each agent's context fill and cost. The mod
also gives the model the control plane as typed `atrium_*` tools, tells it which
pane and item it is, refuses edits outside its item's files, and runs the
model's subagents as visible panes.

```bash
atrium mod install     # say yes: writes the folder and keeps the yes
atrium mod off         # say no: keeps the no, leaves the folder as it is
atrium mod status      # what is installed, the answer that is kept, whether panes will load it
```

What it changes: in atrium's claude panes the mod takes over Claude Code's
Agent tool, so a subagent the model starts is a pane you can watch (a fleet's
`subagents` key can say `native` or `deny`). If the mod fails it lets Claude
Code carry on; a refusal that atrium itself returned still stands. atrium
switches it off by itself if it stops answering or keeps failing. A pane
without the mod keeps the inferred status, and codex panes are untouched.

A yes also covers upgrades: a launch keeps the folder current with the atrium
that runs, and writes it again if it went missing, with one line saying so
(`atrium mod off` stops this). A `"mod": true` that was already in your config
counts as that yes. To decline later, run `atrium mod off` or set `"mod":
false` in `config.json` (or in one fleet): off and silent. Where nobody was
asked and no mod is installed, a launch that hosts claude with the control
plane on says so in one line and names `atrium mod install`. Details:
[mod/README.md](mod/README.md).

## Quickstart

```bash
atrium claude                   # every pane runs `claude`
atrium                          # every pane runs your shell (COMSPEC / $SHELL)
atrium claude --continue        # any command + args is hosted verbatim
atrium --identity work claude   # run the agent under the `work` credential
atrium -n 4 claude              # open four agent panes at once (a 2x2 grid)
```

Then drive it with the **`Ctrl+A`** prefix (press `Ctrl+A`, release, then a key):

| Key | Action |
| --- | --- |
| `c` | new window (runs the launch command) |
| `!` | new shell pane |
| `:` | command prompt: type any program (`wsl`, `pwsh`, `claude`) to open it in a new pane |
| `1`–`9` / `n` / `p` | switch / cycle windows |
| `"` / `%` | add a pane below / beside the focused one; the window re-tiles into a balanced grid each time (two → a plain split, three → a line, four → 2x2, six → 2x3), in the orientation the first key chose (`"` columns, `%` rows) |
| `h` `j` `k` `l` / arrows | move focus between tiles |
| `z` | zoom the focused pane to full-screen and back |
| `b` | the board + bus dashboard |
| `o` | the overview: a mission-control panel of the agent tree, colored by status |
| `a` | the activity log: a scrollable, time-ordered merge of bus, board, and agent actions |
| `?` | ask the focused agent what it is doing, what it needs and what blocks it; its mod answers from a fork of its own context, without interrupting it, and the reply opens as an overlay ([needs the mod](#install-the-mod)) |
| `m` | toggle mouse capture (off by default: native selection). On: click focuses a tile, drag selects text within that tile and copies it on release (OSC 52, plus the system clipboard on Windows), wheel scrolls |
| `x` / `q` | kill the focused pane / quit atrium (in an [attached headless session](#running-many-agents-at-once), `q` asks first: press it again) |
| `d` | detach, in a session opened with `atrium attach`: this terminal leaves and the session runs on |
| `Ctrl+A` | send a literal `Ctrl+A` through to the pane |

`n`, `p` and `o` also work as capitals, so Caps Lock does not stop you switching.

A pane whose process exits closes itself; when the last one exits, atrium exits.

> **Start flags** are atrium's own and go *before* the hosted command, so a flag
> meant for the agent is never eaten: `--identity <name>` / `-I` (a credential
> identity), `-n <N>` (N agent panes, N a positive multiple of 2), `--grid <R>x<C>`
> (explicit grid), `--allow-ctl` (the [control plane](#coordinating-agents-the-control-plane)),
> `--max-depth <N>` (spawn-recursion cap, default 6), `--trust <policy>` (hands-off posture).

Before agents can **coordinate or delegate** across panes (any `--allow-ctl`
session or `atrium fleet up`), install the coordination skills once: see
[Set up the coordination skills](#set-up-the-coordination-skills).

## Concepts

### Windows and panes

atrium has two levels:

- A **window** is a full-screen workspace. `Ctrl+A c` makes one; `1`–`9` / `n` / `p`
  switch between them.
- Inside a window, `Ctrl+A "` / `%` **add a tile** below / beside the focused
  one, and every addition re-tiles the window into a balanced grid, so pressing
  one key N times gives the same near-square layout `-n N` does rather than a
  `1×N` strip, with each new tile where the key pointed; `hjkl` or arrows move
  focus; `Ctrl+A z` **zooms** a tile to full-screen and back.

A single (or zoomed) pane renders in **passthrough**: its raw terminal output
goes straight to your real terminal, so a TUI like Claude Code looks pixel-exact.
The moment a window holds two or more panes it renders **tiled**: each pane drives
its own `vterm` emulator and they're composited into one screen, each with a
one-cell border showing `index:name` — the agent's name for a fleet or `ctl spawn
--role` pane, otherwise the command. Zoom is the escape hatch back to perfect
fidelity.

### Agent-aware status

When atrium launches an agent pane, it binds that pane to the agent's own session
and lets the agent's **real status** tint the pane's chrome, so in a grid you can
see *which agent is stuck waiting on you*:

- **Border** (unfocused tiles): **yellow** = waiting on your approval · **grey** =
  waiting for a prompt or idle · **default** = working.
- **Title badge**: `2:claude ?` waiting on you · `2:claude ~` working.
- **Status bar**: a waiting agent adds `?` by its window name and `| N waiting`,
  so a blocked agent in a *backgrounded* window still surfaces.

This is **read-only, status only**. atrium reads the status of the Claude Code
sessions *it launched* (via the [`agsess`](https://github.com/nativelite/agsess)
crate, over the transcript files Claude Code writes on your own disk) and renders
*whether* an agent is working / waiting / idle, **never any conversation text**,
no prompts, no replies, no credentials, no network. Full detail:
[docs/agent-status.md](docs/agent-status.md).

With [the mod installed](#install-the-mod) the status is **reported by the
engine** instead of inferred: a pane says `working`, `waiting-approval`,
`waiting-prompt`, `idle`, `errored` or `ended` the moment it changes, over the
same control channel `atrium ctl` uses and with the pane's own token, so it can
only ever speak for itself. An `errored` turn (an API error or a refusal) draws
the border **red** with a `!` badge, a state no transcript inference can see.

### Credential identity

`--identity <name>` (short `-I`) launches an agent under a chosen credential,
resolved through [`akey`](https://github.com/nativelite/akey) and injected into
that one child:

```bash
atrium --identity work claude       # a static key from your OS vault
atrium --identity wif:prod claude   # a Workload Identity Federation profile
```

Only the **name** is ever shown (a `·work` tag in the border and bar), **never
the secret**, which is re-resolved per spawn and never cached, logged, or
persisted. A resolve failure is flashed and the agent starts without the
credential, never silently. Full detail: [docs/identity.md](docs/identity.md).

## Running many agents at once

**Mass-spawn** opens a grid of identical agents in one window:

```bash
atrium -n 4 claude        # 2x2, four agents, each its own session
atrium --grid 2x3 claude  # an explicit 2x3 (six panes)
```

`-n <N>` takes a positive multiple of 2 and auto-balances the grid; every tile
runs the same command, each with its own session so the status chrome binds
independently.

**Fleets** bring up a squad of *different, named* agents, each already in-role
with its own identity, working directory, and instructions, from one command:

```bash
atrium fleet up review-crew   # bring up the whole squad
atrium fleet ls               # list the fleets in the file
```

A fleet is defined in **`atrium.fleet.json`** (checked into the repo, or a
user-global fallback). Each agent gets a `name`, a `cmd`, and optional `cwd`,
`add_dirs`, `prompt`, `kickoff`, `model`, `effort`, `identity`, `trust`,
`worktree`, and `can_spawn`. A fleet can also declare its own git **worktrees**
(so parallel workers never share one tree) and a **shared knowledge backend**
(e.g. context-mode) so a designated indexer agent keeps the team's knowledge
fresh and every other agent can search it. Before it launches, atrium **discloses every directory the roster
grants** (resolved through symlinks) and waits for your Enter. Errors spawn
nothing, never a partial fleet. Full spec and the JSON schema:
[docs/fleets.md](docs/fleets.md).

**Headless** runs a fleet with no terminal at all, for a service manager, a
container or a job runner:

```bash
ATRIUM_YES=1 atrium fleet up review-crew --headless                # 50x200
ATRIUM_YES=1 atrium fleet up review-crew --headless --size 40x160  # rows x cols
```

Nothing is read from stdin and nothing is drawn: stdout is never written to,
and stderr carries the launch banner and, one line each, what the status bar
would have flashed. The panes and their screens run as they do attached, and
`atrium ctl` is the only way in. From outside a pane that means the token-free
reads (`list`, `status`, `audit`, the board, the bus feed, `ping`, `metrics`);
anything that changes the session (`send`, `kill`, `spawn`, a board or bus
write) comes from one of its own panes, or from an operator holding a token
(`--operator-token-file`). So `--headless` is refused without the control
channel (`--allow-ctl`, or `"allow_ctl": true` in the fleet), and without
`ATRIUM_YES=1`, since nobody is there to press Enter at the banner. It is
refused at the `skip` posture whatever is set: full bypass is confirmed by a
person at a terminal, and `ATRIUM_YES` never stands in for that. A crashed
session is not offered back
(`atrium recover` still has it). The session ends when its last pane exits, or
on `SIGTERM`, `SIGINT` or `SIGHUP` (on Windows, Ctrl+C, Ctrl+Break or its
console closing), through the same teardown as an attached session. Start it
in a session of its own (`setsid`, a service unit, a container's init) if it
should outlive the shell that started it (on unix, `nohup` also keeps it from
ending on `SIGHUP`: headless, one that was ignored when atrium started stays
ignored. With a terminal, closing it ends the session, `nohup` or not).

**Attaching** to a headless session (unix): start it `--attachable`, and
`atrium attach` opens your terminal on it, to watch and type, until `Ctrl+A d`
detaches and leaves it running:

```bash
ATRIUM_YES=1 atrium --operator-token-file ops.json fleet up review-crew --headless --attachable
atrium attach --operator-token-file ops.json            # the one running session
atrium attach --operator-token-file ops.json 41234      # or by pid
```

An attached terminal types as the person at it, so attaching is an operator's:
the token file must have an entry naming the `attach` verb, and the request is
audited under that name. One terminal at a time; a second is refused, saying
who is attached and since when. While attached the layout follows your window;
detached it goes back to `--size`. `Ctrl+A q` in an attached session asks
first, since ending it ends it for everyone. How it works:
[attaching](docs/control-plane.md#attaching-a-terminal-atrium-attach). Running atrium in a container (the fixed control
socket, probes, operator tokens, memory limits, what to persist) is in
[docs/containers.md](docs/containers.md).

## Coordinating agents: the control plane

A fleet is a *saved* org chart; **`ctl`** builds one **live**. With `--allow-ctl`,
a pane can **spawn**, **send to**, **observe**, and **kill** other agent panes,
turning atrium from a viewer of agents into a **runtime** for them. Because every
agent is a visible, killable pane with a status border, the whole hierarchy stays
legible and controllable, which opaque subagents are not.

```bash
atrium --allow-ctl --trust claude          # bind the channel; run agents hands-off

# From your pane, hand initiatives to coordinators, who build their own teams:
atrium ctl spawn --role lead -- claude
atrium ctl send lead "Own the parser rewrite. Split it across two ICs, TDD."
atrium ctl status            # roll-up of your subtree
atrium ctl list              # the live org chart
```

It stands on three pieces:

- **`ctl`**: the verb layer: `spawn` / `list` / `send` / `status` / `kill` /
  `audit`.
- **The board**: a shared `key → fields` source of truth ("what is currently
  true?"): `atrium ctl board set/get/list/del`.
- **The bus**: a topic pub/sub event stream ("what just happened, who must
  act?"), with `fyi` and `decision_needed` urgencies: `atrium ctl bus
  pub/sub/feed/resolve`.

With [the mod installed](#install-the-mod), a claude pane also has all of this
as **typed tools** (`atrium_spawn`, `atrium_send`, `atrium_board_set`,
`atrium_bus_pub`, …), is told in its system prompt which pane, role and item it
is, and runs the model's own **subagents as visible panes**: an Agent call
becomes `atrium_subagent`, a tile beside the caller whose answer is collected
when it is done. It also gives the fleet **sight**: every pane carries a
caption of what it is doing (`running cargo test`), two panes editing
the same file wear `⚡` and raise one `collision` decision (`atrium ctl who
<path>` says who has a file), and `atrium ctl ask <pane> "<question>"`, or
`Ctrl+A ?` on a tile, asks a pane what it is doing **without interrupting it**:
its mod answers from a fork of its own context.

**Trust** governs how hands-off it runs. `--trust <plan|accept|automode|skip>`
sets the posture for spawned agents *and* the ceiling they're capped at. A
teammate's `--mode` can de-escalate but never elevate. `accept` (the safe default)
auto-accepts edits plus a dev-command allowlist while still prompting for anything
risky.

This is the deepest part of atrium. The full command reference, the board/bus
semantics, the trust ladder, and the **7-point security model** live in
[docs/control-plane.md](docs/control-plane.md) and
[docs/trust-and-security.md](docs/trust-and-security.md). Three Claude Code
skills, [`atrium-delegate`](skills/atrium-delegate),
[`atrium-coordinate`](skills/atrium-coordinate) and
[`atrium-fleet`](skills/atrium-fleet), teach an agent to actually use
`ctl`. **Install them first** (see [Set up the coordination
skills](#set-up-the-coordination-skills)), or a hosted agent will not know the
control plane exists.

**Claude Code's own teams run here too.** A claude pane in an `--allow-ctl`
session is told it is inside tmux (`TMUX`, `TMUX_PANE`) with atrium's own
binary answering as `tmux` first on its `PATH`, so when a Claude Code lead
spawns split-pane teammates, each one is an atrium pane: a child of the lead,
under its trust ceiling, with the status border and the overview row. Both
launch sequences are served: 2.1.289's (the teammate's command on the split)
and 2.1.325's (a placeholder split, then `respawn-pane` with a shell command
line, which atrium parses and never runs: the teammate is the lead's own
claude, in the lead's own directory, at a mode no higher than its lead's,
with the environment atrium gave its lead). A live 2.1.325 lead has started
a teammate this way on Windows. With atrium's mod on, the mod opens
teammates itself and this path is not used; a launch says which path is in
force in one `teams:` line (the mod, the tmux shim, or neither). Claude Code's
own teams also need `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`, in the
environment or in Claude Code's settings. Set Claude Code's
`teammateMode` to `auto` or `tmux`; details in
[docs/control-plane.md](docs/control-plane.md#claude-codes-own-teams-as-atrium-panes).

## Reference

### Environment variables

| Variable | Purpose |
| --- | --- |
| `ATRIUM_CTL` | control-channel endpoint (set by atrium in every pane when `--allow-ctl`) |
| `ATRIUM_PANE` | the caller pane's agent id (set by atrium) |
| `TMUX`, `TMUX_PANE` | set by atrium in claude panes under `--allow-ctl`, with `tmux` on `PATH` answered by atrium itself, so Claude Code's teams spawn teammates as atrium panes |
| `ATRIUM_BOARD` | file to persist the board across restarts (in-memory otherwise) |
| `ATRIUM_BUS` | file to persist the bus across restarts |
| `ATRIUM_CONFIG` | full path of the user-global `config.json`; wins over the `config.path` pointer (a named path must exist) |
| `ATRIUM_FLEET` | full path of the user-global `fleet.json` fallback, when you keep it elsewhere |
| `ATRIUM_CLAUDE_ALIASES` | other commands that are claude — a second account's shim, a wrapper, a renamed install (comma-separated); their panes get every claude rule and `ctl spawn` accepts them. A fleet's `claude_aliases` adds to it |
| `ATRIUM_CTL_ALLOW` | extra command stems `ctl spawn` may launch (comma-separated) |
| `ATRIUM_CTL_AUDIT` | mirror the ctl audit log to a JSONL file |
| `ATRIUM_TRUST_ALLOW` | extra safe-command prefixes for `--trust accept` |
| `ATRIUM_SESSION` | owner marker atrium injects for orphan reaping |
| `ATRIUM_BUILD_JOBS` | size of the session's shared compile pool (default: one job per core, bounded by RAM); `off` disables it |
| `CARGO_MAKEFLAGS` | set by atrium in every pane: the compile pool every agent's cargo builds share |
| `ATRIUM_DENY` | commands no claude agent in the session may run (comma-separated claude rules like `Bash(git push --force*)` or `mcp__server`, or command prefixes); added to the built-in fail-safes |
| `ATRIUM_MEMORY_MB` | fixed ceiling on the panes' memory (default: dynamic, tracking the machine's free memory); `off` disables it. Hard limit on Windows, and on Linux under `systemd-run --user --scope -p Delegate=yes`; soft guard otherwise |
| `ATRIUM_DEBUG` | `=1` adds stage markers on stderr |
| `ATRIUM_MOD` | the folder the mod is installed in, when kept elsewhere than `mod/` under the config directory or the config's `mod.path` |
| `CLAUDE_CODE_PLUGIN_DIRS` | set by atrium in every claude pane when the mod is installed: the mod's folder, joined onto whatever the variable already held |
| `ATRIUM_BIN` | set by atrium in every claude pane when the mod is installed: this atrium, which the mod runs for `atrium ctl` |

### Subcommands

| Command | Purpose |
| --- | --- |
| `atrium [flags] [cmd...]` | start a session hosting `cmd` (default: your shell) |
| `atrium fleet up <name>` / `ls` / `clean <name>` | bring up a saved roster / list rosters / reclaim a fleet's clean, merged worktrees |
| `atrium fleet up <name> --headless [--size <rows>x<cols>]` | the same with no terminal, reached through `atrium ctl` alone ([headless](#running-many-agents-at-once)) |
| `atrium fleet init <template> [--agents N]` / `ls --templates` | start a project's `atrium.fleet.json` from a built-in reference fleet (`solo`, `pair`, `crew`) or one of your own from the global `fleet.json` ([templates](docs/fleets.md#templates)) |
| `atrium ctl <cmd>` | drive the control plane from inside a pane ([reference](docs/control-plane.md)) |
| `atrium ctl --operator-token-file <file> screen <pane>` / `press <pane> <key> --seen <name>` | read what an agent in a session with no terminal is asking, and answer it ([from outside](docs/control-plane.md#answering-a-prompt-from-outside)) |
| `atrium attach --operator-token-file <file> [<pid>]` | open this terminal on a fleet started `--headless --attachable`; `Ctrl+A d` detaches ([attaching](docs/control-plane.md#attaching-a-terminal-atrium-attach)) |
| `atrium bridge --session <id> --operator-token-file <file> [--topics …]` | carry chosen bus topics between sessions as line-JSON on stdin/stdout, for an adapter that owns the transport ([bridging](docs/control-plane.md#bridging-sessions-atrium-bridge)) |
| `atrium mod install [--at <dir>]` / `off` / `status` | say yes to the mod: write the Claude Code plugin built into atrium to its folder, so claude panes report their status for certain (the first start offers this once) / say no / what is installed, and the answer that is kept |
| `atrium cost <transcript>… [--json]` | what claude sessions spent, from their transcripts: tokens, the share read from cache, dollars ([warm forks](docs/control-plane.md#warm-forks-start-workers-from-one-that-has-read-the-code)) |
| `atrium records [--json \| --path]` | what this project's fleets finished, by kind of work and model: passed, on the first try, dollars to build and to review, and minutes ([task records](docs/fleets.md#task-records)) |
| `atrium config path` / `init [--at <path>]` | where the user-global config is read from / write a starter there (asks for the location on a first run; see [Config](#config)) |
| `atrium recover [--list \| --snapshot <path>]` | restore this project's last session — also offered automatically when a launch finds one that crashed ([session recovery](docs/session-recovery.md)) |
| `atrium reap` / `--reap-orphans` | clean up orphaned pane groups ([reaping](docs/reaping.md)) |
| `atrium --stdin-probe` | print the hex of what your terminal sends (diagnostics) |
| `atrium --version` | print the version |

### Config

Fleets are read from `atrium.fleet.json` (current directory first, then
`%APPDATA%\atrium\fleet.json` on Windows / `~/.config/atrium/fleet.json`
elsewhere). atrium reads it **read-only** and never writes it. The only files
atrium *does* write are the agents' per-directory folder trust — Claude Code's
bit in `~/.claude.json`, codex's `[projects]` entry in `~/.codex/config.toml` —
and only under `--trust`. See [docs/trust-and-security.md](docs/trust-and-security.md).

A **user-global `config.json`** beside that fleet file (`%APPDATA%\atrium\config.json`
/ `~/.config/atrium/config.json`) holds what you want in force on this machine for
every project, without exporting the same variables into every terminal. Absent is
fine; malformed is an error at launch, never a silent default.

The first `atrium fleet up` or `atrium recover` on a machine asks once where the
file should live (Enter takes the default), writes a starter there, and remembers
the answer in `config.path` beside the default — atrium's own pointer, so a config
kept elsewhere is found on every later launch and an upgrade never asks again.
`atrium config init [--at <path>]` does the same by hand; `atrium config path`
shows where it resolved and why. A script or a test is never asked, nor is a
launch whose stderr is redirected (the question would go unseen). The same
first-run step then offers [the mod](#install-the-mod), once; that question is
also asked on a plain launch, which asks for no config file. For a fully
explicit layout, `ATRIUM_CONFIG` and `ATRIUM_FLEET` name each file's full path
and win over the pointer.

```json
{
  "claude_aliases": { "claude2": { "config_dir": "~/.claude-2" } },
  "deny": ["Bash(git push --force*)"],
  "ctl_allow": [],
  "trust_allow": [],
  "build_jobs": null,
  "memory_mb": null,
  "mod": null,
  "teams": null,
  "notify": null,
  "commands": [],
  "teams_env": [],
  "fleet_defaults": { "trust": "automode", "identity": "work", "allow_ctl": true }
}
```

- **`claude_aliases`** — other commands that are claude: a second account's shim,
  a wrapper, a renamed install. A list of names, or a map whose entries may name
  the **`config_dir`** that claude runs under; then atrium also reads that
  account's transcripts (`<dir>/projects`, so its panes bind and recover) and
  keeps its folder-trust bit in `<dir>/.claude.json`.
- **`deny`**, **`ctl_allow`**, **`trust_allow`** — the same lists as `ATRIUM_DENY`,
  `ATRIUM_CTL_ALLOW`, `ATRIUM_TRUST_ALLOW`; they merge with the variable and the
  fleet's own.
- **`build_jobs`**, **`memory_mb`** — defaults for fleets that set neither.
- **`mod`** — the answer to the first-run offer of atrium's Claude Code plugin
  (the mod). `true` is a yes: claude panes load it, and a launch writes its
  folder again if it goes missing. `false` keeps it out of every claude pane on
  this machine, silently. An object (`{ "path": "<dir>" }`) names a folder you
  manage yourself: nothing is asked, nothing is created there, and atrium
  never replaces the object, whatever is in it. `null` or absent: not answered
  yet. atrium writes this one key when you answer (or run `atrium mod install`
  or `atrium mod off`), and no other byte of the file; a file that is
  read-only, a symbolic link, hard-linked or another user's is not written,
  and the answer goes to `mod.answer` beside it.
- **`teams`** — `"off"` keeps a Claude Code lead's teammates in-process instead of
  catching them as atrium panes; `"show"` (the default) catches them. A fleet's
  own `teams` key wins.
- **`fleet_defaults`** — `trust`, `identity`, `allow_ctl`, `grid` for fleets that
  leave them out.
- **`commands`** — the slash commands `atrium ctl command` may deliver to an
  agent's pane, such as `["/compact", "/clear"]`. Empty by default: nothing a
  pane or an operator says can add to it, and a listed command is a grant. A
  fleet's own `commands` key replaces it.
- **`teams_env`** — the environment variable names a Claude Code lead may set
  on its split-pane teammates, such as `["AWS_PROFILE", "HTTPS_PROXY"]`.
  Empty by default: a teammate gets what atrium gave its lead (its identity,
  its fleet context) and nothing from the lead's own command line, and atrium
  names on the bar any variable that was dropped and would have differed. A
  fleet's own `teams_env` replaces it. `PATH`, `NODE_OPTIONS`, `ATRIUM_*`,
  `TMUX`, the loader, shell and git-config variables and anything with
  `SKIP_PERMISSIONS` can never be listed; a base URL, a proxy, a config or
  home directory can, and is shown with a `WARNING` before the session starts
  (the fleet banner, one stderr line on a plain launch, `atrium config
  path`). See [a teammate's
  environment](docs/control-plane.md#a-teammates-environment).
- **`notify`** — how a "needs you" transition rings the host terminal: `"both"`
  (default: bell + toast + Windows Terminal's tab indicator), `"bell"`, `"toast"`
  or `"off"`. The title always follows the state; see [agent-aware
  status](docs/agent-status.md#terminal-title-and-the-needs-you-ring).

Precedence, lowest to highest: `config.json` → the project fleet's key → the
`ATRIUM_*` variable → a command-line flag.

## Design and scope

atrium is a **passthrough first**, an emulator only when it must tile. In
passthrough the active pane's byte stream goes straight to your terminal and
keystrokes flow back undecoded. On Windows, ConPTY repaints each pane on resize,
so switching panes is a resize nudge and background panes cost nothing to track. A
pinned scroll region protects the status bar row. Deeper notes, including the
win32-input-mode containment and running atrium nested inside another ConPTY,
are in [docs/architecture.md](docs/architecture.md).

**Deliberately out of scope in v1:** detaching from a running session and
attaching to an attached one (a fleet started `--headless --attachable` can be
attached to and detached from, `atrium attach`; a session started in a terminal
stays in it), scrollback, and config files
(later concerns); vendor integration beyond read-only status (pair with `akey`
for keys and [`agtop`](https://github.com/nativelite/agtop) for a full session
table); and agents launched *inside* a shell pane (`$ claude`), which atrium
doesn't bind: a documented limitation, not a silent bug. Windows is the reference
platform; the loop is portable and the e2e suite passes on Linux, but passthrough
pane-switch repaint relies on the app redrawing on `SIGWINCH`.

## Development

```bash
python dev.py check      # dependency guard + cargo fmt --check + tests (the gate)
```

`dev.py` is stdlib-only Python (use `./dev.py check` on macOS/Linux). There is no
CI right now; the local `dev.py check` is the pre-push gate.

## License

The **atrium** application is licensed under the [Functional Source License,
Version 1.1, Apache 2.0 Future License](LICENSE) (`FSL-1.1-Apache-2.0`), a
source-available license. You can read, modify, self-host, and use atrium in
production for essentially any purpose (internal use, research, education,
professional services) *except* selling it, or a substantially similar product,
as your own. Two years after each release, that version automatically converts
to Apache-2.0. Versions published through 0.30.3 remain under MIT.

The underlying `nativelite-*` library crates (abus, pty, akey, rawterm, ansi,
vterm, uwidth, agsess, json) remain **MIT**, permissively reusable on their own.

### Why FSL?

atrium started out MIT, and those versions stay MIT. I moved the application to a
source-available license after seeing a large company take independent
developers' work and ship it commercially ([what happened to the Artemis devs,
via minitap](https://www.minitap.ai/blog/i-expected-better-from-google)). I don't
want that to happen here. FSL keeps atrium open and inspectable. The goal was
never to close it off, only to stop it from becoming free R&D for someone to
repackage and resell. atrium exists to help developers and to be the best
orchestration layer I can build. I know a license can't stop everyone, and some
will do it anyway. This is the line I can draw, and I would rather have tried.

Contributions for atrium are still more than welcome. Reach out to me and I will
see what I can do.

Jeffrie Steven Budde
