# Fleets and mass-spawn

atrium can open a whole grid of agent panes from one command. Use **mass-spawn** to launch N copies of the *same* command in one window, or a **fleet** to bring up a squad of *different, named* agents, each already in-role. See the [project README](../README.md) for the wider tour.

## Mass-spawn

`-n <N>` and `--grid <R>x<C>` open a grid of agent panes in one window, instead of splitting N times by hand.

```bash
atrium -n 4 claude                   # 2x2: four agents in a square
atrium -n 6 claude                   # 2x3
atrium -n 8 claude                   # 2x4
atrium --grid 2x3 claude             # the same 2x3, shape given explicitly
atrium --identity work -n 4 claude   # four panes, all under the `work` identity
```

### `-n <N>`

`-n` takes a **positive multiple of 2** (2, 4, 6, 8, and so on). An odd or zero N is a clear startup error (`-n must be a positive multiple of 2`), never a silent fall back to one pane.

The shape is balanced automatically: rows are the factor of N closest to `sqrt(N)`, cols are `N / rows`. The grid is therefore never taller than it is wide.

### `--grid <R>x<C>`

`--grid` sets the dimensions yourself. The product must be at least 2.

### What every tile shares

- **Every tile runs the same command, each its own session.** Each agent pane gets its own `--session-id`, so the agent-aware chrome binds each one independently.
- **All under one identity.** If `--identity` is given, every pane runs under it. See [credential identity](identity.md).

Everything after spawn is the ordinary tiled window: `hjkl` and arrows move focus, `z` zooms, `x` kills and re-tiles, and the status/identity chrome plus `q` quit all work exactly as for a hand-split grid.

For a saved roster of named agents, each with its own identity, working dir, and instructions, use a fleet.

## Fleets

Mass-spawn opens N copies of *one* command. A **fleet** brings up a squad of *different, named* agents, each already in-role with its own identity, working directory, extra context dirs, and instructions, from one command.

```bash
atrium fleet init crew        # start this project's atrium.fleet.json from a template
atrium fleet up review-crew   # bring up the whole squad, each on its identity
atrium fleet ls               # list the fleet names in the file
```

### Templates

`atrium fleet init <name> [--agents N] [--cmd claude|codex]` writes `./atrium.fleet.json` from a template, so a fleet starts from a known-good shape rather than a blank file. Its agents run the writer's own kind: codex when the command runs inside a codex pane (codex marks its commands' environment with `CODEX_THREAD_ID`), claude inside claude and anywhere else; `--cmd` picks explicitly. It copies, never links — the project file is self-contained and reviewable — and refuses to overwrite one that exists. `atrium fleet ls --templates` is the menu.

Three **built-ins** are compiled into atrium, so they work on a fresh machine with no files anywhere:

| Template | Roster | What it encodes |
| --- | --- | --- |
| `solo` | one claude, control plane on | a `PLAN.md` kept current, a checkpoint per item, a restart that picks up from disk |
| `pair` | a builder and a reviewer | one item per builder session; a reviewer that checks the brief, not the builder's story |
| `crew` | lead, builder, reviewer, integrator | the lead plans and sizes items, delegates one per fresh teammate, reaps on checkpoint, reviews in fresh sessions, restarts itself from `PLAN.md` and the board; builders in their own worktrees |

They are runnable statements of the rules the `atrium-coordinate` skill spells out in prose — the prompts are the standing orders, the kickoffs the openings. `--agents N` scales the builders in `pair` and `crew` (`builder-1`…`builder-N`, each in its own worktree group). Read what `init` wrote before `fleet up`: the lead's kickoff asks the human for the initiative on the bus if there is no `PLAN.md`.

**Your own templates** are the fleets in the user-global `fleet.json` (`atrium config path` shows where it is). `atrium fleet init <name>` copies one by name, as you wrote it; a fleet of yours with a built-in's name wins over the built-in, and `init` says so. That file is otherwise only a fallback for `fleet up`, so keeping your reusable rosters there costs nothing.

Deferred, deliberately: `"extends": "<template>"` in a project fleet (inheritance with overrides). Copy-`init` first; if you find yourself re-running it to pick up template changes, that is the signal.

### Where the fleet file lives

A fleet lives in **`atrium.fleet.json`**, looked for in this order:

1. The **current directory** first. Check it into the repo so a team shares the fleet.
2. A **user-global fallback**: `%APPDATA%\atrium\fleet.json` on Windows, `~/.config/atrium/fleet.json` elsewhere — or the full path in `ATRIUM_FLEET`, when you keep it somewhere else.

The file is read **read-only**. atrium never writes it.

## The JSON format

```json
{
  "fleets": {
    "review-crew": {
      "grid": "2x2",
      "identity": "work",
      "agents": [
        {
          "name": "reviewer",
          "cmd": ["claude"],
          "identity": "wif:prod",
          "cwd": "./review",
          "add_dirs": ["../shared", "./specs"],
          "prompt": "You review PRs for safety.",
          "model": "opus",
          "effort": "high"
        },
        { "name": "builder", "cmd": ["claude"], "cwd": "./app" }
      ]
    }
  }
}
```

### Fleet-level fields

| Field | Required | Meaning |
| --- | --- | --- |
| `grid` | optional | An `RxC` layout that must fit the agent count. Omit it and the window auto-grids from the number of agents. |
| `identity` | optional | A default `akey` identity for every agent. A per-agent `identity` overrides it. |
| `allow_ctl` | optional | Bring [the control plane](control-plane.md) up, as `--allow-ctl` does. |
| `mod` | optional | `false` keeps [the mod](control-plane.md#the-mod-typed-tools-the-role-section-and-subagent-panes) out of this fleet's claude panes; absent or `true` injects it when `atrium mod install` has been run. The config's `"mod": false` fills an absent key. |
| `teams` | optional | `"off"` keeps a Claude Code lead's teammates in-process in this fleet's claude panes; absent or `"show"` catches them as [atrium panes](control-plane.md#claude-codes-own-teams-as-atrium-panes). The config's `"teams": "off"` fills an absent key. |
| `title` | optional | what the host terminal's title calls this fleet ([title and the needs-you ring](agent-status.md#terminal-title-and-the-needs-you-ring)); absent, the fleet's name. |
| `notify` | optional | how a "needs you" transition rings the host terminal: `"both"` (default), `"bell"`, `"toast"` or `"off"`. The config's `"notify"` fills an absent key. |
| `commands` | optional | The slash commands `atrium ctl command` may deliver to an agent's pane in this fleet: an array such as `["/compact", "/clear"]`, each `/` then 1 to 64 of `a-z A-Z 0-9 _ - :`. Empty by default. Set here, it **replaces** the config's `"commands"` (an empty array allows none); absent, the config's fills it. The launch banner shows the list. A session brought back with `atrium recover` uses the config's list, not this one. Each entry is a grant to every pane that can reach another ([what a pane's request is held to](control-plane.md#what-a-panes-request-is-held-to)). |
| `teams_env` | optional | The environment variable **names** a Claude Code lead may set on its split-pane teammates in this fleet: an array such as `["AWS_PROFILE", "HTTPS_PROXY"]`, each a letter or `_` then up to 63 of `A-Z a-z 0-9 _`. Empty by default: a teammate gets what atrium gave its lead (identity, context variables, program) and the three team variables, and nothing else from the lead's command line. Set here, it **replaces** the config's `"teams_env"` (an empty array allows none); absent, the config's fills it. The launch banner shows a list that is not empty, with a `WARNING` for names that move where settings are read from or where traffic goes (`CLAUDE_CONFIG_DIR`, `HOME`, `USERPROFILE`, `APPDATA`, `ANTHROPIC_BASE_URL`, anything ending `_PROXY`, `NODE_EXTRA_CA_CERTS`, `SSL_CERT_FILE`, `SystemRoot`). Never listable, in any case, and a load error: a name containing `SKIP_PERMISSIONS`, an `ATRIUM_` name, `TMUX`, `TMUX_PANE`, `PATH`, `PATHEXT`, `NODE_OPTIONS`, `BUN_OPTIONS`, `CLAUDE_CODE_PLUGIN_DIRS`, `LD_PRELOAD`, `LD_LIBRARY_PATH`, a `DYLD_` name, `BASH_ENV`, `ENV`, `ComSpec`, `SHELL`, `CLAUDE_CODE_SHELL`, `GIT_SSH_COMMAND`, a `GIT_CONFIG_` name, `CARGO_MAKEFLAGS`, `CLAUDE_CODE_TEAMMATE_COMMAND`. Each entry lets any process holding a claude pane's token choose that variable for the pane's teammates, so list a base URL or a proxy only when your leads really set one. A session brought back with `atrium recover` uses the config's list. See [a teammate's environment](control-plane.md#a-teammates-environment). |
| `subagents` | optional | How the model's subagents run in claude panes: `panes` (visible panes beside the caller, the default), `native` (the engine's own, invisible) or `deny`. |
| `respawn_at` | optional | A context-window fill, in percent, at which a claude pane that is at its prompt gets one `decision_needed` posted to its parent on the `atrium` topic ("checkpoint and respawn it?"), with the parent woken. Never a respawn by itself. Needs the mod. |
| `budget_usd` | optional | What the whole fleet may spend, in dollars. **Off unless set.** See [Spending limits](#spending-limits). |
| `budget_stop_after_min` | optional | With a budget: pause agents this many minutes after a limit is reached (`0` = at once). Absent, running agents go on. |
| `stuck_after` | optional | Pause a claude agent that repeats a failing step this many times (3 to 20) with the same result, and tell its lead. **Off unless set.** See [Stuck agents](#stuck-agents). |
| `done_check` | optional | A command atrium runs on an item's commit before the board says `DONE`, such as `"cargo test"`. **Off unless set.** Needs `allow_ctl` and a git repository. See [Proven done](#proven-done). |
| `record` | optional | `true` keeps a record of each finished board item, for `atrium records`. **Off unless set.** Needs `allow_ctl`. See [Task records](#task-records). |
| `done_check_min` | optional | How many minutes that command may take, 1 to 600 (default 30). |
| `merge_into` | optional | A branch atrium merges each item into once it passed `done_check` together with what is there, such as `"next"`. **Off unless set.** See [Merging what passed](#merging-what-passed). |
| `wait_for_review` | optional | `true`: with `merge_into`, an item that passed is merged only once somebody other than its author reviewed it. **Off unless set.** See [Waiting for a review](#waiting-for-a-review). |
| `subagents_keep` | optional | `true` leaves a subagent pane open after its answer was collected (default: closed). |
| `captions` | optional | `true` lets the mod spend a small model call on each pane's caption (a six-word summary of the model's own recent words, at most every twenty seconds); that text leaves the pane for the call, so the default is `false`. The caption from tool calls (`running cargo test`, `editing filter.rs`) is free and always on. |
| `trust` | optional | The trust posture the whole fleet runs at. |
| `context` | optional | Shared knowledge and memory backend for the fleet (see [Shared context](#shared-context)). |
| `topics` | optional | The fleet's canonical bus-topic vocabulary (an array of strings): the topics its agents coordinate on. See [the control plane](control-plane.md). |
| `worktrees` | optional | `true` gives **every** agent its own git worktree and branch (a full fan-out), so parallel workers never clobber one shared tree. See [worktrees](worktrees.md). |
| `worktree_base` | optional | Where those worktrees are created; defaults to a sibling of the repo so they never show up as untracked files inside it. See [worktrees](worktrees.md). |
| `worktree_seed` | optional | Untracked paths (an array of strings) linked from the main tree into each fresh worktree — config or build inputs git does not track. Best-effort (junction/symlink, copy fallback); never fails a launch. See [worktrees](worktrees.md). |
| `build_jobs` | optional | Total compiler jobs the whole fleet's builds share (a whole number; `0` = off). Default: one per core, bounded by RAM. |
| `deny` | optional | Commands no agent in the session may run, including workers a lead spawns later (an array of claude rules like `"Bash(git push --force*)"` or `"mcp__server"`, or command prefixes like `"cargo test --workspace"`). Claude agents only. |
| `claude_aliases` | optional | Other commands that are claude (an array of strings like `["claude2"]`): a second account's shim, a wrapper, a renamed install. Their panes get every claude rule and `ctl spawn` accepts them. Adds to `ATRIUM_CLAUDE_ALIASES` for the session. |
| `codex` | optional | What the fleet's codex panes may do beyond their posture, the workers a lead spawns later included: an object with `approval`, `git`, `read_only`, `network`, `domains`, `unix_sockets` (see [codex permissions](#codex-permissions)). An agent's own `codex` merges over it. |
| `memory_mb` | optional | A fixed ceiling, in MiB, on the memory everything the agents run may use (`0` = off). Default: a dynamic ceiling that tracks the machine's free memory. A hard kernel limit on Windows, and on Linux when launched under `systemd-run --user --scope -p Delegate=yes`; a soft guard otherwise. |

**`build_jobs`** (optional) sizes the fleet's **shared compile pool**: the total number of compiler jobs all the agents' builds may run at once, however many agents start a build. `0` turns the pool off. Omit it and the pool gets one job per core, bounded by RAM (about 3 GiB per job), so the whole fleet compiles within the budget of one developer's `cargo build`. `ATRIUM_BUILD_JOBS` on the machine wins over the file. The banner's posture line states the budget ("16 compile jobs shared").

The pool is a jobserver: atrium sets `CARGO_MAKEFLAGS` in every pane, and cargo takes a token before each compiler job, so neither `-j` nor `CARGO_BUILD_JOBS` in an agent's command gets past it. Without it, seven agents running `cargo test --workspace` start seven machine-sized builds at once, which is how a fleet exhausted a 64 GB machine. Only cargo builds are pooled today; other compilers (`make`, `ninja`, `go`) are not. A build killed mid-compile loses its tokens; atrium refills the pool whenever no build is running.

**`memory_mb`** (optional, Windows) caps the fleet's memory. Every pane runs inside atrium's session Job Object and atrium itself doesn't, so a job memory limit caps the agents without ever capping atrium. By default the ceiling is **dynamic**: what the panes use now plus the machine's free commit, minus a reserve (a tenth of the commit limit, at least 2 GiB), recomputed every 3 seconds. As other programs grow, the fleet's ceiling shrinks, so the fleet can use spare memory but can never be what exhausts the machine. `memory_mb` sets a fixed ceiling, which still never exceeds the dynamic one; `0` turns the guard off, and `ATRIUM_MEMORY_MB` wins over the file.

At 90% of the ceiling the guard stops the **largest build process** (cargo, a compiler, a linker or a build script, never an agent) and raises it on the bus and the bar. When the machine itself is already inside its reserve, the ceiling is pinned to what the panes use now, so builds in the session are stopped one per tick even if the memory hog is a program outside atrium: the session gives way first. The dynamic ceiling never drops below 1 GiB, so new panes can always start; a fixed `memory_mb` is honoured as given. Past the ceiling, allocations fail inside the panes instead of across the whole machine. The banner's posture line states the guard ("memory guard on").

On **Linux the cap can be hard.** Launch atrium in a cgroup it owns:

```sh
systemd-run --user --scope -p Delegate=yes atrium fleet up build
```

atrium then splits that scope into an `atrium/` leaf for itself and a `panes/` leaf for every pane, and sets `memory.high` (throttle at 90%) and `memory.max` (hard) on `panes/` from the same dynamic formula as Windows. Swap is closed to the panes while capped, because a cgroup's `memory.max` counts RAM only and a swapping build is exactly the freeze this prevents. Past the cap the kernel's cgroup OOM killer stops a process inside the panes — preferring builds, which carry a raised `oom_score_adj`. The banner says `memory guard on` without `(soft)` when this is in effect. It needs a systemd user manager with delegation (most desktop distributions and WSL with systemd enabled); a plain terminal doesn't give atrium a cgroup of its own, and then the guard is soft.

Without that — and always on **macOS** — the guard is **soft**, and the banner says `(soft)`. There is no Job Object, and a shell in a terminal doesn't own a cgroup it could cap, so atrium watches instead: it finds each pane's processes by session (every pane is a session leader), and when the machine's available memory drops into the reserve — or the panes reach a fixed `memory_mb` — it stops the largest build, binding the kill to the process's start time (a pidfd on Linux) so a reused pid is never hit. On Linux it also raises every build's `oom_score_adj`, so if the kernel's OOM killer fires it takes a build before atrium, the terminal or the desktop. Nothing stops an allocation between the 3-second ticks. macOS reads `kern.memorystatus_level` and is compiled but not yet run on a Mac.

**`deny`** (optional) is a fail-safe list of commands agents may not run. Each entry is a claude permission rule (`"Bash(git push --force*)"`, `"WebFetch"`), an MCP server or one of its tools (`"mcp__server"`, `"mcp__server__tool"`, `*` allowed), or a bare command prefix (`"cargo test --workspace"` becomes `Bash(cargo test --workspace*)`). A fleet-level `deny` applies to **every** claude pane in the session, including workers a lead spawns later over ctl; an agent's own `deny` adds to its pane only; `ATRIUM_DENY` adds operator-wide rules. Every claude pane also carries two built-in rules refusing any command that names `CARGO_MAKEFLAGS`, so an agent can't strip the compile pool. The banner's posture line counts the session rules.

Keys a fleet leaves out can come from the user-global `config.json` (`fleet_defaults` for `trust`, `identity`, `allow_ctl`, `grid`; top-level `build_jobs`, `memory_mb`); the fleet's own value always wins, and the environment wins over both. See the README's *Config* section.

**`claude_aliases`** (optional) names other commands that *are* claude. atrium decides whether a pane is claude by its command's stem, and everything claude-specific hangs on that answer: the trust posture flags, the deny list, the injected `--session-id` (status, transcripts, recovery), the ctl directive and worktree instructions folded into the system prompt, and `ctl spawn`'s agent allowlist. A second account is usually a shim — `claude2`, a `.cmd` or script that sets `CLAUDE_CONFIG_DIR` and runs `claude` — and without this key such a fleet launched with none of that, silently. Entries are commands or stems (`"claude2"`, `"claude2.cmd"`, a full path); `ATRIUM_CLAUDE_ALIASES` names them operator-wide. For a second account, name the alias in the user-global `config.json` with its `config_dir` instead: atrium then reads that account's transcripts and keeps its folder trust there, so its panes bind, show status and recover like any other.

The rules become claude's `--disallowedTools`, which was measured to hold even under `--dangerously-skip-permissions`, to win over a matching allow rule, and to be checked on each part of a compound command (`cd x && cargo test --workspace`). Two limits, stated plainly: rules match command **text**, so a deliberate wrapper (`bash -c "…"`) can still get past one, which makes this a guardrail that catches an agent rather than a sandbox; and codex has no equivalent flag, so the banner warns when a rule is aimed at a non-claude agent. The compile pool and the memory guard are the hard limits; `deny` is the tripwire in front of them.

**`identity`** is resolved via `akey` and injected per pane exactly as `--identity` does. The pane shows the `·<name>` tag (the **name** only, never a secret), and a resolve failure is flashed and the pane runs without it, never silently unauthenticated. See [credential identity](identity.md).

**`allow_ctl`** matters because a fleet whose agents coordinate is dead without it, and silently so: the panes come up and publish into a bus that is not there. If the file is the complete definition of a spin-up, this belongs in it.

**`trust`** takes one of `plan`, `accept`, `automode`, or `skip`. A fleet is launched to run hands-off, so it needs one; declaring it here keeps it with the roster it applies to and out of a flag you retype every launch. `--trust` on the command line wins when given. It is a **request, not an override**: if this atrium is itself running inside another atrium, the outer session's policy still caps it. See [trust and security](trust-and-security.md).

### Per-agent fields

Each agent needs a **`name`** and a **`cmd`** (command plus args). Everything else is optional.

| Field | Maps to | Meaning |
| --- | --- | --- |
| `name` | required | The agent's name in the roster. It becomes the pane's role, so it may not be `operator`, `operator:<name>` or `atrium` (or a look-alike of them, as `ctl spawn --role` refuses); the file is rejected naming the fleet and agent. |
| `cmd` | required | Command and args, for example `["claude"]`. |
| `identity` | `--identity` | Overrides the fleet-level `identity` for this agent. |
| `cwd` | spawn directory | The agent is spawned here, so its `CLAUDE.md` auto-loads. Resolved relative to the fleet file's directory; absolute paths are used as-is. |
| `add_dirs` | `claude --add-dir …` | Extra trees the agent may read (codex: one `--add-dir` per tree, which codex makes writable). |
| `prompt` | `--append-system-prompt` | Extra system-prompt text (codex: folded with atrium's own text into `-c developer_instructions`). |
| `model` | `--model` | The model to run. |
| `effort` | `--effort` | The reasoning effort (codex: `-c model_reasoning_effort`). |
| `can_spawn` | `ctl spawn` capability | May this agent create teammates? **Defaults to `false`.** |
| `shared` | system prompt | A session other panes will be forked from (`ctl spawn --fork-of`): its system prompt names no pane, role or worktree, and tells it to read but not edit. Defaults to `false`. See [warm forks](control-plane.md#warm-forks-start-workers-from-one-that-has-read-the-code). |
| `budget_usd` | spending limit | What this agent, and the agents it starts, may spend. Off unless set. See [Spending limits](#spending-limits). |
| `trust` | `--trust` for this pane | Overrides the fleet-level `trust` for this one agent, capped at the fleet/session ceiling (a per-agent posture can de-escalate, never elevate). See [trust and security](trust-and-security.md). |
| `worktree` | worktree group | The worktree group this agent joins. Agents sharing a name co-develop one worktree and branch; distinct names are isolated. See [worktrees](worktrees.md). |
| `kickoff` | first prompt | An opening message submitted to the agent once it is up (distinct from `prompt`, which is appended to its system prompt) — the initiative that starts it working. |
| `codex` | codex permission profile | This codex agent's own permissions beyond its posture, merged over the fleet's `codex` (see [codex permissions](#codex-permissions)). codex agents only; the banner says so when it is set on another. |

### codex permissions

**`codex`** (fleet-level, and per codex agent) is the rest of what a codex pane may do, in codex's own terms, once `trust` has fixed its posture. `trust` decides the sandbox and whether the pane may write at all; this block refines what happens inside it, and atrium turns it into the codex permission profile the pane launches under (the same `atrium_ctl` profile that lets a sandboxed pane reach the control socket). Every key is optional; a key the block does not have is an error, so a typo cannot read as enforced:

```json
"codex": {
  "approval": "never",
  "git": "write",
  "read_only": ["../secrets"],
  "network": true,
  "domains": ["api.github.com", "*.crates.io"],
  "unix_sockets": ["/run/user/1000/podman.sock"],
  "raw": { "network.proxy_url": "http://127.0.0.1:3128" }
}
```

| Key | Default | Meaning |
| --- | --- | --- |
| `approval` | `never` | codex's `--ask-for-approval` policy: `never` (a refused command returns to the model), `on-request` (codex asks in the pane; a queued send waits for the dialog), `on-failure`, `untrusted`. |
| `git` | `write` | At `accept`/`automode`, `write` opens the checkout's git dir and common dir so the pane can commit, with `hooks/`, `config` and `config.worktree` kept read-only; `read` keeps codex's own default, `.git` read-only and no commit from inside the sandbox. `plan` is read-only regardless. |
| `read_only` | none | Paths kept read-only inside what the pane may write (relative to the fleet file's directory, like `add_dirs`). |
| `network` | `false` | `true` (or `"full"`) opens the network through codex's proxy — every host, or only the `domains` listed; `"limited"` is codex's read-only HTTP mode (GET/HEAD/OPTIONS, no HTTPS). `false` keeps the sandbox's own no-network, the control socket aside. |
| `domains` | none | Hosts a networked pane may reach (`"api.github.com"`, `"*.crates.io"`): codex's `network.domains` allow list. Needs `network: true`. |
| `unix_sockets` | none | Unix sockets the pane's commands may connect to, on top of this session's control socket. |
| `deny_domains` | none | Hosts refused. On its own it means every other host stays allowed (atrium adds codex's `*` allow entry, since a map of denies alone makes codex refuse every host); with `domains`, those hosts less these. |
| `local` | `false` | `true` lets the pane's commands bind local servers and reach the host's loopback directly (codex's `network.allow_local_binding`). |
| `raw` | none | Any other key of codex's permission profile, as an object of `"dotted.key": value` passed through as written under atrium's profile — the proxy and SOCKS settings, MITM hooks, `filesystem.glob_scan_max_depth`, whatever a codex gains. The keys the block sets itself (`extends`, `filesystem`, `network.enabled`/`mode`/`domains`/`unix_sockets`/`allow_local_binding`) are refused here; use the keys above. |

The fleet's block reaches every codex pane of the session, the ones a lead spawns later included; an agent's block overrides the fleet's scalars and adds to its lists. The launch banner names each distinct block with the agents it reaches, and warns when a `codex` block is set on an agent that is not codex. `skip` ignores the block (there is no sandbox to refine), and an agent's `ctl spawn` cannot set one: a sandboxed agent must not widen its own posture.

**`can_spawn`** is a capability the roster grants, not something implied by having ctl access. A depth cap bounds how far a fan-out goes, but never says who may start one, so the right to create teammates is declared here.

If a fleet turns the control plane on (`allow_ctl`) and coordinates by spawning teammates, set `"can_spawn": true` on its **lead** — a coordinator without it comes up unable to create the teammates it manages, and the denial only surfaces on its first `ctl spawn`. atrium warns at launch when a ctl-enabled fleet has no spawn-capable agent, but the fix is in the roster.

Each agent still gets its own `--session-id`, so the agent-aware chrome binds each pane independently.

**A codex agent** takes the same fields, spelled the way codex takes them: codex has no `--append-system-prompt` or `--effort` and exits on either, and its `--add-dir` takes one directory. atrium writes the codex form for an agent whose `cmd` is codex, so one roster can mix the two. Its `prompt`, the ctl directive and the worktree norms reach it as `-c developer_instructions="…"`, which codex puts in its developer message. `deny` still binds claude agents only. Its `cmd` may carry any other codex option (`--enable network_proxy`, `-c model_verbosity="low"`, `--search`, …) except the sandbox and approval ones, which atrium strips, and `-C`/`--add-dir`, which it refuses in favour of `cwd`/`add_dirs`: see [what a codex command may carry](trust-and-security.md#what-a-codex-command-may-carry). With the control plane on, a codex agent at `plan`, `accept` or `automode` is also let reach atrium's control socket from inside its sandbox, and nothing else: see [codex panes](trust-and-security.md#codex-panes).

## Spending limits

Off unless you set one. With no `budget_usd` in the fleet file, nothing is
counted, shown or refused.

```jsonc
"budget_usd": 40,              // the whole fleet
"budget_stop_after_min": 5,    // optional: pause agents 5 minutes after
"agents": [
  { "name": "lead", "cmd": ["claude"], "budget_usd": 15 }   // it, and what it starts
]
```

- **The bar** shows what was spent, `$12.40/$40`, amber from 80% of any limit.
- **At 80%** you get one decision, naming who spent most. An agent's own limit
  goes to its parent, when it has one.
- **At 100%** `ctl spawn` is refused for every agent the limit covers. Running
  agents go on, unless `budget_stop_after_min` is set.
- **The pause**: an agent that is working is told once to save its work. After
  the grace, any turn it is in is interrupted, what is sent to it waits, and
  `ctl respawn` is refused. Nothing is killed: raise the limit and it goes on.

**Raise it at the keyboard:** `Ctrl+A :` then `budget 60`. Also `budget dev 10`,
`budget off`, and `budget` alone for who spent what. This works in a session that
started without a limit too. In a headless session, `atrium attach` to it first.
There is deliberately no `ctl` verb for it: an agent cannot raise its own limit.

The count outlives the agents. A respawn, a closed pane or `atrium recover`
continues it, and recovery restores the limit. An agent's conversation resumed
in a new process is charged only what it spends from then on: its mod tells
atrium whether Claude Code kept counting from the old total or started over.

What the figure is, and is not:

- It is Claude Code's own cost figure, which each pane's mod reports when a turn
  ends. During a turn, and in a pane without a working mod, the transcript is
  priced about three times a minute, as `atrium cost` does. If a model has no
  price there, its turns count as they end; without a mod they are not counted,
  you are told, and the bar shows a `+`: `$12.40+/$40`.
- On a subscription it is what the same use would cost through the API, not a
  charge.
- codex agents are not counted. The launch banner says so.
- A limit is noticed after the money is spent, so the total ends somewhat past
  it: by the turns in progress and, with a pause, by the grace.
- An old conversation resumed into the fleet can bring its earlier cost along.
- It limits agents that go wrong, not hostile ones: a program an agent runs can
  spend elsewhere.

## Stuck agents

Off unless you set it. `"stuck_after": 5` pauses a claude agent that is going in
circles, and asks for new direction.

- **What counts:** the same step failing with the same result 5 times within its
  last 50 steps, whatever it tried in between. Times, clock readings and long
  numbers are ignored; anything else that changes is progress, so a test run
  going from 3 failures to 2 starts a new count. A step that *succeeds* with the
  same result needs twice as many, almost in a row.
- **What never counts:** waiting for teammates (`atrium ctl`), and polls that
  succeed (a command with `sleep`, or `gh`).
- **What happens:** its turn is interrupted and one decision is posted, with the
  step and the last line of its result. It goes to the agent's parent; for an
  agent of the fleet file, which has none, to the pane named `lead`; without
  one, or when the lead itself is stuck, to you.
- **What it waits for:** the next `atrium ctl send` to it, or you typing in its
  pane. News from the bus waits until then. Nothing is killed, and it is judged
  afresh from there.

It reads the session's transcript, so it works without the mod. It looks at the
agent's own steps, not at those of subagents run inside it, and codex agents are
not watched. An agent that is wrong in a new way each time is not caught: this
sees repetition, not judgement. `atrium recover` keeps the setting.

## Proven done

Off unless you set it. With it, a board item reads `DONE` only after atrium
itself ran your check on the commit the item names, and it passed:

```json
{ "allow_ctl": true, "done_check": "cargo test", "done_check_min": 20 }
```

1. An agent commits and says `atrium ctl board set <item> status=DONE
   commit=<sha>`, as before. Any status the board shows as done (`shipped`,
   `complete`, …) counts. Without a commit of this repository it is refused, and
   told what to do.
2. The item reads `CHECKING`. Nobody else can claim it meanwhile.
3. atrium checks that commit out in a folder of its own and runs the command
   there. Work that was not committed is not in it.
4. **It passes:** the item reads `DONE`, with `check=passed <commit> in 41s`, and
   the lead is told. **It fails, or takes too long:** it reads `CHECK-FAILED`,
   and the agent and its lead get the last lines of the output. Setting `DONE`
   again checks again.

Naming another commit, or a new claim, makes an old result void. A commit that
passed for an item is not run a second time. `atrium recover` keeps the setting
and runs a check again that was cut short.

**The command** is one line for the shell (`sh -c`, or `cmd /C` on Windows), and
only this file sets it: no `atrium ctl` command can change or skip it. It runs in
the folder of the checkout that matches the one you launched from.
`ATRIUM_ITEM` and `ATRIUM_COMMIT` are set, so a script can treat items
differently.

Checks run one at a time, and cargo builds in them use the session's
shared build limit. The checkout is fresh, so a check takes as long as a
clean build: install what the project needs (`"npm ci && npm test"`), and for
cargo consider a build folder that is kept
(`"CARGO_TARGET_DIR=$HOME/.cache/my-check cargo test"`). Files git ignores, such
as `.env`, are not there. Cargo dependencies in folders beside the repository
are used as they are on disk.

**What it does not promise:**

- The agents write the code *and* the tests. A commit that weakens the project's
  own test script passes a weaker check. Reviews are for that; a command that
  does not come from the repository, such as a script in your home folder, is
  harder to weaken.
- The command runs code the agents wrote, as you, and without their permission
  prompts. Do not set it for agents you would not let run the tests themselves.
- Agents run as your user. One that set out to could edit atrium's files on disk.
- Only the board is held to it. An agent can still *say* it is done on the bus;
  the lead should go by the board.
- One repository: the one you launched from. An item that has no commit there
  cannot be `DONE`; give it another status, such as `REVIEWED`.
- A check that could not be made at all (no space, no such branch) is not the
  agent's to fix: it is put to you as a decision.

## Merging what passed

Off unless you set it. Name a branch, and atrium merges finished work into it,
with no agent and no tokens spent on it:

```json
{ "allow_ctl": true, "done_check": "cargo test", "merge_into": "next" }
```

When an agent sets an item `DONE`, atrium takes `next` as it is, merges the item's
commit into it in a folder of its own, and runs the check on **the two together**.

- **It passes:** `next` moves to that merge and the item reads `DONE`, with
  `check=passed <commit> in 41s; merged into next as <merge>`.
- **It fails:** `next` stays as it was, and the item reads `CHECK-FAILED`. The agent
  is told to merge `next` into its own branch and fix it there: the work may be fine
  alone and break with something that landed before it.
- **It conflicts:** the same, with the files named.

Items land one at a time, in the order they were said to be done, each checked on
top of all before it. So every state atrium
moves `next` to has passed your check, and a long run leaves one branch to look at in place of one per agent. Each item is a
merge of its own, `Merge <item> (<commit>)`, so one can be taken out again with
`git revert -m 1 <merge>`.

**The branch** is made where you are (`HEAD`) if there is none, and is used as it is
if there is one. It must not be checked out anywhere, in your folder or an agent's:
the files there would stay behind. atrium refuses the launch if it is, and asks you
if that happens later. This is also why it cannot be the branch you are on; when you
are happy with it, take it yourself: `git merge next`. Your folder, your branch and
any remote are never touched.

**Good to know:**

- What lands was checked, not reviewed, unless you set
  [`wait_for_review`](#waiting-for-a-review). A review that fails afterwards is
  answered with a new commit on the same item, which lands on top.
- A commit brings all it is built on. Work an agent committed on the same branch and
  has not finished comes along.
- Agents start from what you had checked out and do not see `next` by themselves.
  Have them run `git merge next` before a new item; fewer conflicts come up.
- No hooks of the repository run for these merges, and they are not signed.
- `ATRIUM_COMMIT` is the item's commit; `HEAD` in the check is the merge.
- Agents run as your user, so one could move the branch itself. What atrium merges
  after that is checked with it.

### Waiting for a review

Off unless you set it:

```json
{ "allow_ctl": true, "done_check": "cargo test", "merge_into": "next", "wait_for_review": true }
```

An item that passed its check then reads `IN-REVIEW` in place of `DONE`, and `next`
stays as it is. The lead is told, with what to read and what to type. The reviewer
ends with one of:

```bash
git diff next...<commit>     # all that would land
atrium ctl board set m1 review=pass commit=<commit>
atrium ctl board set m1 review=fail commit=<commit> findings="leaks a handle"
```

- **Pass:** atrium merges it, and the item reads `DONE`. The check is not run again
  unless something else landed in between.
- **Fail:** the item reads `REVIEW-FAILED`, and its author gets the findings. The fix
  is a new commit, which is checked and reviewed anew.

The check goes first because it costs nothing, so nobody is paid to review work that
does not pass. A review may also come while the check still runs.

**A review counts for one commit**, which is why it names it: work that changed
since is not approved by it. If an approved item then conflicts with what landed
before it, the commit that settles that needs a review too.

**Nobody approves their own work.** atrium notes on the item who set it `DONE`
(`author`) and refuses a pass from them. You are not held to that: from a terminal
outside the session you can approve anything, also as you hand it in. Agents run as
your user, so this stops a mistake or a shortcut, not one set on getting around it.

**Somebody has to review.** Nothing lands until they do, so for a run you leave alone
have a reviewer in the fleet, or a lead with `can_spawn`. With no lead to tell, the
review is put to you as a decision.

## Task records

Off unless you set it. With it, atrium writes one line each time an agent says a
board item is done, so you can see which model does which work well, and at what
cost:

```json
{ "allow_ctl": true, "done_check": "cargo test", "record": true }
```

```console
$ atrium records
kind     model              items  passed  1st try  failed  unproven  $/passed  +review  minutes
docs     claude-haiku-5-5       9       8        7       1         0     $0.06    $0.11        4
fix      claude-haiku-5-5      12       7        4       4         1     $0.31    $0.52       19
fix      claude-sonnet-5-6     22      20       17       2         0     $0.44    $0.38       11

on no item, such as leading: $2.10 (lead $2.10)
in all: $25.67
```

- **passed** is never an agent's word. It means the fleet's
  [`done_check`](#proven-done) passed, or a reviewer set `review=pass` on the
  item. Without either, an item is `unproven`. `review=fail` counts as failed. A
  review does not undo a check that failed.
- **$/passed** is what building one cost, with failed tries in it.
- **+review** is what reviewing it added: all the reviewer spent since its last
  record, up to when it set `review=pass` or `review=fail`. Reviewing can cost more
  than the building, so cheap work that takes more of it may not be cheap.
- **on no item** is written when the session ends: what each agent spent that is on
  no finished item. For the most part that is leading.
- **kind** is the item's `kind` field; without one, the first word of a commit
  message such as `fix: …`. Set it when the item is made, so like is compared with
  like: `atrium ctl board set <item> kind=fix size=S`. `module` and `artifact`
  are recorded too, if set.

`atrium records --json` prints one object for each attempt, with tokens, commit
size, the result of the attempt before it, and the fields above. `--path` prints
where the file is: one per project, in atrium's state folder, readable by you
alone. Delete it to start over.

**What is counted.** An item's cost is all its agent spent since the last item it
finished, subagents included, so nothing is counted twice and a respawn or
`atrium recover` does not start it again. What follows from that:

- An agent with two items open at once has the cost of both on whichever it
  finishes first; `also_open` in the JSON says so.
- What an agent spends after it said it was done goes to its next item.
- A lead that gives a review its word itself has its leading since its last record
  in that review.
- Ended by a crash and never recovered, a session has no `on no item` figures.
- Minutes run from when the agent took the item up to when it said it was done,
  waiting for you included.
- Only claude agents' cost is known. A model atrium has no price for, or an agent
  that is not claude, reads `unknown`.

**What is in it:** the item's name and the fields above, the agent's name, the
commit id, and the figures. No prompts, code, file names or commit messages. Nothing is sent anywhere. The
agents run as your user and could edit the file.

## Designate a lead

A fleet is not a row of agents each doing its own thing next to the others. That is how work gets dropped: no one owns the whole, no part gets reviewed, and a stuck worker just sits. The shape a fleet is *for* is **one lead that coordinates the team and drives it to completion**, a bench of workers, and usually an adversarial reviewer. Give one agent a lead persona and let it split the initiative, assign one part per teammate, watch progress, send each finished part to the reviewer, and mark a part done only once the reviewer clears it.

This works because of how `fleet up` wires the panes: every fleet agent comes up as an **operator** pane (it has no parent in the spawn tree), so any agent may drive any other over the control plane. The lead can `atrium ctl status <teammate>`, `atrium ctl send <teammate> ...`, read the whole `atrium ctl board list`, and ask the reviewer to check any part. atrium hands every fleet agent the *capability*; the `prompt` and `kickoff` decide **who uses it as the lead**. So the lead role is not a field, it is a brief: cast one agent as the coordinator and the others as workers.

Two things have to be in place or the coordination silently does nothing:

- **`allow_ctl: true`**, so the board and bus exist and every pane is told about `atrium ctl`. Without it the panes come up, the kickoffs tell them to publish to a bus that is not there, and nothing happens.
- **The coordination skills** installed, so a hosted claude reaches for `ctl` reliably instead of not knowing it exists. Install them once from the [nativelite marketplace](https://github.com/nativelite/marketplace): `/plugin marketplace add nativelite/marketplace` then `/plugin install atrium@nativelite`.

A leaderless fleet with the skills missing is exactly the setup that comes up looking busy and finishes nothing. See [the control plane](control-plane.md) for the `ctl` surface the lead drives, and a complete worked roster in [`examples/atrium.fleet.json`](https://github.com/nativelite/atrium/tree/main/examples).

## Shared context: indexing and sharing knowledge across the fleet

A fleet working together on a shared codebase or problem benefits from a **shared knowledge repository** — a searchable index of documentation, design decisions, relevant code, or conversation history that every agent can consult without re-reading or re-exploring the same ground.

The shared context model splits work into two roles:

- **Indexing (one agent per fleet)**: A **lead or designated indexer** (usually the lead or a dedicated recon agent) is responsible for populating and maintaining the knowledge base. This agent reads widely, summarizes decisions, and feeds the index.
- **Consuming (all other agents)**: Every other agent in the fleet has read access to the shared context and pulls from it to inform their work, without the cost or latency of exploring from scratch.

This avoids the loss of work and rediscovered decisions that plague leaderless fleets, and scales better than each agent re-exploring the same problem space.

### Configuring a shared context

A fleet declares its shared context backend at the fleet level (not per-agent):

```json
{
  "fleets": {
    "review-crew": {
      "allow_ctl": true,
      "trust": "accept",
      "context": {
        "provider": "context-mode",
        "share": "knowledge"
      },
      "agents": [
        {
          "name": "lead",
          "cmd": ["claude"],
          "can_spawn": true,
          "prompt": "You index shared knowledge…"
        },
        {
          "name": "worker",
          "cmd": ["claude"],
          "prompt": "You consult shared knowledge…"
        }
      ]
    }
  }
}
```

**Field meanings:**

- **`provider`**: The backend that hosts the shared knowledge. `"context-mode"` is the current provider, backed by Claude Code's context-mode MCP server. Reserved for future providers (e.g., a native knowledge system). **This is provider-neutral by design**.
- **`share`**: The sharing mode for this fleet's context. One of: `"knowledge"` (shared knowledge/content index + private per-agent session memory, the default), `"full"` (shared knowledge AND shared session memory across the fleet), or `"none"` (no context provisioning). Fleet isolation is automatic: each fleet gets its own isolated context store under `.atrium/ctx/<fleet-name>/`.

### The indexer role

Designate one agent — usually the **lead** — as the **indexer**. This agent's job is to:

1. **Ingest and summarize**: Read design docs, specs, existing code, and ongoing conversation. Extract the key facts and decisions.
2. **Keep the index current**: As new information arrives (a decision is made, a pattern emerges), feed it into the shared context.
3. **Make it discoverable**: Organize the knowledge so other agents can search and find what they need.

In the fleet file, the indexer is simply the agent who has the prompt and kickoff guiding this behavior:

```json
{
  "name": "lead",
  "cmd": ["claude"],
  "prompt": "You maintain the shared knowledge base. Read widely, summarize decisions and designs, and keep the index fresh. Feed new insights to the shared context with `/ctx-index` or equivalent.",
  "kickoff": "Start by ingesting the project spec and existing docs into the shared context. As we work, keep it current."
}
```

Other agents run with prompts that direct them to **read** the shared context:

```json
{
  "name": "implementer",
  "cmd": ["claude"],
  "prompt": "You read the shared knowledge base to understand the design before you code. Consult `/ctx` to search shared docs before asking questions."
}
```

### What the shared context is NOT

- **Not a replacement for the control plane.** The control plane (`atrium ctl`) is for coordination and task tracking; shared context is for knowledge. A fleet uses both.
- **Not automatic.** An agent does not magically absorb knowledge; the indexer must deliberately feed it.
- **Not mandatory.** A small fleet or a synchronous team that talks often may not need it. Add shared context when the fleet grows or when knowledge is getting lost.
- **Not a sandbox.** Every agent consults the same knowledge base; there is no per-agent filtering. Use agent prompts to guide who contributes.

### Implementation and versioning

The `context` block is part of the frozen v1 contract, backed by the context-mode MCP server. The `provider` and `share` fields are stable. Each fleet automatically gets its own isolated context store under `.atrium/ctx/<fleet-name>/`, managed by the backend — no manual namespace configuration needed.

## The grant disclosure

`add_dirs` becomes `claude --add-dir`, that is, read access. A fleet file is often written by an agent and approved by a human *by running it*. So before `fleet up` blocks for your Enter, atrium resolves every `cwd` and `add_dirs` entry **through symlinks** and names the ones that are not plain subdirectories of the anchor.

For each such entry the disclosure names:

- where it really lands,
- whether it exists yet,
- whether atrium could not resolve it at all,
- whether it is (or contains) a known credential store such as `~/.ssh`.

The identity each agent comes up on is named too. Identical grants across agents are printed once, and the last line before the prompt names the destinations, so a tall roster cannot scroll the point away. The child is then spawned with exactly the resolved paths that were shown.

### The anchor

The **anchor** is what "outside" is measured against. It is the repository the fleet file is checked into, else the file's own directory. For the user-global file the anchor is the directory you ran `atrium` in, since `~/.config/atrium` holds no project.

### Nothing here refuses

A sibling checkout (`"../shared"` above) is a legitimate, documented use. A gate that blocks ordinary work is one people route around invisibly. The disclosure makes the reach *visible*, and the Enter is the approval.

### What the disclosure does not cover

- A symlink **inside** a granted directory. `--add-dir d` grants `d`'s whole subtree, including links out of it.
- Anything a `cmd` does for itself. `["sh","-c","claude --add-dir ~/.ssh"]` is a shell command atrium does not parse; an agent whose `cmd` is not an agent CLI is flagged as unreadable for exactly this reason.
- The `prompt` or `kickoff` text.
- A directory component of a resolved path re-pointed between the ack and the spawn (a TOCTOU repoint).

**atrium is not a sandbox.** At the same uid an agent can read anything atrium can. This mechanism bounds and discloses what atrium *hands over*; it does not confine what a running agent then does. See [trust and security](trust-and-security.md).

## Error handling

**Errors spawn nothing.** There is no partial fleet: if the launch cannot proceed, no pane comes up. The error cases are:

- no file (the message names both locations),
- malformed JSON,
- an unknown fleet name,
- a fleet with zero agents,
- a grid that does not fit the agent count,
- a `cwd` that is not a directory.

Each is a clear startup error. **Unknown fields are ignored**, so the format can grow without breaking older files.
