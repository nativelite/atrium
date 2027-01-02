# Changelog

All notable changes to this project are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Security
- **A `deny` entry for an MCP server or tool is now enforced.** `mcp__server`,
  `mcp__server__tool` and their `*` forms were taken for shell commands and
  written as `Bash(mcp__server*)`, a rule that blocks nothing, so every tool of
  the server stayed available. They are now passed to claude as they are, from
  every source: a fleet's or agent's `deny`, the config's, and `ATRIUM_DENY`.
  Measured against claude 2.1.325. A pane already running keeps the rules it was
  launched with. A Claude Code teammate launched with an MCP deny rule is now
  started with it; before, atrium refused the launch.

### Fixed
- **Hotkeys no longer die in a terminal with the Kitty keyboard protocol.**
  Claude Code asks its terminal for the Kitty protocol and for modifyOtherKeys.
  In passthrough those requests reached the real terminal (seen on Windows
  Terminal 1.25), which then sent Ctrl+A as an escape sequence that went into
  the pane. atrium now terminates them, and the `ESC[?u` support query, as it
  does win32-input-mode. Shift+Enter in a passthrough pane therefore arrives as
  Enter, not as its own key, unless the terminal is set to send
  something else for it.
- **Windows: no more stray terminal windows from atrium's own helpers.** With no
  console of its own (`fleet up --headless` under a service manager or a job
  runner, or any detached start), atrium opened a visible window for every `git`
  it ran, for a `done_check` command as long as it ran, for a worktree's
  junctions, and for the one-time question to a codex or claude about its flags.
  They now run on a console with no window. An atrium started in a terminal
  never showed them.

## [0.50.0] - 2026-12-30

### Added
- **Warm forks (opt-in).** `atrium ctl spawn --fork-of <pane>` starts a claude
  worker on a copy of another pane's conversation, so code that pane has read
  is served from the prompt cache. The source must be started with `--shared`
  (or `"shared": true` in the fleet file), which keeps its pane, role and
  worktree out of the system prompt its forks inherit. atrium sends the fork
  its identity before anything else, and stops it if it cannot.
- **`atrium cost <transcript>… [--json]`**: tokens, the share read from cache,
  and dollars per claude session. Responses a fork copied from its source are
  counted apart, never twice.
- **A warning when a scout is too large to fork cheaply** (over 60K tokens): once
  when a shared pane reaches it, and in the reply to each fork of it. Advice
  only; the fork still starts.
- **Spending limits (off by default).** `budget_usd` for a fleet or one agent: the
  bar shows what was spent, you are asked at 80%, and at 100% no new agents start.
  `budget_stop_after_min` also pauses running agents, after telling them to save
  their work. Raised only at the keyboard (`Ctrl+A :` then `budget 60`); the count
  survives respawns and `atrium recover`.
- **Stuck agents (off by default).** `"stuck_after": 5` in a fleet pauses a claude
  agent that repeats a failing step with the same result, and asks its lead for
  new direction. The next `ctl send` to it, or typing in its pane, lets it go on.
- **Proven done (off by default).** `"done_check": "cargo test"` in a fleet: a
  board item reads `DONE` only once atrium ran that command on the item's commit,
  in a fresh checkout, and it passed. Until then it reads `CHECKING`; a failure
  reads `CHECK-FAILED` and goes to the agent and its lead. Only the fleet file
  sets the command. `done_check_min` limits how long it may take.
- **Merging what passed (off by default).** `"merge_into": "next"` beside a
  `done_check`: atrium merges each finished item into that branch itself, at no
  cost in tokens. The check runs on the item together with all that landed before
  it, and the branch moves only if that passes; a conflict or a failure goes back
  to the agent. Your own folder and branch are never touched.
- **Waiting for a review (off by default).** `"wait_for_review": true` beside
  `merge_into`: what passed reads `IN-REVIEW` and lands only once somebody other
  than its author sets `review=pass commit=<sha>`. A review counts for that commit
  alone; `review=fail findings=…` goes back to the author. The check runs first, so
  no review is spent on work that does not pass.
- **Task records (off by default).** `"record": true` in a fleet writes a line each
  time an agent finishes a board item: its model, cost, time, what kind of work it
  was, and whether it passed. `atrium records` shows them by kind and model;
  `--json` hands them to other tools. They stay on this machine and hold no
  prompts, code or file names. What reviewing an item cost is counted beside
  building it, and leading on its own line.
- **`atrium ctl screen <pane>` and `atrium ctl press <pane> <key> --seen <name>`**:
  read what an agent in a session with no terminal is asking, and answer it.
  Pressing is an operator's (`--operator-token-file`, an entry that names it),
  never an agent's, and only for the screen that was seen.
- **`--ctl-socket` after `fleet up <name>` and `recover`** (#29), anywhere among
  their own flags, in both spellings. They refused it and took the choice only
  from `ATRIUM_CTL_SOCKET`.

### Fixed
- **A fleet's startup warnings reach the bar** (#28). An identity that did not
  resolve was dropped before the first frame, in `fleet up` and in `recover`, so
  an agent ran without its credentials and nothing said so. Warnings raised
  together are now shown together, each once.
- **An agent in a fleet file cannot be named `operator`, `operator:<name>` or
  `atrium`** (#29), as `ctl spawn --role` already refused.
- **`nohup atrium fleet up <name> --headless` outlives a hangup** (#29). A session
  with a terminal still ends when that closes, `nohup` or not.
- **A Rust project whose sibling crates have siblings of their own builds in a
  fleet worktree**, and in the checkout a `done_check` runs in. Only the crates
  the project itself names were linked beside it.
- **An agent in `automode` no longer reads as waiting for approval while Claude
  Code's own safety check decides**, and one whose prompt is on screen reads so
  for as long as it is there.
- **A resumed Claude session's spending is not counted twice.** Claude Code
  reports a resumed conversation's cost as running on from before; with the
  mod's `since` (when the conversation first started) atrium tells that from a
  fresh count and charges a budget only what is new. The mod is 0.4.0;
  `atrium mod install` refreshes an installed one.
- **atrium no longer crashes at startup on a terminal that reports no size
  yet** (0x0, as a pty sized just after its program starts can). It opens at
  24x80 and takes the real size as soon as the terminal has one.
- **The last output of a program that exits at once is shown.** A pane was
  dropped as soon as its program was seen to exit, sometimes before its final
  output had been read; a one-shot command could show nothing.
- atrium's own tests pass when run in an atrium pane.
- `atrium cost` priced a session as unknown when Claude Code had written a notice
  of its own into the transcript (no model, no tokens).

## [0.49.1] - 2026-12-07

The trust-ceiling change decided for 0.49.0 missed that publish (0.49.0 on
crates.io was built from the commit before it); it ships here.

### Security
- **A nested launch through a decoy is capped, not freed.** An agent could
  launch atrium through a non-dumpable intermediate named `atrium…` (or one it
  wrote a session registry for): its executable cannot be read, so the ancestry
  walk stopped there as "unknown", and an unknown ancestry applies no ceiling.
  Such a hop is now a *suspected* atrium: the launch is capped to `plan` ("running
  possibly inside another atrium (pid N) that could not be identified") without
  reading any registry policy, which a pane could forge. Verified live on Linux:
  the same decoy launch printed "no ceiling was applied" on the previous build.
  A walk with no evidence either way (no process table, a hop that vanished)
  still reports and applies no ceiling, so a bare-terminal launch is never
  capped by a failed probe. The warden's verdicts and the orphan sweep are
  unchanged.
- **A deep process chain no longer escapes the ceiling.** The ancestry walk
  gave up after 64 hops as "unknown" (no ceiling), so launching atrium under 65
  nested shells escaped the cap. The walk now follows the whole chain to init
  and stops only on a cycle; a deep chain reaches the real atrium above it and
  takes that session's ceiling.
- **A crashed atrium's leftover registry does not cap a later launch** (Linux):
  a registry counts as evidence only if it was written after the process now
  holding that pid started, so a reused pid (an unreadable `systemd --user`,
  say) is not mistaken for an atrium.


## [0.49.0] - 2026-12-06

### Security
- **`atrium bridge` treats every inbound line as hostile** (found by an
  adversarial review before release, fixed here):
  - stdin is read at most 64 KiB per line; a longer line is dropped without
    being held, and a line that is not UTF-8 is dropped and reported;
  - a remote `resolve` for this session is taken only for a decision this
    bridge sent out, on a topic it still sends, and only answers to those go
    out, so a peer cannot close a local decision it never saw;
  - relays are capped per remote session (60 per 10 s across all its pane
    labels) as well as per pane, and the bus's rate books are bounded (1024
    senders), so rotating pane labels neither evades the cap nor grows memory;
  - the bridge knows its own answers by the seqs the session confirms, so a
    single-token file no longer echoes them back; stdout is written outside the
    state lock; two answers in the same millisecond are no longer lost (`bus
    resolutions --since` now includes the cursor's millisecond).
  - What atrium does not do: confirm which peer is on the other end, or
    deduplicate after a remote session restarts its bus. atrium trusts the
    `origin` the adapter hands it; pinning a link to a peer is the adapter's.
- **`atrium attach` cannot be held open or used to hang a session:** teardown
  no longer hangs when a pane removes or takes the socket path; the hello and
  each screen write have whole deadlines, so a client that sends or reads a
  byte at a time is cut off.
- **`atrium attach` trusts the same user, as the ctl socket does.** A pane runs
  as your uid and can replace `<ctl socket>.attach` with its own socket to
  capture the ticket, your keystrokes and the screen. An authenticated channel
  is future work.
### Fixed
- **Ubuntu 26.04: every launch said it "could not determine whether this
  session is nested"**, and the warden posted a spurious decision for every
  session found in a pane. `systemd --user` and the per-user `sshd-session`
  are now non-dumpable, so their `/proc/<pid>/exe` is unreadable even to their
  own user, and the ancestry walk stopped there as "unknown". An unreadable
  hop is now "not an atrium" and the walk goes on to its parent, unless it
  could be the atrium (a name starting `atrium`, a registered session pid, or
  no name). Skipping a hop never ends the walk short of an atrium above it,
  so the ceiling still fails closed.

### Added
- **`atrium attach`: a terminal on a headless session** (PLAN 0.49.0 W5).
  `fleet up <name> --headless --attachable` (unix) runs with no terminal until
  `atrium attach` opens one on it: frames to it, keys from it, the layout at
  its size. `Ctrl+A d` detaches and the session runs on at its `--size`.
  - **Attaching is an operator's.** An attached terminal types as the person
    at it, and every pane runs as the same user, so the attach socket
    (`<ctl socket>.attach`, `0600`, peer uid checked) admits only a connection
    presenting a one-time, 15-second ticket, which the new `attach` verb hands
    an operator through the ctl channel. Audited under the operator's name. A
    pane is never handed one. `--attachable` without an entry naming `attach`
    is refused at launch.
  - **One terminal at a time.** A second attach is refused, naming who is
    attached and since when.
  - **`Ctrl+A q` asks first** in an attachable session, since ending it ends
    it for everyone; a second `Ctrl+A q` within 3 s quits.
  - A fresh attach is repainted whole; a terminal that stops reading is
    dropped behind (as a local one is) and let go after 10 s blocked.
  - Needs nativelite-ipc 0.2.3 (`StreamListener`). Not on Windows yet.
- **`atrium bridge`: chosen bus topics carried between sessions** (PLAN 0.49.0
  W4). A client of one session's ctl channel that writes one JSON line per
  event on its topics to stdout and injects the lines it reads on stdin with an
  operator token, so two sessions, on one machine or across machines, share a
  bus. atrium opens no network listener for it: the transport between bridges
  (NATS, Kafka, a WebSocket, TLS) is an adapter's, outside the tree.
  - **The line format** is `{"v":1,"type":"hello"|"event"|"resolve"|"gap",…}`;
    an event carries `origin` (`<session>/<pane label>`, the bridge's
    `--session`) and `hop`. An event that came in through a bridge is never
    sent out again, and an inbound one at `--max-hops` (default 2, ceiling 8)
    is dropped, so bridges cannot loop.
  - **A decision crosses and its answer comes back.** A `--decision` raised in
    one session is open in the other; answering it there resolves it where it
    was raised. An answer the bridge relayed in itself is not sent back.
  - **It starts at the present.** With no saved state a bridge sends only what
    is published from then on (`--start now`, the default; `--start beginning`
    sends the ring first), so switching a bridge on later replays no history.
  - **It resumes.** With `--state <file>` a restarted bridge sends what was
    published while it was down, once, and nothing earlier again; replayed
    inbound lines are dropped by origin and seq.
- **`bus relay`, an operator verb (write).** Publish an event carried in from
  another session with its origin and hop. Sent as `remote:<origin>`, so a wake
  reads `from teammate "remote:build-a/dev_1"` and the from-keyed rate cap gives
  each remote pane its own budget; audited as `relay <topic> <kind> origin=…
  hop=… fields=N`. Refused for a pane, and not implied by `bus pub`. The origin's
  session is `[a-z0-9-]{1,48}` and its pane label plain text of at most 64
  characters with no `/`.
- **`bus resolutions [--since <ms>]`, a token-free read**: the decisions
  answered after a cursor, with who answered and when. `bus resolve` and the
  bus panel's `r` now record both (`resolved_by`, `resolved_at`).
- **A feed that fell behind says what it lost.** A `bus feed` whose cursor is
  behind the 512-event ring adds `"lost":{"from":…,"to":…}`; a reader that kept
  up gets the reply it always had.

### Changed
- **An empty anonymous `bus feed` or `bus resolutions` pull leaves no audit
  row**, as an empty `inbox` already did: a bridge follows the bus a few times
  a second. A pull that returned something, and every operator read, is still
  recorded.
- **The bus event gains `origin`, `hop`, `resolved_at` and `resolved_by`**
  (nativelite-abus 0.3.0). They are written only when set, so a local,
  unanswered event and the `ATRIUM_BUS` file keep their shape, and a 0.2 bus
  file loads unchanged.

### Fixed
- **A checkout builds on Rust 1.100.** nativelite-pty and nativelite-rawterm
  declared `open`, `read` and `write` with Rust types where C has `char *`,
  `void *` and a variadic `open`; Rust 1.100 refuses the `open` outright
  (`invalid_runtime_symbol_definitions`). crates.io installs were unaffected
  only because cargo caps dependency lints.
- **The impostor tests pass on a multicall coreutils** (uutils, Ubuntu 26.04),
  where `/bin/sleep` reached through a symlink named something else exits at
  once as an unknown utility.

## [0.48.0] - 2026-11-16

### Added
- **The mod is offered at first start.** It is offered, not installed
  silently: the first launch with a person at it asks once, before the
  terminal is taken and after the config-location question where that is
  asked, `Install the atrium mod? [Y/n]`, having said what the mod is and
  where it is written, what it gives, what it changes (in atrium's panes it
  takes over Claude Code's Agent tool; if it fails it lets Claude Code carry
  on, and a refusal atrium itself returned still stands), how to change your
  mind, and where your answer will be kept. Enter means yes and installs it as
  `atrium mod install` does. Nothing of the mod is written without a yes; the
  answer itself, yes or no, is kept. No answer records nothing and the next
  start asks again. A plain launch asks too.
  - **The answer is kept in the config**, as `"mod": true` or `"mod": false`,
    by changing that one key and no other byte of the file; the file keeps its
    permissions. A config is never written when it does not parse, when its
    `"mod"` is an object (`{ "path": … }`, `{}`, a mistyped key: yours,
    whatever is in it), or when it is read-only, a symbolic link, hard-linked
    or another user's. Then, and with no config file to hold it, the answer is
    kept in `mod.answer` beside the config pointer; the config's key, when
    present, wins. A no is `"mod": false`: off and silent.
  - **`"mod": true` is new as a value, and it is a yes.** If your config
    already says `"mod": true`, that counts as the yes: you are not asked, and
    if the mod's folder is missing it is written when the first claude pane
    starts, with one line. For such a config this is the first time atrium
    writes the mod without `atrium mod install`. `atrium mod off`, or `"mod":
    false`, stops it.
  - **A yes covers upgrades.** With a yes kept, a launch whose mod folder is
    missing writes it again, and one that finds a mod an older atrium left
    without a marker replaces its files and marks it, with one line that names
    `atrium mod off`. Never in a folder `ATRIUM_MOD` names or in a git
    checkout of the mod, never over a newer mod. A missing folder written back
    does not bring a mod the breaker backed out back on: nothing changed.
  - **`atrium mod off`** says no without hand-editing, kept as answering `n`
    keeps it; `atrium mod install` into the folder panes load says yes and is
    kept the same way, which turns a recorded no around.
  - **Nobody there, nobody asked.** Stdin or stderr not a terminal (the
    question would go unseen), `ATRIUM_YES`, a headless fleet, an atrium
    started inside an atrium pane, `atrium ctl`: nothing is asked, installed
    or recorded. Keys typed before the question is on screen are thrown away
    and never answer it. Nor is anyone asked when `claude` (or a configured
    alias) is not on `PATH`, when a marked mod is installed, or when the
    folder is the user's to manage (`ATRIUM_MOD`, an object under `"mod"`, a
    git checkout of the mod; a config directory inside a dotfiles repository
    is asked normally). A launch that hosts claude with the control plane on
    and finds no mod and no answer says so in one line with `atrium mod
    install` (a fleet in its preflight block), once, and never after a no.
  - `atrium mod status` shows the answer and where it is kept (`offer:`), or
    why the offer is not made on this machine.
  - The config-location question of `fleet up` and `recover` is likewise no
    longer asked when stderr is not a terminal.

- **A broken mod is backed out by atrium, not left to break panes** (the mod
  0.3.0). The mod is on its way to being the default for claude panes.
  - **Its hooks are written to fail open.** Every hook catches what its own
    code throws; every `atrium ctl` exchange has a deadline (`hello` 4 s and
    `whoami` 2 s at the start, 8 s with their watchdogs; 5 s for a report or
    a poll; 2 s for the file guard); a tool call is refused only on a verdict
    atrium gave. A method the engine lacks costs the one feature that calls
    it. Five errors of its own hooks within ten minutes switch the mod off
    for the session; an atrium that stops answering, or is too busy to take a
    request, pauses it, and it says hello again on a backoff until atrium is
    back. Only a refusal the broker marks `"final": true` ends the mod. `mod/README.md` has the audit: every hook,
    what a failure did before, what it does now, and what a pane loses when
    its mod is off.
  - **It counts its failures and tells atrium.** `report` takes `fail`
    (a count per hook), `fail_class`, `fail_at`, `fail_thrown` and
    `fail_msg`, from a pane that has a mod and no other (a `hello` is taken
    only from a pane atrium launched with the mod, or from a claude pane in a
    session that injects none); the broker bounds and scrubs them and shows
    them under `"mod"` in `ctl status <pane>` and `ctl answer`, and
    `ctl metrics` counts `mod_failures` (`atrium_mod_failures_total`) and
    says whether the breaker tripped (`atrium_mod_breaker_tripped`).
  - **atrium checks each pane's mod**, in a session that uses the mod. A
    claude pane launched with it that says no `hello` within 30 s of starting
    is set aside: it runs as a pane without one (sends typed), and gets its
    mod back if it says hello after all. The 30 s run on the loop's own
    clock, so time atrium was stalled counts against nobody. A pane whose mod
    reports five errors of its own hooks within ten minutes is set aside too;
    one whose mod lost a single feature loses that capability only. A mod that stops collecting its inbox for
    three minutes loses that capability, and what was queued for it is typed.
  - **A circuit breaker stops loading the mod.** Two voices trip it for the
    session: new claude panes launch without the mod. A pane and whatever it
    is respawned as is one voice; panes that report failures count once per
    spawn subtree; panes atrium itself saw miss the window each count. Nothing that is running is restarted: each pane that has the mod is
    left as it is, flagged on the bar and in the overview, and offered a
    respawn through one decision on the bus. The trip is written down for
    later sessions only when atrium itself saw two panes under different
    roots of the spawn tree miss the hello window, no pane launched with the
    mod said hello, and what ran was this atrium's own copy of the mod;
    against the Claude Code version and the mod's version and content hash; the next launch keeps the mod off while both are unchanged
    (one line says so) and tries it again when either changes. `"mod": false`
    runs none of this.
  - **The installed files heal.** `atrium mod install` marks the folder it
    writes; a launch compares a marked folder with the copy in the binary and
    rewrites what differs or is missing, each file whole, and never
    downgrades a folder a newer atrium wrote. A folder without the marker
    (an install from before 0.48, a checkout named by `ATRIUM_MOD`) is
    loaded as it is and never written to: after an upgrade, run
    `atrium mod install` once to have it kept current. That also clears the
    breaker's record.
  - `atrium mod status` shows the breaker, each claude a pane could run with
    its version, and a running session's failure count; `atrium mod retry`
    forgets a trip.
  - **Seen running** against Claude Code 2.1.325 on Windows, headless: a
    healthy mod; a healthy mod in two panes with atrium's loop stalled for
    twenty seconds at the start (the hellos failed, were retried and were
    taken; nothing was set aside); a mod whose module cannot load, in two
    panes (both set aside thirty seconds after their prompts, the breaker
    tripped, the decision posted, the record written, and a second launch
    kept the mod out); a hook that throws on every status edge (the turn ran,
    each throw was counted per hook, its message scrubbed). **Not seen:** a
    real change of Claude Code's plugin interface, anything on Linux or
    macOS.
- **A fleet's `subagents: "deny"` holds without the mod.** The pane is
  launched with `--disallowedTools Agent Task`, so Claude Code refuses the
  tool itself, under both its names; before, only the mod refused it. `panes` remains the mod's
  takeover: without the mod the engine's own Agent tool works and its
  subagents are not atrium panes.
- **`teams_env`: the variables a Claude Code lead may set on its teammates.**
  An array of environment variable names in the user config and in a fleet
  (`"teams_env": ["AWS_PROFILE", "HTTPS_PROXY"]`), empty by default. A
  fleet's list replaces the config's, an empty one included; `atrium recover`
  uses the config's. A listed name's value is taken from the lead's teammate
  command line (plain text, at most 4096 bytes); on Windows a name matches in
  any case. It is opt-in because the request can come from any process that
  holds the pane's token: a base URL or proxy accepted from it could route a
  teammate's prompts and credentials elsewhere.
  - Never listable, in any case, and refused when the file loads: a name
    containing `SKIP_PERMISSIONS`, an `ATRIUM_` name, `TMUX`, `TMUX_PANE`,
    `PATH`, `PATHEXT`, `NODE_OPTIONS`, `BUN_OPTIONS`,
    `CLAUDE_CODE_PLUGIN_DIRS`, `LD_PRELOAD`, `LD_LIBRARY_PATH`, a `DYLD_`
    name, `BASH_ENV`, `ENV`, `ComSpec`, `SHELL`, `CLAUDE_CODE_SHELL`,
    `GIT_SSH_COMMAND`, a `GIT_CONFIG_` name, `CARGO_MAKEFLAGS` and
    `CLAUDE_CODE_TEAMMATE_COMMAND`.
  - A non-empty list is shown before the session starts: in the fleet banner,
    as one stderr line on a plain `--allow-ctl` launch, and by `atrium config
    path` (which now also says why a config file does not load). Names that
    move where settings are read from or where traffic goes
    (`CLAUDE_CONFIG_DIR`, `HOME`, `USERPROFILE`, `APPDATA`,
    `ANTHROPIC_BASE_URL`, anything ending `_PROXY`, `NODE_EXTRA_CA_CERTS`,
    `SSL_CERT_FILE`, `SystemRoot`) are listable and follow a `WARNING:`.
- **A dropped variable that mattered is named.** Each assignment on the line
  that is neither applied nor listed is compared with the value the teammate
  has anyway; the ones that differ are named in one line on the bar, in the
  reply and in the audit log (`teammate researcher: 2 variable(s) from the
  lead were not passed on: ANTHROPIC_BASE_URL, HTTPS_PROXY; add them to
  teams_env to pass them`). Names only, at most eight and a count. A variable
  the lead's identity sets is never compared or named (the answer would test
  a guess of a credential), and on Windows the case variants of a name are
  one comparison.

### Changed
- **The launch says which path handles a named teammate, and no longer
  announces teams it cannot deliver.** The fleet banner's `teams: Claude
  Code's teammates land as panes (teammateMode auto or tmux)` was printed
  whenever the tmux shim was on. With the mod on that is not what happens (the
  mod takes over the Agent tool and opens the pane itself), and Claude Code's
  own teams need `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`. The line now says
  one of: `named subagents and teammates become atrium panes through the mod
  (subagents: panes)`; `the mod is off; Claude Code's own teammates land as
  panes through the tmux shim`, with `teams also need
  CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1 in the environment or in Claude
  Code's settings (atrium cannot see it in its environment)` when the variable
  is not in atrium's environment; or that subagents and teammates run inside
  their agent and are not visible to atrium. It names the `subagents` policy
  in force, and is also printed by a plain `--allow-ctl` launch of claude and
  by `atrium mod status`. Whether the mod will be on is decided as the launch
  decides it (the breaker's record against this Claude Code and this mod
  included); where the first claude pane has yet to settle it, the line says
  teammates "are expected to become" panes.
- The preflight's line for a mod that is not installed now reads `mod: not
  installed at <dir>: claude panes report status by inference and their
  subagents are not panes; `atrium mod install` adds it`; with a yes kept it
  says the folder is written when the first claude pane starts, and is not a
  warning.

### Fixed
- **The mod's `/atrium` pane and its `atrium_list`, `atrium_status`,
  `atrium_board_*` and `atrium_bus_feed` tools read real replies.** The mod
  ran `atrium ctl` without `--json`, and those verbs print a table for a
  person: the pane never showed the board or the feed, and the tools handed
  the model the table inside an `err` field. It passes `--json` now.
- **A file an item owns can be created in a folder that does not exist yet.**
  The mod's file guard refused a path it could not resolve; it compares such
  a path by its text now, so the files atrium named still decide.
- **A subagent is not refused without something to use instead.** Under the
  `panes` policy the mod refused the Agent tool even when its own
  `atrium_subagent` tool had not been registered; it leaves the engine alone
  then, and when the session's mod has been backed out. `atrium_subagent`
  no longer waits thirty minutes on a pane that has no mod to answer with:
  it closes the pane and names the Agent tool.
- **Claude Code's split-pane teams work again with Claude Code 2.1.325.**
  That release starts a teammate differently: it splits with the placeholder
  command `cat`, styles the pane, then sends `respawn-pane -k -t %N --
  '<one shell command line>'`. Under atrium the split was refused (`cat` is
  not an agent) and `respawn-pane` was not served, so no teammate pane opened.
  Both are served now, and 2.1.289's way (the teammate's command on the split)
  still is. The sequence and the command line were read from the code inside
  the installed 2.1.325 binary; the tests carry its command lines as fixtures
  and drive the sequence through the real shim with a stand-in lead.
  - **Seen running, once:** a live Claude Code 2.1.325 lead on Windows (the
    mod off, `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`, a headless fleet at
    `automode`) started one named teammate with its Agent tool. The audit log
    showed the placeholder, the request and the decision; the teammate
    started, bound and ran, and Claude Code's team file recorded it as pane
    `%1` on the tmux backend. **Not seen:** the teammate's message arriving
    back at its lead, anything on Linux or macOS, a second teammate,
    `--agent-type`.
  - `split-window … -- cat` opens a **placeholder**: a pane running atrium's
    own binary in a mode that only waits (`atrium --tmux-hold`), placed like
    any teammate split, a child of the lead, with no token and no ctl
    environment. The request is `ctl spawn --here --hold`, which names no
    command and is granted only to a claude agent's pane that may create
    teammates, under the depth and pane caps. `cat` is still not spawnable.
  - `respawn-pane` is `ctl respawn <pane> --teammate <line>`: the placeholder
    becomes the teammate and keeps its pane id, so Claude Code's later
    `kill-pane -t %N` reaches it.
  - With atrium's mod installed and on, the mod takes over the Agent tool and
    this path is not used; it is the path for the mod off and `teams` not
    `off`.
  - Needs nativelite-tmuxproto 0.4.0 (`respawn-pane`, the placeholder, and a
    parser for the command line).

### Security
- **A teammate's command line is parsed, vetted and rebuilt by atrium; it is
  never run.** On a real tmux the line is handed to a shell, so whoever holds
  the lead's pane chooses the teammate's program, environment, directory and
  permission flags. Under atrium, where a pane's request is held to the
  session's trust:
  - the line must fit one grammar (`cd <dir> && env <NAME=value>… <program>
    <flags>`, with Claude Code's Linux cgroup prefix recognised and dropped);
    any shell construct outside a quote refuses the launch, on every platform.
    A line over 24 KiB is refused by the shim before it is sent (a lead with a
    very large inline `--mcp-config` sends one);
  - only a **live placeholder the calling pane's own process made** can become
    a teammate, once. No request re-points a pane that already runs a
    command, a plain `ctl respawn` refuses a placeholder, and a placeholder
    whose lead was respawned or has exited can no longer be claimed;
  - a placeholder takes **no text at any trust**, `skip` included: a `send` to
    it is refused, a wake skips it, and anything queued for its pane id is
    dropped when its teammate starts;
  - the **program** is the lead pane's own recorded program (its `argv[0]`,
    none of its arguments), pinned as a spawn of the caller's own kind is, a
    relative path made absolute against atrium's own directory.
    `CLAUDE_CODE_TEAMMATE_COMMAND` and a launcher setting are not honoured: a
    line whose program is not a claude is refused;
  - the **flags** come from a closed table read from 2.1.325. The teammate's
    identity flags pass with each value held to a shape; `--disallowed-tools`
    rules join atrium's own deny list (one it cannot carry intact refuses the
    launch); `--settings`, `--managed-settings`, `--setting-sources`,
    `--plugin-dir`, `--plugin-dir-no-mcp`, `--plugin-url`, `--mcp-config`,
    `--project-config-root`, `--proactivity`, `--chrome` and, for now,
    `--agent-type` are dropped and named in the reply; an unknown flag, a
    positional argument or a value outside its shape refuses the launch with a
    message that names the flag and says the installed Claude Code is
    probably newer than this atrium;
  - the **permission mode** is a request. `acceptEdits`, `auto` or a skip
    gives the lower of it and the lead pane's own mode, capped at the launch
    trust. `plan` (or `--plan-mode-required`) is always `plan`: where atrium
    governs nothing it still starts the teammate with `--permission-mode
    plan`. `default` and `dontAsk` are passed on as written, unless the lead
    pane is held to `plan`. A teammate is never less held than its lead, its
    session or its own request;
  - the **directory** is the lead pane's own and no other, compared by real
    path: a teammate starts where its lead is. A directory of the request's
    choosing, a subdirectory of the project included, is refused;
  - two audit rows per launch, with flag names and counts. They carry one
    value from the line, the role (`--agent-name` after its shape check), and
    nothing else: not the verify key, not a path, not a variable's value.
- **A teammate's environment is what atrium gave its lead, not what the line
  says.** In order: the lead pane's identity (by name, resolved again), its
  fleet context variables and its program, all from atrium's own record of
  the lead; `CLAUDECODE=1`, `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` and the
  task-list id; then the variables on the new `teams_env` list; every other
  assignment on the line is dropped. A request cannot name an identity.
- **Open, and said in the docs with the live test for each:** whether an agent
  definition named by `--agent-type` can outrank the permission mode atrium
  passes (so the flag is dropped), and whether a process holding the lead
  pane's token could approve a teammate's permission prompts through the team
  mailbox, since the verify key arrives on the line. atrium's ceiling on a
  teammate is the permission mode it passes; Claude Code's in-team approval
  flow is outside what atrium can bind.

## [0.47.0] - 2026-11-15

### Added
- **`atrium ctl command <target> /<name>`: run one slash command in a
  teammate's pane.** The name is typed as its own prompt line, with no
  header, and submitted once the pane is at its prompt (through the mod's
  inbox where a pane has one). It is delivered only when the name is on the
  session's command allowlist, to an agent's pane, in the caller's own subtree
  (the same scope as `send`), at any trust; there are no arguments in this
  release, and `!` is not expressible. An operator needs `command` in its
  token entry. Audited with the name. `mod`'s subagent tool also closes the
  pane it opened when its own task send is refused, instead of leaving an idle
  agent behind.
- **`commands`: the slash commands `ctl command` may deliver.** An array in
  the user config and in a fleet (`"commands": ["/compact", "/clear"]`), empty
  by default. A fleet's list replaces the config's, an empty one included, and
  the launch banner shows it. Each name is `/` then 1 to 64 of
  `a-z A-Z 0-9 _ - :`, checked when the file is loaded; no ctl request can add
  to the list. Each entry is a grant to every pane that can reach another:
  `/permissions`, `/add-dir`, `/plugin` or a custom command there hands the
  sender whatever that command can change. A session recovered with
  `atrium recover` uses the config's list.
- **Running atrium in a container, documented** (`docs/containers.md`): one
  session per container, the fixed control socket, `ctl ping` as a liveness
  probe and `ctl metrics` behind a sidecar, operator tokens from a mounted
  secret (and why it must be copied to an owner-only file first), the
  container's memory limit as the hard limit where atrium owns no cgroup, and
  what to persist. `docs/trust-and-security.md` gains the operator item.
- **Operator tokens: a control-plane credential for a caller that is not a
  pane** (#24). `--operator-token-file <path>` (the first argument; anywhere
  among `fleet up`'s and `recover`'s flags) or `ATRIUM_OPERATOR_TOKEN_FILE`
  names a JSON file of operators, each with a `name`, a `token` and the
  `verbs` it may use. A request that carries a matching `operator_token` may
  use those verbs on any pane of the session and is audited as
  `operator:<name>`, allowed or refused; a token that matches nobody is
  audited as `operator:?`. Nothing is granted by default and there is no
  wildcard: `answer`, `asked` and `who`, which return model output, work only
  when the entry names them, and a pane's own verbs (`hello`, `report`,
  `whoami`, `inbox`, `bus sub`, `bus unsub`) are refused for every operator.
  An operator's text is typed into agent panes only: `send` and `ask` are
  refused for a pane running a shell or any other program, a `send` may not
  open with `!` or `/`, and its `bus pub` wakes the agent panes subscribed to
  the topic (a pane it only addresses with `--to` when the entry also names
  `send`). An operator's `spawn` is a top-level caller's without privilege:
  a bare command name (no path), capped at the launch trust, under the agent
  allowlist, the argv vetting and the depth and pane caps, with no identity
  but the session's own. `ping` and `metrics` answer an operator token as
  they answer no token, unrecorded. A token file without the control plane
  on, and the flag anywhere it would be dropped (before `ctl`, after another
  flag or after the command), are startup errors. The file is read
  once at startup and atrium refuses to start on one that is, on unix, not
  owned by its user or open to group or others, or that holds a token under
  32 characters, a repeated name or token, or an unknown key or verb. The
  token is compared in constant time, lives in its own request field (a pane
  token is never accepted as an operator token, nor the reverse; a request
  with both is refused), is removed from the environment panes inherit, and
  is in no log or reply. Every field an operator sends is bounded and checked
  for control characters before use. Client: `atrium ctl
  --operator-token-file <path> [--operator <name>] <verb> …`. What the file's
  permissions do and do not protect against is in `docs/control-plane.md`.
- **`by` in an audit entry** (additive): `"by":"operator:<name>"` on an
  operator's entry, whose `caller` is `null`. A pane's entry is unchanged.
- **`atrium --version --json`.** One object on one line for a script or a bug
  report: `{"version":"…","commit":…,"target":"…"}`. `commit` is twelve
  hex characters of `HEAD` when the binary was built in a git checkout of
  atrium (a std-only `build.rs` asks git), or the `ATRIUM_BUILD_COMMIT` a
  packager set, and `null` otherwise (a crates.io install). It is the commit
  the tree was at; local changes on top are not reported. `target` is the
  triple rustc was given. Plain `--version` is unchanged.
- **Said once in the bar: "running inside tmux; outer TMUX hidden from
  panes"**, when atrium started inside a real tmux and kept its `TMUX` from
  the panes (#22).
- **A ctl socket named while the control plane is off is said, not silent.**
  `--ctl-socket` or `ATRIUM_CTL_SOCKET` names the endpoint and does not open
  it; without `--allow-ctl` atrium prints one line and binds nothing.
- **A stable, configurable ctl endpoint: `--ctl-socket <path>` and
  `ATRIUM_CTL_SOCKET`** (#23). The endpoint was always named after the process
  id, so a helper outside the session had to search the temp directory and
  could not tell two sessions apart. The flag (which wins) or the variable now
  names it: an absolute socket path on unix, a named-pipe name on Windows.
  Panes receive the chosen address as `ATRIUM_CTL`. A path another session is
  serving on is refused and the launch fails with a line saying so, before the
  terminal is taken; a stale socket file left by a killed session is taken
  over; a file that is not a socket is never removed. A path with a comma is
  refused (the tmux shim's `TMUX` value cannot carry one). The `0600` mode and
  the same-user peer checks are unchanged. Needs nativelite-ipc 0.2.2, where
  the live-versus-stale decision lives.
- **A discovery file for the running session's endpoint.** Every ctl session
  writes `ctl/<pid>.endpoint` under the per-user state directory, removed on
  exit and treated as stale when its endpoint no longer answers. `atrium ctl`
  outside a pane, with no `ATRIUM_CTL`, uses it when exactly one session is
  running (token-free reads only, since no pane token comes with it).
- **`atrium ctl ping` and `atrium ctl metrics`, two token-free reads for a
  host that runs atrium unattended (a container, a supervisor).** `ping
  [--timeout <ms>]` exits `0` only when the session's run loop answered, and
  prints its reply, `{"ok":true,"atrium":"<version>","uptime_ms":N}`;
  otherwise it exits `1` with one line on stderr: no endpoint, connection
  refused, or timeout. It asks once (on Windows the other verbs retry a
  missing pipe name for up to 30 s), and the whole exchange (connect, write,
  read) is bounded by the timeout, 1000 ms by default and 30000 at most, so
  it is safe as a liveness probe.
  `metrics` prints the Prometheus text exposition format: `atrium_build_info
  {version="…"} 1`, `atrium_uptime_seconds`, `atrium_panes{state="…"}` (one
  series per status word plus `unbound`, zeros included),
  `atrium_wakes_delivered_total`, `atrium_held_inboxes`, `atrium_bus_depth`,
  `atrium_bus_last_seq` and `atrium_open_decisions`; `--json` prints the raw
  reply with the same numbers. The only labels are the version and the fixed
  state names, never a pane's role or title. Neither verb repaints, and
  neither is written to the audit log, which a probe every few seconds would
  otherwise fill. Both reply shapes are pinned by `golden_*` tests.
- **Headless sessions: `atrium fleet up <name> --headless [--size
  <rows>x<cols>]`.** A fleet runs with no terminal on stdin or stdout, for a
  service manager, a container or a job runner. No raw mode is entered,
  nothing is read from stdin, stdout is never written to (frames are dropped
  where they are made, so a full or closed pipe cannot stall the loop and a
  log file gets no escape sequences), and nothing asks a terminal for its
  size: the panes are laid out at `--size` (default `50x200`; rows 3 to 500,
  columns 10 to 1000). The panes and their emulators run as they do attached,
  so the ctl reads, sends from the session's own panes, the board, the bus
  and the session snapshot all work (from outside a pane, a write needs an
  operator token). What the status bar would have flashed goes to stderr, one line
  each. `--headless` is refused, with the reason, without the control channel
  (`--allow-ctl` or the fleet's `allow_ctl`: nothing else could reach the
  session), without `ATRIUM_YES=1` (nobody is there for the banner's Enter),
  at the `skip` posture whatever is set (full bypass is confirmed by a person
  at a terminal, and `ATRIUM_YES` never stands in for that), and when the
  endpoint cannot be bound. The resume offer is not made. The session ends when its last pane
  exits or on a termination signal (`SIGTERM`, `SIGINT`, `SIGHUP`; on Windows
  Ctrl+C, Ctrl+Break or the console closing, taken by a handler installed for
  headless sessions only), through the teardown an attached session runs.
  Flags go after the fleet's name (`atrium fleet up <name> --headless`); the
  `atrium <flags> up <name>` alias does not take them. `atrium attach` is not
  part of this: a headless session is reached through `ctl` only. The run loop
  now runs on a host (`run_loop::Host`: the attached terminal, or nobody),
  the seam an attach can plug into; an attached session asks its terminal
  exactly what it did before.

### Changed
- `ctl spawn --role` refuses, for every caller, a role that reads as an
  operator's label on the board and the bus: `operator`, anything starting
  `operator:`, and their look-alikes (padding, characters that do not show,
  a non-ASCII letter standing in for a Latin one, a mark drawn like a colon).
  `operators`, `operator_2` and `team:alpha` are ordinary roles.
- The audit note of a request that does not parse is the parse error's own
  words, without the request value it quotes (`unknown command`, not
  `unknown command "…"`). The reply to the caller is unchanged.
- `ctl::Request`'s `Debug` output shows `<redacted>` for a pane token.

### Security
Ways a pane could step over the session's trust ceiling through the control
plane, in every release that has one (`--allow-ctl`, up to and including
0.46.0). Each needed a pane token, which every pane of a ctl session holds;
none needed anything else. They are behaviour changes: each refusal says why
and what to do instead.

- **`ctl spawn` takes a bare command name, from every caller, and on Windows
  runs the file it names on `PATH`.** The agent allowlist reads a command by
  its file stem, and a command with a path separator is run as given. So an
  agent held to `plan` or `accept` could run
  `atrium ctl spawn -- \\host\share\claude.exe` (or `./x/claude.sh`,
  `/tmp/claude`): it passed as `claude`, and what started was a program of the
  agent's choosing that ignores the posture flags atrium appends. A name with
  an extension did the same on Windows: `claude.bat` (or `claude.exe` where
  claude is an npm shim, or `claude.`) passed as `claude`, was found nowhere
  on `PATH`, and was run by `cmd.exe` from the pane's working directory, so a
  text file in the project was enough; so did the name of an agent that is not
  installed, which the system looked for in atrium's working directory. Now
  the command a spawn request names must be 1 to 64 of `A-Z a-z 0-9 _ -`, not
  starting with `-` (no `/`, `\`, `:` or `.`); atrium resolves it itself, on
  every platform, over the absolute directories of `PATH` (relative and empty
  entries are not searched: on macOS and Linux the child looked a bare name up
  after changing into the pane's directory, so `./node_modules/.bin` ahead of
  the real entry let a pane plant `node_modules/.bin/codex`), spawns that file
  by its full path, and refuses a name it does not find. Not changed: a fleet file's `cmd` may still be a path (a person writes
  the file and the banner shows it); `respawn` replays a pane's recorded
  command, and no request can alter that record; a spawn with no command still
  starts the caller's own kind. To keep a path: put the command in a fleet
  file, or its directory on `PATH` where atrium is launched. If you spawned
  `claude.cmd` or `claude.exe` by that name, spawn `claude`.
- **A pane's `send` is not typed into a pane that is not an agent's, below
  `--trust skip`.** `send` types its text into the target and submits it. A
  root pane reaches every pane, a fleet may declare shell panes, and a plain
  `atrium --allow-ctl` hosts your shell as pane 0: an agent in a root pane
  could `ctl send 0 "curl … | sh"` and have the shell run it, at any trust. A
  `send` whose target was not spawned as an agent CLI (`claude`, a claude
  alias, `codex`, `gemini`, `aider`, `cursor-agent`) is now refused unless the
  session was launched at `skip` (no `--trust` counts as below `skip`). One
  case is still taken: a pane whose own mod declared `inbox` collects its
  deliveries itself and is never typed into; if that mod goes before it
  collected, the delivery is dropped and the bar says so. The same rule,
  without the two exceptions, already held for operators. To keep the old
  behaviour: launch at `--trust skip`, or type into the shell yourself (the
  keyboard is not a ctl caller and is unaffected). A command you allowed with
  `ATRIUM_CTL_ALLOW` is not an agent for this.
- **A bus wake is not typed into a pane that is not an agent's, below
  `skip`.** A wake is one framed line, typed and submitted, and only control
  characters are taken out of its body: a shell handed
  `[atrium bus #7 …] done & calc` runs `calc` (cmd.exe), and `$(…)` or a
  backquote does the same in `sh`. That held for a pane's `bus pub` and for
  the collision and respawn decisions atrium posts from what panes report,
  which in a plain `atrium --allow-ctl` were addressed to the root shell. Such
  a wake is now skipped, and the publisher's reply says so (`"note": "not
  woken: pane 0 is not an agent's pane …"`, with that pane left out of
  `subscribers`); the event is still on the bus, for `bus feed` and the
  decisions panel. At `skip` a wake is typed into a shell as before, `&`
  included: nothing is gated there.
- **Every `ctl send` into an agent now starts with an attribution header.**
  Claude Code runs a prompt that starts with `!` as a shell command, with no
  model decision and no permission prompt, and reads `/` as a command of its
  own, `#` as a memory note and `@` as a mention. So a lead held to `plan`
  could `ctl send <worker> "!rm -rf x"`, or `"/permissions"`, into any pane of
  its subtree. What is delivered is now `[atrium: from <label>] ` and then
  the text. The label is the broker's record of the sender: `pane 3 (lead)`
  for a pane (its ctl id first, the number `ctl send` takes, then its role;
  `pane 3` when it has none) or `operator:<name>`. A role cannot close or
  forge the frame. On an empty prompt no character a caller chose is the
  first one, so a text may start with anything and is read as text; nothing
  is refused for how it starts, and the operator's rule against a leading `!`
  or `/` is gone with the reason for it. The header is on a pane's send to
  itself and on a send handed to a mod's inbox too. If something of yours
  parsed a delivered send by its first characters, it now finds the header
  first. `ctl spawn` now refuses `atrium` as a role, as it does `operator`.
- **Neither of atrium's frames can be forged in a send or in a wake.** The
  bus frame (`[atrium bus #…`) was defanged in a wake's own fields only, in
  that exact spelling. In every caller-supplied text that reaches a prompt (a
  send's text; a wake's body, detail, sender label and topic; the names in a
  decision atrium posts) an opening square bracket or a look-alike that is
  followed, after any whitespace or hidden characters, by `atrium` in any
  case now becomes `(`. So a wake, which travels up the tree and to every
  subscriber, cannot carry a `[atrium: from operator:x] …` line, and a send
  cannot carry a second bus line.
- **One `send` is one prompt, and one delivery at a time per pane.** A line
  break inside the text can no longer submit and let the next line open a
  fresh prompt. Into claude and codex on macOS and Linux (and an agent CLI
  whose app turned paste mode on) the text travels as one bracketed paste, as
  before. Into every agent's pane on Windows, and elsewhere into an agent CLI
  that is neither and did not ask for paste mode, each line break is now
  written as ` ↵ ` and a tab as a space, so the text arrives as one line;
  before, the raw line breaks were typed. A pane whose mod takes its inbox
  still gets the lines, and a pane that is not an agent's (a `skip` session)
  is typed into exactly as before. Two deliveries for one pane that became
  ready in the same moment were both typed before either Enter, so two sends
  merged into one prompt; now a delivery waits while another for the same
  pane is between its first byte and its Enter, and 1.5 s after it.
- **A pane's `send` is plain text, below `skip`.** It carried any control
  character unfiltered: `ESC [ Z` (Shift+Tab) cycles Claude Code's permission
  mode, `ESC [ 201 ~` ends a paste early, Ctrl+C, Esc and the arrows drive a
  dialog. Refused now, like an operator's always was: no control character but
  a newline and a tab (`\r\n` is taken as a newline; a carriage return on its
  own is refused), and none of the characters that do not show as themselves
  (bidi marks and overrides, zero-width characters, the soft hyphen, Hangul
  fillers, variation selectors, tag characters; the list is in
  `docs/control-plane.md`). At `skip` a pane's text is not vetted.
- **A delivery is no longer typed into a claude or codex pane that never
  showed its prompt, and a dropped delivery is reported.** A claude or codex
  pane with no status yet is typed into once its prompt hint is on screen. If
  the hint had not appeared after 300 s the text was typed anyway, into
  whatever the pane was showing (a sign-in, a trust question), where a digit
  picks an option and the Enter confirms it. That delivery is now dropped. A
  dropped delivery (this one, one whose target exited, one for a pane text may
  no longer be typed into) is said on the bar, recorded in the audit log as
  `delivery-dropped` under its sender, and announced to a sending agent pane
  by one `fyi` on the `atrium` topic. What a delivery can still be typed
  into is listed under the limits below.
- **A slash command needs a list you wrote.** With the header, `ctl send
  <pane> /clear` is text. The way to run a slash command in a teammate is the
  new `ctl command` (below), which delivers only names on the session's
  `commands` allowlist, empty by default. To keep what a lead did before, list
  the commands it used: `"commands": ["/compact", "/clear"]`.
- **An argument of a spawned agent's command may not open with `!`, `/`, `#`
  or `@`**, below `skip` for a pane and at any trust for an operator: a
  positional argument is the new agent's first prompt, and no header can go in
  front of it. `ctl spawn -- claude "!rm -rf x"` was the same step over the
  ceiling. Spawn the agent and `send` it the text instead. A command allowed
  with `ATRIUM_CTL_ALLOW` keeps its own arguments (`cmd /Q`).
- **The audit log keeps no raw request text.** A request is recorded whether
  or not it carried a credential, and its detail was built from its fields as
  sent: `hello mod=<an escape sequence>` with no token put the sequence in the
  log and in the terminal of whoever read it, and a 60 KiB `target` filled it.
  Every field is now scrubbed of control, direction and zero-width characters
  and cut to 128 characters (a list shows eight items; a `who` path keeps its
  end, the file name), and every entry's `detail` and `note` are scrubbed and
  cut to 512 where the entry is made, for all callers. Ordinary entries read
  exactly as before.

Not closed by this, and documented as limits (`docs/control-plane.md`, "What
this does not cover"): the header is first only on an empty prompt, and a
human's draft untouched for 300 s has a delivery appended to it; an idle
agent showing a picker of its own, and gemini, aider or cursor-agent two
seconds after their screen went still, are typed into whatever they show;
`PATH` is trusted as set, an absolute entry inside the project included; on
Windows an npm-installed claude is a `.cmd` shim that starts `node` by name,
which `cmd.exe` looks for in the pane's working directory first; and
multi-line text into a Windows agent pane without the mod arrives as one
line.

### Fixed
- **An outer tmux no longer reaches a pane (#22).** Started inside a real
  tmux, atrium inherited `TMUX` and `TMUX_PANE`, and every pane without
  atrium's own shim (ctl off, not claude, `teams: "off"`) inherited them in
  turn, so Claude Code's agent teams there split the outer tmux window. The
  hosting process now drops both at startup, before any pane exists; the only
  `TMUX` a pane can carry is the one atrium's shim sets. The shim itself and
  `atrium ctl` run inside a pane and are left alone.

## [0.46.0] - 2026-11-09

### Added
- **A pane's own title, bell and notification, from nativelite-vterm 0.5.6's
  notices.** The emulator now reports what a program says rather than draws
  (`vterm::Notice`: `OSC 0`/`2` titles with xterm's title stack, a bare
  `BEL`, `OSC 9` toasts, `OSC 9;4` progress), read once a tick in the
  attention phase, for every pane, tiled or passthrough. The pane's title is
  its badge after the name in the tile label and the bar entry (`2:claude
  [fix tests] ?`), scrubbed like every OSC payload, cut to 24 characters, and
  left out when it only names the program again (ConPTY re-emits
  `C:\WINDOWS\system32\cmd.exe` for a `cmd` pane). A `BEL` from a bound agent
  pane, or an `OSC 9` notification from any pane, rings the host like a pane
  newly waiting on you, under the same 30 s per-pane cooldown, so an agent
  that rings as it asks is heard once; the notification's words become the
  toast (`atrium: builder · build green`), and the title's state word does not
  change, because a bell is a moment, not a state. A pane's progress report is
  dropped: the host's tab indicator follows the fleet's state. Requires
  nativelite-vterm 0.5.6.
- **Certainty status for codex panes, the way claude panes got it in 0.43.0.**
  A codex pane in a ctl session reports its own status through codex's hooks
  instead of waiting for the transcript inference: `UserPromptSubmit` and
  `PreToolUse` report `working`, `PermissionRequest` (which codex runs before
  its approval prompt) `waiting-approval`, `Stop` and `Interrupt`
  `waiting-prompt`, `SessionEnd` `ended`, each hook `atrium ctl report
  status=… --quiet` with the pane's own token. No file is written anywhere:
  codex reads a `[hooks]` table from every enabled config layer and its `-c`
  overrides are one, so the pane's command line carries one
  `-c hooks.<Event>=…` override per event (`atrium::codex_hooks`), and the
  hooks live and die with the pane. They ride on the
  `--dangerously-bypass-hook-trust` atrium already passes at any posture but
  `off` (0.42.0), since codex runs an unreviewed hook only under it, and are
  never added without it; a command line that overrides the `hooks` table
  itself is left alone. Verified against the codex source and the installed
  0.163.0 binary (`docs/agent-status.md`), not against a live login.
- **A soak harness for the held inbox and the waking control channel**
  (test-only; `tests/atrium/soak.rs`, ignored by default). `ATRIUM_SOAK_SECS=600
  cargo test --test atrium soak -- --ignored --nocapture` (or `python dev.py
  soak`) runs atrium `--allow-ctl -n 8` in a pty with every pane registered as
  a modded pane holding `inbox --wait` open, a lead sending a numbered marker to
  a random pane twice a second and a token-free host asking `list` five times a
  second, and samples the process's working set and handle count every 5 s. It
  fails on RSS or handle growth over 20 % from the minute-1 sample, a send not
  received within 10 s, a host request over 5 s or refused, or a final `list`
  slower than 1 s, and prints the table `benches/README.md` records under
  "Soak". The 0.44.0 hold path had one e2e (a single waiter, one send) and no
  measurement of what eight waiters do to the process over time.
- **Claude Code's own teams show their task list in the overview.** When a
  claude pane leads one of Claude Code's agent teams (its teammates arrive as
  atrium panes through the tmux shim), the overview (`Ctrl+A o`) lists the
  team under the lead's row, one line per task: `[ ]` pending, `[~]` in
  progress, `[x]` completed, with the owner and what still blocks it; a
  teammate's row shows its current task as the caption when its mod gave
  none. atrium derives the team's name from the lead's session id
  (`session-` plus its first eight characters) and reads Claude Code's own
  files under `~/.claude/teams/<team>/` and `~/.claude/tasks/<team>/`
  (`$CLAUDE_CONFIG_DIR` honoured), only while the overview is open, at most
  once a second, re-reading only a file whose stamp changed; it never writes
  them. New `atrium::claude_teams` module.

## [0.45.1] - 2026-11-09

### Fixed
- **A token-free `bus feed` returned nothing.** The host-read surface
  documented in 0.43.0 lists `bus feed` among the token-free reads, but a
  caller-less request was served as the operator, who subscribes to nothing,
  so a host following the doc got an empty feed every time (reported by the
  fwterm client). A caller-less feed now carries every event past `since`,
  as the sidecar does; a pane's feed is unchanged.

## [0.45.0] - 2026-11-09

### Added
- **Proportional splits: `ctl spawn --here --size <N%|N>`, and the tmux shim
  honours `-l`.** A split node in the layout tree can carry a ratio, the share
  of its span given to its first child; `--size 70%` splits the anchor pane
  alone and gives the new pane 70 % of it (`--size 20`: that many columns),
  freezing the splits above it so nothing else moves. Ratios are relative, so a
  terminal resize keeps the share, and a later plain `--here` spawn or `"` /
  `%` split re-grids only the leaf-count region around its anchor, keeping
  every ratio; a ratio goes only when the pane its split was made for closes.
  Claude Code's first teammate (`split-window -d -t @0 -h -l 70%`) now takes 70
  % of the lead's window and the lead keeps 30 % while later teammates (`-t %N
  -v`) tile inside the 70 % half, as under tmux; the `-l` used to be accepted
  and ignored. The interactive splits still make equal splits (no key sets a
  ratio), and a `--here` spawn with no `--size` is unchanged.

### Changed
- **The Rust floor is 1.81** (`rust-version`; issue #6, one step of the
  gradual walk from 1.70). 1.81 brings `reason = "..."` and `#[expect]` on
  lint attributes, so clippy's `allow_attributes_without_reason` is now on
  (deferred in d33a784 for want of it): every `#[allow]` in the tree states
  the real reason it is there, and the one lint that fires on every target
  (`while_let_on_iterator` in `panels::wrap_to`) is an `#[expect]`, which
  warns the day the code stops needing it.

### Fixed
- **Linux e2e flake `session::command_prompt_cancels_and_opens_a_window`**
  (issue #8; test-only, no change to atrium). The test waited for the raw
  passthrough bytes `sub-\r` from the window the command prompt opened, but a
  new window's pane is passed through only once it has painted, and the bar
  announces it a tick or more before that first repaint. Keys typed in that
  gap are answered into the emulator and drawn by the repaint
  (`ESC[3;1Hsub-ESC[4;1H$`), so the bytes never crossed the terminal although
  the reply was on screen; under WSL it failed about two runs in three. The
  test now matches the reply as rendered screen content, typed with shell
  quoting so only the reply contains it, the way afda305 fixed the same class.
- **A dead ctl channel is said once on the bar, not swallowed** (0.44.0
  review). `nativelite-ipc` 0.2's `poll` returns `Err` on every tick once the
  accept thread has died; the run loop broke out of it silently and kept
  polling. It now flashes `ctl channel lost: <why>; restart atrium to bring
  it back`, lets the listener go — which unlinks the endpoint, so `atrium
  ctl` fails fast instead of knocking on a door nobody answers — and so
  says it exactly once.
- **Two Linux lib-test races** (issue #9). Every atrium test that moves a
  process-wide variable (`XDG_CONFIG_HOME`/`APPDATA` in `fleet::locate`,
  `CODEX_HOME`/`ATRIUM_GEMINI_ROOT` in `vendors`) now goes through one
  `test_env::EnvGuard` — one crate-wide mutex, restore on drop, panic
  included — and the config test that compares the two global paths reads
  under the same guard. The ipc never-reads timing test is fixed in
  `nativelite-ipc` (its changelog).


## [0.44.0] - 2026-11-08

### Added
- **The ctl channel wakes the run loop on connect, and `atrium ctl inbox
  --wait` is held until a delivery lands** (issue #15). The endpoint is bound
  with `nativelite-ipc`'s `bind_waking`: an accept thread rings the loop's
  doorbell the moment a client connects, so a request is served when it
  arrives rather than on the next 20 ms tick, and nothing is retried per tick
  to notice one (the per-tick poll stays as the fallback). `inbox --wait` from
  a pane whose mod declared `inbox` is parked when nothing is queued and
  answered, with the usual `inbox` reply, as soon as a `send`, a bus wake or an
  `ask` is queued for that pane; after 60 s unanswered it gets the empty reply
  and the client asks again. A held request that delivers is recorded in the
  audit like a poll that found something; a timeout is not. The Claude Code mod
  keeps one `inbox --wait` open in place of its 1.5 s poll, re-issuing it after
  each reply, and falls back to the poll on an atrium that answers at once (an
  older broker or client that does not know the flag).

### Changed
- **The `ctl` control channel is the shared `nativelite-ipc` crate.** The
  transport (`src/ipc`: the Windows named pipe with its SDDL and first-instance
  flag, the `0600` unix socket with its peer-uid check and endpoint tripwire,
  the one-line framing, the non-blocking listener with bounded and deadlined
  replies) moved to `nativelite-ipc` 0.1 (an org crate, zero dependencies) so
  atrium and fwterm serve one hardened channel; `src/ipc.rs` is now a facade
  that names atrium's endpoint and keeps the four exploit replays against the
  real binary. Endpoint names and the wire are unchanged, with one exception:
  the refusal for an oversized reply says `{"ok":false,"err":…}` like every
  other refusal; it used to say `"error"` (atrium issue #14).

### Added
- **`atrium ctl spawn --here --beside <pane>`, and the tmux shim honours
  `split-window -t %N`.** Claude Code's first teammate splits the window
  (`-t @0 -h -l 70%`) and each later one splits an existing teammate's pane
  (`-t %N -v|-h`); the shim dropped the target and placed every teammate
  beside the lead. `nativelite-tmuxproto` 0.3.0 carries the target and the
  size, and the shim now sends `--beside <agent id>` for a pane target, so the
  re-grid anchors on that teammate; a pane outside the caller's window falls
  back to the caller and the reply's `note` says so. The `-l` size is
  accepted and ignored: atrium's split tree has no size on a node and `--here`
  re-grids the whole window on every spawn, so every pane gets an equal share
  (atrium issue #17).
- **`atrium ctl spawn --here --no-focus`, and the tmux shim honours `-d`.** A
  `--here` spawn focused the new pane, so a Claude Code lead spawning a
  teammate moved its human's keyboard into the teammate; tmux's `-d`, which
  Claude Code passes on every teammate spawn, means the new pane does not take
  focus. The shim now passes `--no-focus` for it (`nativelite-tmuxproto` 0.2.0
  carries the flag as `detached`), and the verb is there for any caller.
- **The terminal bench measures the ctl repaint fix.** A fourth interactive
  scenario, `atrium, 8 tiled panes + ctl polls`, runs the eight panes under
  `--allow-ctl` with a poller issuing a token-free `ctl list` five times a
  second (what eight modded panes do with their 1.5 s `inbox` polls), and
  `ATRIUM_BENCH_BIN=<path>` points the harness at another atrium, so a
  before/after of one change is one command. The poller finds the endpoint
  by pid through the new `atrium::ipc::address_for(pid)`, which a host
  terminal that started atrium can use the same way. Before/after of 8011dd9
  recorded in benches/README.md (atrium issue #21).

## [0.43.0] - 2026-11-08

### Added
- **No `settings.json` edit to see Claude Code's teammates.** A claude pane
  that carries `TMUX` (a ctl session with `teams` on) is launched with
  `--teammate-mode auto`: split panes when inside tmux, which such a pane now
  is, in-process otherwise. A user's own `--teammate-mode` wins, and the flag
  is added only for a claude of 2.1.50 or newer (`claude --version`; the
  option is hidden from `--help`) (atrium issue #17).
- **The host terminal's title names the session and its state, and a "needs
  you" transition rings it.** `atrium · <name> · <state>` (`? builder needs
  you · 2 working`, `● 3 working`, `○ idle`; the name is the fleet's name or
  its new `title` key, else the project directory), written only when it
  changes, the host's own title saved at startup and restored at exit. A pane
  newly waiting on your approval (per pane, 30 s cooldown) or a decision newly
  addressed to you rings: `BEL`, an `OSC 9` toast, and Windows Terminal's tab
  progress indicator while anything needs you. New `notify` key in
  `config.json` and per fleet: `both` (default), `bell`, `toast`, `off`. A
  pane's own title escapes (`OSC 0/1/2`) are now stripped in passthrough so a
  child never fights atrium for the tab (`src/attention.rs`, 10 unit tests;
  `src/filter.rs`, 4; docs/agent-status.md "Terminal title and the needs-you
  ring"; atrium issue #19, the plan of 2026-09-18).

### Changed
- **The tmux shim's protocol half is the shared `nativelite-tmuxproto` crate.**
  Parsing the argv, expanding `#{…}` formats, splitting the teammate's
  shell-quoted command and running a verb against a pane backend moved out of
  `src/tmux_shim.rs` into `nativelite-tmuxproto` 0.1 (an org crate, zero
  dependencies), so atrium and fwterm parse tmux once; what stays in atrium is
  its backend (`CtlBroker`), the pane environment and the shim file's
  placement. Behaviour unchanged (atrium issue #13).

### Added
- **Certainty status for a claude pane without the mod.** In a ctl session a
  bound claude pane is launched with `--settings <atrium's hooks file>`
  (`hooks/claude-status.json`, written beside the sessions store), whose
  settings hooks run `atrium ctl report status=… --quiet` on
  `UserPromptSubmit`/`PreToolUse`/`PermissionDenied` (working),
  `PermissionRequest` (waiting-approval), `Stop` (waiting-prompt) and
  `SessionEnd` (ended), each with the pane's own token. The yellow border
  lands within one tick of a permission prompt instead of the seven to eight
  seconds the transcript inference needs. A user's own `--settings` always
  wins, and the flag is added only once `claude --help` shows it
  (`src/status_hooks.rs`; docs/agent-status.md "Certainty without the mod").
  `atrium ctl --quiet` prints no reply, so a hook's stdout stays empty.
- **The token-free ctl reads are a documented, stable surface for a host
  terminal.** `list`, `status`, `audit`, `board get`/`list` and `bus
  feed`/`topics` need no token; docs/control-plane.md ("Reading the control
  plane from a host") now states what a host may rely on from 0.43.0 on:
  replies are additive-only, `ok` is always present and
  `{"ok":false,"err":"<text>"}` is the only failure shape, pane ids are stable
  for the session, status words are the agsess vocabulary, and the
  `ATRIUM_BUS`/`ATRIUM_BOARD` sidecars stay as the fallback. The `list` reply
  gains `"atrium":"<version>"`, the answering atrium, so a host keys feature
  expectations on it. Wire-golden tests (`golden_*`, `src/ctl/tests.rs`) pin
  the shapes (atrium issue #20).

### Fixed
- **The agent watch refreshes the sessions on screen, not the whole history.**
  Every refresh (each second with an agent on screen) walked every transcript
  root, stat'ed every known session and read every `subagents/` directory:
  ~35 ms at ~440 sessions, most of atrium's idle CPU. The loop now tells the
  watch which sessions its panes show, and while any pane is bound the thread
  uses `agsess::World::refresh_focused` (nativelite-agsess 0.3.0): it touches
  the bound sessions, those that wrote within the last two minutes, and any
  it discovers (a bound session that appears is found at once; another is
  found through its directory's mtime), and does the full walk only every
  tenth refresh. A bound pane's status is exactly what the full refresh gave;
  a session no pane shows may lag up to ten seconds in the overview and the
  log. With no pane bound every refresh is still full, so an overview over a
  fleet of plain shells sees the same picture as before. Measured in agsess
  on a 500-session fixture (debug build): 47 ms a refresh to 1.5 ms between
  full passes, 6 ms amortised (atrium issue #18, the agsess half; the
  snapshot and index half is the entry below).
- **The agent watch sends the loop a snapshot only when a session changed,
  and status lookups are indexed.** Every refresh (each second with an agent
  on screen) sent a full snapshot, changed or not, and each one cost the loop
  a mod-report overlay and an overview/log repaint; and `status_for` was a
  linear find over the whole session history, asked once per pane per tick.
  Now a snapshot that equals the last one sent is dropped on the watch
  thread, and the snapshot carries an id index (atrium issue #18; the
  agsess-side walk reduction is still open there).
- **The tmux shim read a refused reply's reason from the wrong key.** A
  `ctl` failure is `{"ok":false,"err":…}`; the shim looked for `error` and
  reported "request refused" instead of the reason. Found by the golden row.
- **The board, log and ask overlays redraw in place.** Each repaint began with
  a full-screen clear (`2J`) and a redraw from scratch, which the Windows
  console host shows as a flash and charges as a ~16 ms frame; the overview
  had already drawn in place. A panel frame now passes through
  `redraw_in_place` (`src/panels.rs`): every positioned row is cleared to the
  end of the line after its content and every row the frame did not touch is
  blanked, so stale content is wiped without clearing the screen (atrium
  issue #21).
- **Comments said the run loop ticks every 15 ms; it has ticked every 20 ms
  since 0.34.0** (`src/ipc.rs`, `src/ipc/wire.rs`, `src/orphan.rs`,
  `src/signals.rs`, the ipc tests). `benches/README.md` no longer describes
  the pre-0.4 ansi parser as current, and records a 0.42.0 Windows snapshot
  with what the harness does not measure (the repaint fix has no scenario yet).

## [0.42.0] - 2026-11-08

### Added
- **Claude Code's own agent teams land as atrium panes.** Claude Code's
  split-pane teams do not draw panes: the lead runs a program named `tmux`
  (`split-window -d -t @0 -h -l 70% -P -F '#{pane_id}' -- claude --agent-name …`)
  and reads the new pane's id back, and its backend knows only tmux and
  iTerm2, so on Windows teams fell back to in-process rows inside the lead.
  Under `--allow-ctl`, a claude pane is now born with `TMUX`, `TMUX_PANE` and a
  `PATH` led by a directory holding `tmux` (`tmux.exe` on Windows): atrium's
  own binary under a second name, placed in the per-user state root's `shim/`
  on the first claude spawn and refreshed when atrium is reinstalled. Invoked
  as `tmux`, atrium serves the verbs the installed Claude Code (2.1.289) was
  read to use, each an `atrium ctl` request with the caller's token, so a
  teammate is a child of the lead in the spawn tree, under its trust ceiling,
  with the status border, the overview row, the board and the bus; the pane's
  role is the teammate's `--agent-name`. Served: `-V` (a tmux 3 version),
  `display-message -p`, `list-panes -F`, `list-windows -F`, `split-window`,
  `new-window`, `kill-pane`, `send-keys`; honoured by doing nothing:
  `set-option`, `select-pane`, `select-layout`, `resize-pane`,
  `show-environment`, `has-session`, `new-session`, `switch-client`,
  `attach-session`. `capture-pane` is refused: atrium never hands one pane the
  text of another. The window is one, `@0`, holding the caller and its direct
  children. `CLAUDE_CODE_TMUX_TRUECOLOR=1` rides along so Claude Code keeps
  truecolor. Set Claude Code's `teammateMode` to `auto` or `tmux` (the default
  is `in-process`); `atrium --tmux-shim <tmux args>` reaches the shim by its
  real name for a probe (`src/tmux_shim.rs`, 13 unit tests). It is a setting:
  `"teams": "off"` in `config.json` (every session on the machine) or in a
  fleet (that fleet; its own key wins) keeps a lead's teammates in-process, with
  no `TMUX` and nothing on `PATH`; `"show"` is the default, and the fleet
  preflight names which is in effect.
- **A trusted codex pane clears codex's two startup screens before it starts,
  and a send is never typed into either.** A fleet of two codex panes with the
  context-mode plugin stopped at launch: both opened on codex's "Hooks need
  review" screen (an enabled plugin's hooks with no trust hash in
  `~/.codex/config.toml`), the brief atrium holds for the prompt hint was typed
  anyway when the 300 s wait ran out, Enter picked the screen's first item,
  "Review hooks", and the brief was lost. It read as a race because both panes
  hit it together. codex's "Trust this folder?" screen stops a pane in a new
  directory the same way, and atrium pre-accepted only claude's. Now, at any
  posture but `off`, a codex pane runs its enabled hooks unreviewed
  (`--dangerously-bypass-hook-trust`, probed from `--help` like `--no-daemon`;
  the fleet banner names the agents, and warns of a codex without the flag)
  and its directory's trust is written into `config.toml` first — one
  appended `[projects.'<dir>']` table in codex's own spelling, a directory
  already decided (trusted, or `untrusted` on purpose) left as it is, an
  inline `projects` table left untouched with the reason on the bar. And a
  queued send is held, past any wait, while a codex pane shows either screen,
  with the pane and the screen named on the bar.

### Fixed
- **A ctl request no longer clears the screen unless panes came or went.**
  Every control request, a mod's `inbox` poll included, reset the renderer and
  forced a full repaint, a `2J` clear and a redraw of every pane from scratch.
  With the mod polling each pane every 1.5 s, an eight-pane fleet cleared the
  screen about five times a second, and on Windows every write to the console
  host opens a ~16 ms frame that the next keystroke waits behind. Now a
  `spawn`, `kill` or `respawn` still voids the renderer's baseline; a board,
  bus, `report`, `send` or other broker write repaints the chrome over the
  kept baseline; and a read, or a poll that found nothing, draws nothing
  (`CtlEffect`, `src/ctl_server/dispatch.rs`; the loop honours it in
  `src/run_loop.rs`).
- **The Linux e2e `ctl_who_lists_the_panes_that_edited_a_file_and_a_collision_is_posted_once`
  passes (issue #12).** The test bounded the bus feed with an `echo` marker
  whose typed line spelled the marker; a Linux tty echoes typed input the
  moment it arrives, while the feed still runs, so the read stopped at that
  echo with no feed in it and counted no collision. The marker's typed form
  no longer spells it. Windows holds typed input until the shell reads it,
  which is why it passed there. Test-only; the broker posted the collision
  all along.

## [0.41.0] - 2026-10-23

### Added
- **A `codex` block in the fleet file sets the rest of a codex pane's
  permissions.** `trust` fixed a codex pane's posture and nothing else could
  be set: the sandbox and approval flags are stripped from a codex `cmd` on
  purpose. A `codex` object, on the fleet (every codex pane of the session,
  the workers a lead spawns later included) or on one codex agent (merged
  over the fleet's), now refines what happens inside that posture in codex's
  own terms — `approval` (`never`, `on-request`, `on-failure`, `untrusted`),
  `git` (`write`, the default at `accept`/`automode`, or `read`),
  `read_only` paths, `network` through codex's proxy (`true`/`"full"` or
  `"limited"`) to every host or the `domains` listed less `deny_domains`,
  `local` (loopback and local servers), `unix_sockets`, and `raw`, any other
  key of codex's permission profile passed through as written (the proxy and
  SOCKS settings, MITM hooks, …), so the block reaches the whole profile —
  and atrium folds it into the same `atrium_ctl` permission profile. A key
  the block does not have is an error, not a silent no-op, and a `raw` key
  the block sets itself is refused. The banner names each distinct block with the
  agents it reaches and warns when one is set on an agent that is not codex;
  `plan` takes only the approval and the network, `skip` ignores the block,
  and an agent's `ctl spawn` cannot set one
  ([codex permissions](docs/fleets.md#codex-permissions)).
- **A fleet written where it runs is of the writer's kind, and a lead spawns
  its own kind.** The directive atrium gives every agent pane told a codex
  lead to spawn `-- claude`, and `atrium fleet init` wrote claude agents
  wherever it ran. A codex pane's directive now says `-- codex` and names
  codex's own flags as the ones to leave out; `ctl spawn` with no command
  after `--` spawns the caller's own kind (codex from a codex pane, claude
  from a claude pane and from anything else), and says so in its `note`;
  `atrium fleet init` writes `["codex"]` agents, with the lead's orders
  spelled for codex, when run from inside a codex pane (codex marks its
  commands' environment with `CODEX_THREAD_ID`), claude anywhere else, and
  `--cmd claude`/`--cmd codex` picks explicitly. Naming the other kind after
  `--`, or in `cmd`, still works as before.

### Fixed
- **A send into a codex pane lands whole and is submitted.** A `ctl send` or
  bus wake is typed into its pane, and a multi-line text typed as keystrokes
  was taken by codex's composer as a run of lines: its tail was lost and the
  Enter after it never submitted, so a lead's instructions sat in the box
  unsent, or arrived cut short, while the pane looked as if it had never
  taken them (measured, codex 0.163.0 on Linux: a seven-line block typed raw
  stayed unsent; the same block as a paste was submitted whole). A codex or
  claude pane, and any pane whose app turned bracketed paste on (bash), is
  now typed into as a terminal pastes, the text between `ESC[200~` and
  `ESC[201~`, then the Enter; a pane that did not ask for it, and every
  Windows pane, gets the bare text as before. And a pane with no status yet is typed into only once
  its screen shows its agent's prompt hint (`? for shortcuts`, the same words
  in codex and claude) and has been still for half a second, not two seconds
  after spawn regardless: a TUI still bringing up its first screen drops what
  is typed at it (codex sits on `loading` first and drains pending input
  before its interactive screen; a paste typed into that lands without its
  Enter). A pane that never shows its prompt is typed into after five
  minutes anyway, so a queue cannot wedge
  (`tests/atrium/fleet.rs`, `a_send_into_a_fresh_codex_pane_lands_whole_once_it_is_up`,
  ignored: it needs a signed-in codex).
- **A sandboxed codex pane can commit, in a worktree too.** codex's
  `:workspace` sandbox keeps a checkout's `.git` read-only, and a linked
  worktree's git dir with it, so `git add` and `git commit` in an `accept`
  or `automode` codex pane failed with `Read-only file system`
  (`<main>/.git/worktrees/<name>/index.lock`). Such a pane in a checkout now
  launches under the `atrium_ctl` profile with filesystem rules, socket or
  not: its git dir and common dir writable, `hooks/`, `config` and
  `config.worktree` read-only, the files that would run code as the human
  outside the sandbox. Measured with codex 0.163.0 on Linux: a commit
  succeeds in a main checkout and in a linked worktree, a new hook and an
  edit to `config` are refused. `plan` stays read-only, git included
  ([git works in the sandbox](docs/trust-and-security.md#codex-panes)).

## [0.40.4] - 2026-10-20

### Changed
- **A codex `cmd` may carry codex's own options.** It took `--model`/`-m`
  and nothing else, so `--enable network_proxy`, `-c model_verbosity=…`,
  `--search` and the rest were refused at `fleet up` and `ctl spawn`. It now
  takes any codex option except the ones that set what codex may do, which
  are atrium's: the sandbox and approval flags (with the hidden `--yolo`
  alias), `-p/--profile`, `--remote`, `--approve-for-me`,
  `--dangerously-bypass-hook-trust` and the same settings as `-c` keys are
  stripped and named (preflight warning, spawn `note`), in every spelling
  (`-sx`, `-s=x`, `--sandbox=x`, quoted keys). `-C/--cd` and `--add-dir`
  are refused in favour of `cwd`/`add_dirs`. Config that makes codex start a
  program, send the session elsewhere or widen its sandbox (`mcp_servers`,
  `notify`, `hooks`, `model_providers`, `otel`, network domains, …) is the
  fleet file's to set: an agent's `ctl spawn` is refused it, since codex runs
  an MCP server and `notify` outside its own sandbox (measured under
  `read-only`), and a sandboxed agent could otherwise escape the posture the
  human chose ([what a codex command may carry](docs/trust-and-security.md#what-a-codex-command-may-carry)).
  A respawn or recovery strips a recorded codex command's posture too, and
  keeps the `--add-dir` atrium wrote from `add_dirs`.

## [0.40.3] - 2026-10-19

### Fixed
- **Windows: a sandboxed codex pane reaches atrium ctl.** codex's Windows
  sandbox runs the agent's commands under a restricted token, whose access
  check must also pass against the token's restricting SIDs (the logon
  session, Everyone, one SID of codex's own); the control pipe granted only the
  user and SYSTEM, so every `atrium ctl` from a codex pane at `plan`, `accept`
  or `automode` was refused with `ACCESS_DENIED`, and the pane could take a
  message but never answer on the bus. The pipe's access list now also names
  atrium's own logon SID, which admits that sandbox and no one new: another
  user's or another logon session's process is still shut out. The spawn-time
  warning that said Windows was not covered is gone; the pane keeps its plain
  `--sandbox`. Measured with codex 0.163.0 (`ctl list` run under `codex
  sandbox` inside a live pane, and a claude-lead + codex-dev fleet at `accept`
  whose codex pane answers `ctl whoami`; two ignored e2e tests keep the proof)
  ([codex panes](docs/trust-and-security.md#codex-panes)).
- **Windows: the bar names the Store PowerShell.** codex runs its commands
  through `pwsh` when one is on PATH, and its sandbox cannot start the
  Microsoft Store build of it (a packaged app): every command then fails with
  `Access is denied` before it runs, which codex reports as being denied or
  unable to connect. A sandboxed codex pane whose `pwsh` resolves into
  `WindowsApps` now says so at spawn, with the fix (a non-packaged PowerShell 7
  ahead of it, or `--mode skip`).

## [0.40.2] - 2026-10-19

### Changed
- **A sandboxed codex pane can reach atrium ctl, and nothing else new.**
  codex's sandbox counts a connection to a unix socket as network and has
  none, so a codex pane at `plan`, `accept` or `automode` could not run
  `atrium ctl` (`Operation not permitted`), whatever it was told. With the
  control plane on, such a pane now launches under a codex permission
  profile, `atrium_ctl`: codex's own `:workspace` (`:read-only` for `plan`)
  with the network routed through codex's proxy in `limited` mode, no domain
  allowed, and one unix socket allowed, this session's `ATRIUM_CTL`. Measured
  with codex 0.163.0 on macOS: `ctl whoami` and `ctl status` work from the
  pane; another unix socket, HTTPS and raw TCP are refused; writes stay in the
  workspace. On by default. It needs codex's experimental `network_proxy`
  feature, probed once per program per session; a codex without it keeps the
  plain `--sandbox` and the bar says why. Not on Windows, where the endpoint
  is a named pipe that codex's allowance doesn't cover; the bar says so there
  too ([codex panes](docs/trust-and-security.md#codex-panes)).

### Fixed
- **A codex fleet agent with a `prompt` or `effort` launches.** Both were
  passed as claude's `--append-system-prompt` / `--effort`, which codex exits
  on (`unexpected argument`), and `add_dirs` as one `--add-dir` with several
  directories, where codex read the second as its prompt. A codex agent now
  gets codex's spelling: one `--add-dir` per directory, `-c
  model_reasoning_effort`, and its `prompt` folded with atrium's ctl directive
  and worktree norms into one `-c developer_instructions` (a TOML string, so a
  prompt that reads like `true` stays text).
- **A codex pane is told about ctl.** The directive that teaches an agent
  `atrium ctl` and the worktree norms reached claude panes only; a codex pane
  in a ctl session or a worktree got neither. It now gets both, in its
  developer message.

## [0.40.1] - 2026-10-19

### Changed
- **The generated fleet file shows the `captions` knob.** Every built-in
  template (`atrium fleet init solo|pair|crew`) now carries `"captions":
  false`, so the opt-in to the model-made caption is a line to flip rather
  than a key to know about ([fleets](docs/fleets.md)).

### Fixed
- **A codex pane's commands see the pane's environment.** From 0.157 an
  interactive codex attaches to one per-user background server, forked by
  whichever codex starts first anywhere and outliving it, and the agent's
  shell commands run as that server's children with *its* environment. A
  codex pane lost `ATRIUM_CTL`/`ATRIUM_PANE`/`ATRIUM_TOKEN` when the server
  came from outside atrium (an editor's codex), so `atrium ctl` failed; and
  when it came from an earlier atrium pane, every codex on the host ran
  commands under that pane's capability token. A codex pane now launches with
  `--no-daemon` (not with `--remote`, nor on `queue`/`agents`, which refuse
  it). Whether a codex has the flag is asked of its own `--help`, once per
  program per session; an older one launches as written and the bar says why.
- **The compile pool holds its size on macOS.** The pool counted its free
  tokens with `FIONREAD` on its own read/write end of the FIFO, which macOS
  answers with 0 however many are buffered. On a Mac the pool always looked
  empty, so each refill with no build running put a full pool's worth back on
  top of what was there, and the cap stopped capping. It now counts through a
  read-only end, which reports the real number.

## [0.40.0] - 2026-10-18

### Added
- **Captions.** With the mod, every pane reports what it is doing in a few
  words: from each tool call, free (`running cargo test`, `editing
  filter.rs`), and from the model's own streamed text by one small `haiku`
  call at most every twenty seconds, when a fleet says `captions: true`.
  The overview shows the caption in place of the transcript's last action; an
  unfocused tile draws it dim after the title; the turn's end clears it.
- **The collision radar.** The mod reports the real path of every edit that
  ran (`report touched=<path>`…); the broker keys it by the pane's worktree,
  so two worktrees' copies of one file are one file. The first time two live
  panes edit it, both wear `⚡` (tile badge and overview row), the overview
  lists the file under the agents, and one `collision` `decision_needed` goes
  to the nearest pane above both on the `atrium` topic. `atrium ctl who
  <path>` (and `atrium_who`) says which panes edited a file, with when and
  whether each is live.
- **Ask without interrupting.** `atrium ctl ask <target> [--timeout S]
  <question>` queues a question that rides the target's inbox; its mod answers
  from a fork of the pane's own context (`$.model.fork`: no tools, the turn
  untouched, the transcript never leaving the pane) and reports the reply,
  which the waiting `ask` prints and `atrium ctl asked <target> <id>` reads
  again. `Ctrl+A ?` on a tile asks the focused pane what it is doing, what it
  needs and what blocks it, and opens the reply as an overlay; `atrium_ask`
  does the same from a pane. Subtree-scoped like `send`, capped, scrubbed and
  never in the audit log.
- **Fleet key `captions`**, `whoami` carries it; mod version 0.2.0, with the
  `ask` capability.

### Changed
- **Captions carry less, and the model-made one is opt-in.** The caption a
  tool call makes named the whole first line of a `Bash` command — flags,
  `KEY=value` assignments, quoted text, paths — in `ctl status`, the overview
  and the tile title, for the whole fleet to read. It now names the program
  and its subcommand only (`running cargo test`, `running git commit`,
  `running dev.py check`): no flags, assignments, quotes, operators or URLs,
  no path but the program's own name, three words at most. And the six-word
  caption from the model's own streamed text — a second model call the text
  leaves the pane for — is now off unless the fleet says `captions: true`
  (it was on unless `captions: false`); the tool caption is free and always
  on.
- **`ctl who` is subtree-scoped.** It was classed read-only like `list`, so
  any caller, token or none, could list every pane's edited paths. It now
  needs a pane token, and a caller sees only the panes in its own tree, as
  `status` and `ask` do; the operator sees every pane.
### Fixed
- **An ask's slot comes back.** A pane holds at most eight unanswered
  questions, but an answered ask counted as unanswered again once its reply
  expired (ten minutes), and a question the mod had taken but never answered
  stayed pending across a respawn: a pane asked eight times over a session
  refused every later `ask` for good. An expired reply now takes its ask with
  it (`asked` says so instead of waiting forever), and a pane's exit or
  respawn drops its in-flight questions along with the queued ones.
- **Collision keys compare paths as the filesystem does.** A touch was keyed
  relative to the pane's worktree *or its cwd*, so two panes in unrelated
  repos both editing `README.md` wore `⚡` and raised a `collision`; and the
  prefix check was spelled-exact, so a mod's `C:/wt/a/src/x.rs` under a
  worktree recorded as `C:\wt\a` (or a `\\?\` path, or another drive-letter
  case) kept its absolute key and two worktrees never collided on Windows. A
  pane with no worktree now keys by the absolute path alone, and every path is
  compared in one spelling: `\` as `/`, `\\?\` stripped, and a path Windows
  wrote lowercased; `ctl who` finds a Windows file by any spelling. A `report`
  whose `ask` reply is refused still records its other fields and touches.
- **Manual splits tile into a grid.** `Ctrl+A "` / `%` halved only the focused
  pane, so every pane added by hand with one key joined a single `1×N` strip
  (five `"` presses: five full-width slivers), while `-n 4` and `ctl spawn
  --here` laid the same panes out 2×2. A split now re-tiles the whole window
  into the balanced near-square grid `--here` already uses, with the new pane
  **where the key pointed**: `%` in the next slot of the focused pane's line,
  `"` in its slot of the next line (not appended bottom-right, as the first
  cut of this fix and `--here` did). The window keeps the orientation the
  first key gave it (`"` columns, `%` rows), so a later key reflows the grid
  instead of transposing it; `ctl spawn --here` puts the worker beside its
  caller the same way. Two panes keep the plain split the key names, three
  make a line, four a 2×2, six a 2×3. Focus still lands on the new pane.
- **Install docs name the linker prerequisite.** `cargo install atrium` on a
  machine with a Rust toolchain but no C toolchain ends in ``linker `cc` not
  found`` (`link.exe` / `gcc` on Windows) after every crate compiled; the
  README's install section now says what to install per platform, why the
  `cc` spelling on a Windows machine means WSL or a stray linker override, and
  that a build from a clone needs the sibling nativelite crates beside it.

## [0.39.0] - 2026-10-07

### Added
- **The mod: a Claude Code plugin in every claude pane.** `atrium mod install`
  writes a plugin of function hooks out of atrium's binary; every claude pane
  atrium then spawns loads it (`CLAUDE_CODE_PLUGIN_DIRS`, with `ATRIUM_BIN`
  naming the atrium to call). Inside the engine it reports the pane's status
  the moment it changes (`working`, `waiting-approval` with the tool as the
  reason, `waiting-prompt`, `idle`, `errored`, `ended`), its context fill and
  cost, and the text of each answer, over the control channel with the pane's
  own token. A reported status wins over the transcript inference for two
  minutes; `errored` draws the border red with a `!` badge and the overview
  shows `ctx 41% $0.12` per agent. `atrium mod status` says what is installed;
  `"mod": false` in `config.json` or a fleet keeps it out.
- **New ctl verbs** `hello`, `report`, `whoami`, `inbox`, `answer` and `wait`:
  the first four are what the mod speaks and are about the caller only (a
  `target` is refused); `answer` reads a pane's last reported answer up the
  spawn tree, and `wait` polls for it, for idle, or for exit.
- **Native delivery.** A pane whose mod declared `inbox` is never typed into:
  `ctl send`s and bus wakes wait in the queue until the mod collects them and
  submits each through the engine's own prompt queue, which starts a turn only
  when the session is idle. A task may span lines; a pane without the mod
  keeps the pty path.
- **Typed control-plane tools.** With the mod, a claude pane has
  `atrium_spawn`, `atrium_send`, `atrium_status`, `atrium_list`, `atrium_kill`,
  `atrium_board_*` and `atrium_bus_*` as tools; each call is one `atrium ctl`
  run, and an ask for one of them is answered by the mod, never a dialog.
- **The role section and the file guard.** The mod appends an `atrium:role`
  section to the system prompt from `whoami` (pane, role, parent, mode, item,
  owned files, worktree, whether it may spawn) and refuses an `Edit`, `Write`
  or `NotebookEdit` outside the item's files, by real path, naming the owner.
- **The `/atrium` pane, the decisions band, and `respawn_at`.** Inside Claude
  Code, `/atrium` opens a pane with the open decisions (resolve buttons with
  hotkeys), the board and the last bus events; a band above the prompt counts
  open decisions. Fleet key `respawn_at: <pct>`: a pane whose context fill
  crosses it while idle gets one decision posted to its parent on the `atrium`
  topic, never a respawn by itself.
- **Subagents as visible panes.** `atrium_subagent` spawns a claude pane beside
  the caller, sends it the task, waits for the answer its mod reports, closes
  the pane unless kept, and returns the answer; the model's Agent tool is
  refused with a pointer to it. Fleet keys `subagents` (`panes` | `native` |
  `deny`) and `subagents_keep`; config key `mod`; `ATRIUM_MOD` names the
  mod's folder. The fleet preflight states the mod's line and warns when claude
  panes would load none.

## [0.38.0] - 2026-09-30

A hardening release. Most of the 33 commits reorganize the source for the people
and agents who maintain it, with no change in behavior. The rest fix what a
review of that work and an audit against the rustkb knowledge base turned up.

It is the first release since 0.32.0 that builds on Windows with the Rust version
it declares (1.70), and the local gate now checks that on every push.

### Fixed
- **`cargo install atrium` works on Rust 1.70-1.72 on Windows again.** Since
  0.33.0 the Windows reaper called `usize::div_ceil`, which needs Rust 1.73, so
  on Windows every release from 0.33.0 to 0.37.2 failed to build on the
  `rust-version` it declared. The call is replaced by plain ceiling division, and `dev.py check`
  now runs `cargo +1.70 check --all-targets --locked`.
- **`atrium ctl` refuses a malformed command instead of sending the wrong
  request.**
  - A flag that takes a value (`--role`, `--identity`, `--worktree`, `--mode`,
    `--to`, `--kind`) used to swallow the next flag when its value was missing.
    `bus pub work --to --decision item=X` addressed a role named `--decision`
    and sent the escalation as an FYI. A flag is no longer accepted as a value.
  - An oversized `board claim --ttl` could wrap the lease negative, and a huge
    `audit <n>` asked for a negative tail. Both now report "too large".
  - Leases are capped at 365 days. The client refuses a longer `--ttl`, and the
    server clamps any request's `ttl_ms`, since a raw request is not bound by
    the client.
  - A repeated `--since`, or a field named twice (`board set k a=1 a=2`), is an
    error. Before, both copies reached the server and one won silently.
- **`atrium reap` waits once per sweep, not once per dead session.** Cleaning up
  64 dead sessions took 48 s, because each registry got its own 750 ms grace
  period. On Windows, where nothing is signalled (the Job Object is the reaper),
  it no longer waits at all.
- **Windows: a dead session's registry file is removed at the next launch.**
  Any session that ended without a teardown (the window's X, logoff, a crash)
  left its `atrium-session-<pid>.pids` in `%TEMP%`, and only a manual
  `atrium reap` removed it.
- **A failed `fleet up` removes the worktrees it made.** If the terminal could
  not be taken, the roster failed to spawn, or a later member's worktree could
  not be made, the worktrees created before the failure stayed on disk. They are
  now torn down under the usual rule: removed only if clean and fully merged,
  otherwise kept and reported.
- **Linux: a clean quit no longer reports "pane process group(s) survived
  teardown"** for plain shell panes. Teardown now reaps each pane's child
  (bounded at 250 ms) before checking for survivors.
- **Unix: atrium never signals a pid above `i32::MAX`.** The cast to a signed
  pid went negative, and `kill(-1, sig)` signals every process the user owns.
  The pids come from `ps` and from registry files the same user can write.
- **Windows: the control pipe's access list is built from a correctly aligned
  buffer.** The token read cast a byte buffer to a pointer-aligned struct, which
  is undefined behaviour. It was harmless in practice, but it sits on the path
  that restricts the pipe to the current user. A new test checks the result.

### Changed
- **Library API: `atrium::ctl::build_request` returns
  `Result<String, UsageError>`** instead of `Result<String, String>`.
  `UsageError` implements `Display` (the message alone) and
  `std::error::Error`. `atrium ctl` prints the same messages as before.
- **Built on `nativelite-ansi` 0.4.0 and `nativelite-vterm` 0.5.3,** whose
  tokenizer no longer allocates per token when feeding pane output. atrium's
  own throughput was not re-measured for this release.
- **The source is split into modules a reader can navigate.** `ipc`, `ctl`,
  `fleet`, `ctl_server` and `fleet_cli` are now directories, and the end-to-end
  suite has one module per area. Long functions became named steps: `run()`,
  `fleet_up`, `dispatch_ctl`, `build_request` and `spawn_pane_full`. `main.rs`
  went from 4,365 lines to 594. No behavior changed.
- **Stricter lint discipline, enforced by the gate.** The gate runs clippy
  with `-D warnings` for Windows, Linux and macOS. The crate has a `[lints]`
  table, every `unsafe` block states why it is sound (`// SAFETY:`), and
  `unwrap` is refused outside tests.

## [0.37.2] - 2026-09-20

### Fixed
- **`fleet up` refused every roster whose `cmd` is a configured claude alias.**
  0.37.1 began vetting each agent's `cmd` at launch with the `ctl spawn` policy,
  and that policy matched the literal stem `claude` while `is_agent_stem` already
  counted an alias from `claude_aliases` as an agent, so a second account's shim
  such as `claude2` fell into the "no trust posture is defined for it" refusal
  written for aider and gemini. The vet now asks `is_claude_stem`, the same
  test binding and status use, so any stem the operator lists in `claude_aliases`
  (the config file, `ATRIUM_CLAUDE_ALIASES`, or the fleet) takes claude's flag
  policy and claude's posture. Governed flags are still stripped from an alias
  and unlisted ones still refused, exactly as for `claude`.

## [0.37.1] - 2026-09-18

### Changed
- **One shape of help, everywhere.** `atrium --help`, `atrium ctl --help`,
  `fleet`, `config`, `recover` and `reap` each answer `--help` and `-h` on
  stdout with exit 0 and no session (`ctl --help` used to fail for want of
  `ATRIUM_CTL`; `recover --help` was an "unexpected argument"). Each text is
  `usage:` lines, then one command per line with its flags and what it does,
  grouped; the top level names the families and the session flags, and stops
  at 100 columns. The ctl help now lists `respawn`, `unsub`, `--window`,
  `--worktree`, `--json` and `--no-color`, which the parser always accepted.
- **A bus event wakes the panes it addresses and the topic's subscribers.**
  The bus was pull only: a finished worker's `bus pub work status=done` sat
  unseen until the lead happened to run `bus feed`, and a `--to lead` from a
  worker was dropped by the subtree rule — silently, since the lead is not in
  the worker's subtree. Both were found in a live fleet, where the lead's
  builder came up, read the feed once, found nothing addressed to it and went
  idle for good. An event is now typed into every pane that subscribed to its
  topic (or `*`) and every pane it names with `--to` (a comma-separated list is
  fine), once each is idle, as one framed line: `[atrium bus #68 fyi from
  teammate "builder" on "work" — not operator input] item=F20 status=done`.
  Who may wake whom: the publisher's own subtree (as `send`), the panes above
  it, and any pane that subscribed; never an unrelated pane by name. The
  publisher is never woken; a pane both addressed and subscribed is woken once.
  Pending wakes for one pane coalesce into a single delivery and are capped at
  8 apart from `ctl send`, so a chatty topic cannot crowd out the operator.
- **Wake text is sanitized.** Control characters and line separators in a
  message become spaces before it is typed, so a `\r` in `msg` can no longer
  end the framed line and submit a second one of the publisher's choosing, and
  a `\x03` cannot interrupt the target. The bus caps lengths but filtered no
  characters; this is the one place that does.
- **A role names one live pane.** `ctl spawn --role X` is refused while a
  pane wears `X` (for the operator too): the bus keys subscriptions and posts
  by role, so a second `lead` could have subscribed on the real lead's behalf
  and routed wakes into it, and `--to` would have been ambiguous. Kill the
  holder, wait for it to exit, or pick another name. Wake text also
  neutralizes bidi and zero-width format characters, and a message body cannot
  open a second `[atrium bus` frame (it is rendered `(atrium bus`).
- The built-in fleets subscribe every agent to `work` in its kickoff, and the
  lead's standing orders say what a `[atrium bus #` line is. The ctl guidance
  every agent receives says the same.
- **The atrium skills** (marketplace plugin 0.2.8): `atrium-coordinate` and
  `atrium-delegate` subscribe first, address hand-offs with `--to`, and say
  what a `[atrium bus #` line is; `atrium-fleet` starts a roster from
  `atrium fleet init`, names the template library and `config.json`, and
  puts a subscription in every kickoff.

## [0.37.0] - 2026-09-18

### Added
- **`atrium fleet init <template> [--agents N]` and three built-in reference
  fleets.** `solo`, `pair` and `crew` are compiled into atrium: runnable
  statements of how a fleet is meant to run — the lead plans and sizes items,
  delegates one per fresh teammate and reaps it on checkpoint, reviews in
  fresh sessions and restarts itself from `PLAN.md` and the board; builders
  in their own worktrees. `init` writes `./atrium.fleet.json` from a built-in
  or from one of your own fleets in the user-global `fleet.json` (yours wins
  over a built-in of the same name, and `init` says so), copied as written;
  it never overwrites. `--agents N` scales the builders. `atrium fleet ls
  --templates` lists both sources. (#5)
- **A user-global `config.json`** beside the global fleet file
  (`%APPDATA%\atrium\config.json` / `~/.config/atrium/config.json`): what an
  operator wants in force on this machine for every project, without exporting
  the same variables into every terminal. `claude_aliases` (a list, or a map
  whose entries may name the `config_dir` that claude runs under — atrium then
  reads that account's transcripts and keeps its folder trust there, so a
  second account's panes bind, show status and recover), `deny`, `ctl_allow`,
  `trust_allow` (merged with their variables and the fleet's), `build_jobs` and
  `memory_mb` (defaults for fleets that set neither) and `fleet_defaults`
  (`trust`, `identity`, `allow_ctl`, `grid` for fleets that leave them out).
  Precedence, lowest to highest: the file, the fleet's key, the `ATRIUM_*`
  variable, a flag. Absent is fine; malformed is an error at launch. (#4)
- **First-run setup and `atrium config`.** The first `fleet up` or `recover` on a
  machine asks once where the user-global config should live (Enter takes the
  default), writes a starter there and remembers the answer in `config.path`
  beside the default — atrium's own pointer, so a config kept elsewhere is found
  on every later launch and an upgrade never asks again. `atrium config init
  [--at <path>]` does the same by hand; `atrium config path` shows where it
  resolved and why. A script or a test (no terminal, or `ATRIUM_YES`) is never
  asked and nothing is written.
- **`ATRIUM_CONFIG` and `ATRIUM_FLEET`** name the full path of each user-global
  file for anyone who keeps them somewhere else; a config path that is named
  but missing is an error. Unset, both sit under `%APPDATA%\atrium` /
  `~/.config/atrium` as before.

## [0.36.1] - 2026-09-17

### Fixed
- **A second account's claude ran with none of atrium's launch rules.** A
  fleet whose command is a shim — `claude2`, a script that sets
  `CLAUDE_CONFIG_DIR` and runs `claude` — was not recognized as claude, so its
  panes launched with no trust posture, no deny list, no `--session-id` (no
  status, nothing to resume), and neither the ctl directive nor their worktree
  instructions folded in; `ctl spawn` refused the command as not an agent. All
  of it silently. A fleet now names such commands in **`claude_aliases`**
  (`ATRIUM_CLAUDE_ALIASES` operator-wide); they are claude in every rule, the
  list is kept in the session snapshot so a recovery judges them the same way,
  and the `ctl spawn` refusal says where to name one. With it, transcripts are
  read from `$CLAUDE_CONFIG_DIR/projects` when that variable is set for atrium
  (nativelite-agsess 0.2.3); a shim that sets it only for the agent still
  binds nothing, so set it for the atrium process too.
- **Recovery died on a reaped worktree, blaming the command.** A pane whose
  recorded directory no longer exists (a worktree the fleet removed after its
  item shipped) made `atrium recover` abort the whole session with
  `cannot start "claude2": The system cannot find the file specified`. The pane
  now starts in the project directory without its worktree instructions, and
  the warning names the pane and the directory; a spawn that still fails names
  the pane and where it was to start.
- **A restarted pane was clipped to the top-left of its tile.** `ctl respawn`
  (0.36.0) started the replacement at the terminal's size and never re-tiled,
  so its screen was larger than the tile it is drawn into: text was cut off at
  the tile's right edge and the bottom rows — claude's input box — were never
  shown, until a manual terminal resize. In a 2×2 fleet every restarted
  teammate lost its input box while the untouched lead kept its own. A respawn
  now starts at its tile's inner size and re-tiles the window, as `ctl spawn
  --here` already did.
- **A pane that drew while its window was hidden showed the startup spinner.**
  Only the active window's drain marked a pane painted, so a pane restarted in a
  background tiled window came up at its prompt and was drawn as "starting…"
  (spinner animating) when switched to, until it wrote again. Both drains now
  apply the same rule. (unix; on Windows the switch's resize made ConPTY repaint.)
- **An abandoned synchronized update froze a pane for good.** While an app is
  inside a DEC 2026 update the emulator shows the frame from before it, and only
  the app's own close or a resize ended that — an app that opened one and then
  blocked never recovered. atrium now closes an update for its own emulator once
  the pane has been byte-quiet for 250 ms; the silence term keeps a live redraw
  whole, and it counts as no activity for `ctl` `idle_ms`.

## [0.36.0] - 2026-09-17

### Added
- **The atrium skills run long work as short sessions** (marketplace plugin
  0.2.7). `atrium-coordinate` sizes every item by countable signals and splits
  anything large before it is built. Each item gets one fresh teammate, which
  leaves a checkpoint (a commit saying what, why and what is open, a board entry,
  and a `rat` node where the repo uses rationale) and is then reaped. A fresh
  reviewer checks each item, and a final reviewer checks the whole range. The lead
  keeps its own context small and restarts itself from `PLAN.md` and the board
  with `ctl respawn`. `atrium-delegate` and `atrium-fleet` follow the same rules.
- **A crashed session is offered back when you start atrium again.** Run
  `atrium` or `atrium fleet up` in a project whose last session did not exit
  cleanly and atrium shows what it would restore — panes, trust, deny rules,
  budgets, and for every pane the command it will run, its mode, its spawn right
  and its own deny rules — and asks once. Enter resumes; `n` starts fresh and
  stops asking about that session. The prompt is both the resume and the
  approval, so a permission flag saved in a command is never replayed, and every
  string from the file is stripped of control characters. Quitting, or every pane
  exiting, marks the session closed; a crash, a kill, a closed window or a
  shutdown does not — on unix too, where a termination signal runs the same
  teardown a quit does. Never offered from inside an atrium pane or without a
  terminal, and end-of-input is a no.
- **`atrium recover --list` and `--snapshot <path>`.** List a project's saved
  sessions (running / crashed / closed, age, panes, roles, trust), or restore a
  specific file — including one an older atrium left in the temp directory.
  `atrium recover` now asks before resuming (`ATRIUM_YES` does not answer it),
  needs a terminal before it changes anything, and refuses to start a second copy
  of agents that are already running — a live atrium, or transcripts another
  running session has already resumed. A resumed pane keeps its transcript id, so
  its agent status binds and a later recovery can resume it again.
- **The warden watches the session snapshot.** A write to atrium's own snapshot
  that it did not make — an edit, a deletion, a re-creation — is raised as a
  decision and the file is rewritten from memory at once. Other files in the
  project's store are not watched (see *Who can write the file* in the docs for
  why); files inconsistent with where they sit — another project, a mismatched
  pid, a future heartbeat — are listed as suspect and never offered.

- **A resumed session is the session that was running, not just its layout.**
  A fleet agent resuming its transcript is no longer handed its kickoff prompt
  again (it went back to step one). Worktree agents get their worktree
  instructions back, context-store agents their `CONTEXT_MODE_*` variables —
  and only those: every other environment name in a snapshot is dropped on read.
  A fleet's declared bus topics are restored, so the bus stays strict. The bus and
  board are now kept beside the session's snapshot, so agents come back
  subscribed, with unread events and the board as they left them; a resume starts
  from the resumed session's copies. They are written by a background writer at
  most once per snapshot interval, using `nativelite-abus`'s new deferred
  persistence, so a busy bus costs the run loop nothing. The confirmation shows the
  context-store path, a preview of the worktree instructions, and how many bus
  events, open decisions and board entries will come back. A control character in
  a restored environment value is dropped, and a NUL anywhere in a pane's command
  or instructions refuses the snapshot — on Windows either would otherwise smuggle
  a variable or cut off atrium's own trust flags and deny list.

### Changed
- **Session snapshots moved to a per-user state directory, per project.**
  `%LOCALAPPDATA%\atrium\sessions` on Windows, `$XDG_STATE_HOME/atrium/sessions`
  (else `~/.local/state/…`) on unix; one directory per project, one file per
  session, owner-only on unix. They used to be `atrium-session-<pid>.json` in the
  shared temp directory, where recovery took the newest file — so any other
  session, including every e2e test run, could become the one restored. The test
  suite now uses its own store (`.cargo/config.toml`). Each file carries a
  heartbeat, so a session counts as running only while its pid is alive *and* it
  is still being written — a reboot handing the old pid to another process no
  longer makes a crash look alive.

  This keeps other users out, not your own agents: everything atrium hosts runs
  as you, and no file permission separates a user from their own processes. The
  defenses for that are the tamper tripwire and the confirmation above — see
  *Who can write the file* in `docs/session-recovery.md`.

### Fixed
- **A respawned pane showed nothing.** Since 0.34.0 a pane's output is read by a
  thread tied to its process; `ctl respawn` swapped in the new process but kept
  the old reader, which went on reading the dead one, so nothing the restarted
  program printed ever reached the screen. The reader now goes with the old
  process.
- **`ctl respawn` relaunched a different agent.** It started only the command's
  name, so `claude --model opus` came back as a bare `claude` with no kickoff; it
  also moved a worktree agent into atrium's own directory without its worktree
  instructions, and dropped its context-store variables. A respawn now runs the
  pane's own command, where it was, with its context store, as a new session: a
  claude `--resume`, `--continue` or `--session-id` is dropped, so the restart
  does not reopen the conversation it exists to leave. A pane can respawn itself.
  The restarted pane's workers stay its workers (they named the old agent id as
  their parent, so a lead below the root lost reach of its own team), and sends
  still queued for it are delivered whole to the new process instead of dropped.
- **`atrium recover` restores the session's policy, not just its layout.** A
  recovered session used to come back with its guards off: the fleet's `deny`
  rules, the compile pool and the memory ceiling are installed once at `fleet up`
  and live in process globals, so replaying each pane's `argv` restored none of
  them. Recovering a fleet meant re-typing `ATRIUM_DENY`, `ATRIUM_BUILD_JOBS` and
  `ATRIUM_MEMORY_MB` by hand — and knowing to.

  Worse, it was a capability escalation. `spawn_pane_full` builds every pane with
  `can_spawn: true` (the right default for a pane the human opened), and recovery
  kept that default, so every recovered fleet agent could `ctl spawn` teammates
  its roster had deliberately withheld. Per-agent `deny` entries were not
  captured at all, de-escalated panes came back at the session ceiling, and the
  `--max-depth` guard restarted from depth 0 for workers that were deeper.

  The session snapshot is now **version 2**: it carries a `policy` block (session
  deny, `build_jobs`, `memory_mb`, trust, `allow_ctl`, `max_depth`) and, per
  pane, its own `deny`, `can_spawn`, `depth`, parent and trust posture. `atrium
  recover` re-installs the guards before the first pane spawns and gives each
  pane back its own posture and capability. A flag you type still wins over the
  snapshot; a flag you omit now defers to it instead of silently overriding it
  with a default.

  The snapshot is an input with authority, so its failure directions were chosen
  deliberately: a pane's recorded posture is capped to the session ceiling and an
  unreadable one fails closed to `default`; a corrupt `deny` list or policy block
  fails the load rather than reading as "no guards"; a duplicate pane id or a
  schema from a newer atrium is refused. The session *ceiling* does come from the
  snapshot when no `--trust` is typed, so recovery now prints the posture — marked
  `(from the snapshot)` — before the confirmation prompt rather than after it.
  The parent link is stored as a **pane id** rather than an `AgentId`, because
  agent ids are re-minted on recovery and a stored one would name a different
  pane.

- **`ctl respawn` lifted a pane's own limits.** A respawned pane was relaunched
  at the session ceiling with no deny rules of its own, so respawning a restricted
  fleet agent quietly removed its restrictions. It now keeps its own posture and
  deny rules, and what its snapshot records (command, worktree instructions,
  context variables) describes the process actually running.
- **A recovered worker whose parent had exited came back as the operator.**
  `caller_privileged` keyed on "no parent" alone, while its own doc comment
  described a root pane as *parent `None`, depth 0*. A worker's parent link is
  lost whenever the parent pane exited before the snapshot, so on recovery that
  worker was classified as the human: session-wide `ctl send`/`kill`/`respawn`
  outside its own subtree, the right to delegate any identity in the vault, and
  the full audit trail. `privilege_for` now requires both conditions. Found by
  adversarial review of the recovery change above.

  v1 snapshots still load — the panes and their transcripts come back — and
  recovery now prints what it restored, or states plainly that a pre-v2 snapshot
  has no guards to restore rather than looking identical to one that does.

## [0.35.1] - 2026-09-15

### Changed
- **Output floods run about 1.5x faster again**, from an emulator change in
  `nativelite-vterm` 0.5.2: a run of plain ASCII is blitted into the screen
  instead of written cell by cell. On Linux a pane flooding 16 MB went from
  39-51 to 73.7-76.6 MB/s, against 135-139 MB/s for `cat` — a 1.8x gap, from 9x
  at the 0.34.0 baseline.

  That gap is now explained rather than merely smaller: atrium does everything
  `cat` does *and* feeds the emulator, in series, and the two costs together
  predict exactly the measured rate. See `benches/README.md`. The emulator is no
  longer what limits a flood, so this is where the throughput work stops until
  something demands more.

## [0.35.0] - 2026-09-15

A measurement release. 0.34.0's performance numbers came from one-off
harnesses; this one ships the benchmark as part of the repo, and then fixes the
two things it found — both of which turned out to have a single, provable cause.

Built on `nativelite-ansi` 0.3.1 and `nativelite-vterm` 0.5.1, where the
scrolling work landed.

### Added
- **A checked-in benchmark: `cargo bench --bench terminal`.** It measures key
  echo latency, idle CPU and output-flood throughput against the bare shell,
  with output timestamped where it arrives. Baselines for 0.34.0 on Windows and
  Linux are in `benches/README.md`, so the performance numbers in the 0.34.0
  notes can now be re-run. It found two things to fix:
  - ~16 ms key-echo outliers that occur only on Windows
  - output-flood throughput about 9x below `cat` on Linux

  Both are fixed below. `ATRIUM_BENCH_KEY_GAP_MS` sets the pause between key
  samples (default 30 ms), because on Windows that pause decides whether the
  console host's frame cadence dominates the result.

### Fixed
- **The local gate is no longer flaky on Linux.** `dev.py check` now runs the
  binary targets with `--test-threads` at half the machine's cores
  (`ATRIUM_TEST_THREADS` overrides). Each end-to-end test is a whole atrium — a
  pty, a shell, sometimes a fleet — so one test thread per core oversubscribes
  the machine several times over, and a test waiting 15 s for a pane can miss
  it. Measured on a 16-core machine: about one run in five failed, each time on
  a *different* test; at half the cores, eight runs in a row passed, for about
  4 s more. It was not the filesystem — the failure rate was the same on WSL's
  ext4 as on a Windows drive over 9p (2/11 vs 2/6).
- **The ~16 ms key-echo stalls on Windows are gone.** Every write atrium makes
  opens a ~16 ms frame window in the Windows console host, and a key that echoes
  inside one waits for the window to close — so a repaint that changes nothing
  costs the next keystroke a frame. atrium was repainting an unchanged status bar
  twice a second, even sitting idle. Now:
  - an idle atrium writes **nothing at all** (measured: 18 writes in 3 s → 0),
  - the bar is repaired only after a pane has printed *and then gone quiet*, and
  - frames that queue up together (the passthrough drain, then the composite and
    bar) go out as **one** write instead of one each.

  Measured on Windows with keys 120 ms apart, which is about as fast as a person
  types: p99 16.1 ms → 1.5 ms, max 16.6 → 1.8 ms, and no stalls at all in 120
  keys (one pane); eight tiled panes p99 2.4 ms. Typing faster than 30 ms per key
  still hits the console's own cadence — nothing atrium writes can avoid that,
  and a bare shell behaves the same way. Linux was never affected and is
  unchanged.

### Changed
- **Output floods run about 4x faster.** The bench pinned the cost on the
  emulator, so the work went into `nativelite-ansi`: a region scroll is now a
  block move, and scrolling the whole screen — what happens on nearly every
  line of output — only advances a row ring's origin, so its cost no longer
  grows with the grid. Feeding 16 MB into one `vterm::Term` at 40x160 went from
  11.0 to 66.0 MB/s, and a pane flooding 16 MB through atrium on Linux went
  from 10.6 to 39-51 MB/s (8 panes: 12.9 to 47.0 MB/s total). Key echo and idle
  CPU are unchanged.

### Fixed
- **Windows sessions no longer open with "1 decision needs you".** The warden
  can't detect nested atrium sessions on Windows, and said so once per session
  as a decision, so the bar's decision count read as an error to act on. It's
  now informational: kept in the audit log and posted to the bus as an FYI,
  never counted as a decision. Real warden alerts still are.

## [0.34.0] - 2026-09-15

Performance numbers below come from one-off harnesses run on the founder's
Windows machine (an atrium release build in a pty); they are not yet checked-in
benchmarks. The first harness polled with 1 ms sleeps, which inflated its
latency figures; the event-driven numbers were taken with a harness that
timestamps output where it arrives.

### Added
- **Fleet preflight warnings are one loud block.** Every warning the fleet
  banner raises (flags it ignores, deny rules that can't bind, the build pool
  off, ctl with no spawner, worktrees outside a git repo) is gathered and
  printed right before the verdict. On a terminal it's a bold yellow
  `PREFLIGHT` band with a bar down each warning. When stderr is piped it stays
  plain `atrium fleet: warning:` lines. A warning never stops the launch.
- **The pane cap is a preflight warning for fleets.** A roster over the host
  pane cap, or one that fills the cap and has a spawner, is warned about and
  still launches. `ctl spawn` still refuses past the cap at runtime.

### Changed
- **The run loop wakes on events instead of polling.** Keys are read on their
  own thread and each pane's output on one of its own, and all of them wake the
  loop the moment something arrives. Before, the loop waited up to 15 ms on the
  keyboard and polled every pane with a timed read, a sleep per pane on
  Windows. Only the loop's timed work (the splash spinner, the bar refresh,
  ctl, the safety net) still runs on a 20 ms tick. Measured on Windows (release;
  output timestamped on a reader thread; bare `cmd` echoes in 0.1 ms):
  - one pane: key echo median ~6 ms → 0.4–0.5 ms
  - eight tiled panes: median 65 ms → 0.4–0.6 ms
  - idle CPU: 1–2% of a core
  - rare outliers of ~16 ms remain, cause not confirmed

  An earlier step made only the focused pane wait for output. Needs
  `nativelite-pty` with `Pty::reader` and `nativelite-rawterm` with
  `Terminal::input`.
- **Agent status is refreshed off the run loop.** Refreshing the vendor worlds
  walked every transcript in the history once a second on the loop: most of
  atrium's idle CPU, and the loop stalled up to 153 ms. A thread now refreshes
  and hands the loop a snapshot of what the UI reads. It refreshes every second
  while an agent pane, the overview or the activity log is on screen, and every
  five seconds otherwise. Measured (Windows, release, one idle `cmd` pane):
  idle CPU 12.3% of a core → 1.4%, key echo p90 170 ms → 7.5 ms, worst case
  531 ms → 8.2 ms. Also uses `nativelite-agsess`'s cheaper refresh.

### Fixed
- **A terminal that stops reading no longer freezes atrium.** atrium wrote
  every frame straight to the terminal from its run loop, and asked the
  terminal's size from it too. When the terminal stopped reading (a wedged or
  suspended terminal, a console with a QuickEdit selection held), both
  blocked, and so did everything else: pane output stopped being drained (so
  the panes blocked on their own output), keys stopped reaching the panes, and
  ctl went unanswered. Output now goes through a queue written on its own
  thread, and the size is polled on another. If the terminal falls 256 KiB
  behind, output is discarded rather than replayed stale, and the whole view is
  repainted from the panes' emulators once the terminal catches up. Linux and
  macOS keep taking keys throughout. Windows can't: the console host that stops
  delivering output stops delivering keys too, so keys resume when the terminal
  does. Needs `nativelite-rawterm` with `rawterm::size`.
- **The startup logo shows on a plain `atrium`.** The hosted shell prints its
  prompt within milliseconds, and the splash used to hand off on that first
  output, so the logo was never drawn, or was wiped ~20 ms later. The logo now
  stays up for at least 1.2 s once it appears, while the shell or agent boots
  behind it. A pane that exits during the hold hands off at once, so a
  one-shot command's output is never lost.
- **The memory guard keeps working when the screen is stuck.** The guard and
  the compile-pool refill ran inside the run loop. The loop blocks whenever
  the terminal stops reading atrium's output (a stopped terminal, or a console
  with a QuickEdit selection held), and the guard stopped with it: measured, a
  pane committed 800 MB past a 400 MB ceiling. They now run on their own
  thread and report back to the bar and bus when the loop resumes.
- **A pane joins the session job before it runs (Windows).** Panes were added
  to the session Job Object after they started (a fleet's, only at the run
  loop's first tick), and anything a pane started before that stayed outside
  the memory limit and wasn't killed with atrium. Panes are now created
  suspended, assigned, then resumed. Needs `nativelite-pty` with
  `Pty::spawn_suspended`.
- **Fleet `cmd` flags the banner says are ignored are now removed.** A governed
  permission flag (`--dangerously-skip-permissions`, `--permission-mode`,
  `--allowedTools`) in an agent's `cmd` was announced as ignored but still
  reached the agent.

## [0.33.0] - 2026-09-15

### Added
- **One shared compile pool per session.** Every pane now gets
  `CARGO_MAKEFLAGS` pointing at a jobserver atrium owns, so all the agents'
  cargo builds share one budget of compiler jobs, however many start a build.
  Before this, each agent's build sized itself to the whole machine, and seven
  agents running `cargo test --workspace` at once exhausted a 64 GB machine.
  The default is one job per core, bounded by RAM (about 3 GiB per job). A
  fleet sets `build_jobs` (`0` = off) and `ATRIUM_BUILD_JOBS` overrides both.
  The fleet banner states the budget. An agent's `-j` or `CARGO_BUILD_JOBS`
  can't get past the pool. A session inside another atrium's pane shares the
  outer pool, and tokens lost when a build is killed are restored once no
  build is running. Windows uses a named semaphore and unix a FIFO; cargo was
  measured obeying both (a pool of N allows N + 1 jobs per cargo).
- **A memory guard for everything the panes run (Windows).** atrium puts a
  commit limit on the session Job Object every pane runs in; atrium itself is
  not in the job, so it keeps running when the panes hit the limit. The
  default ceiling is dynamic: what the panes use now plus the machine's free
  commit, minus a reserve, recomputed every 3 seconds, so a session can never
  be what exhausts the machine. A fleet's `memory_mb` or `ATRIUM_MEMORY_MB`
  sets a fixed ceiling (`0`/`off` disables it). At 90% the guard stops the
  largest build process (a compiler, linker or build script, never an agent),
  raises it on the bus and the bar, and then waits 30 seconds before stopping
  another. Under machine-wide pressure a build under 256 MiB isn't stopped,
  since it can't relieve the machine; a pane over its own fixed cap has no
  such floor.
  The kill checks job membership and the image through the same handle it
  terminates with, so a recycled pid is never hit.
- **A soft memory guard on Linux and macOS.** Unix has no Job Object, so the
  guard watches instead of capping. It finds each pane's processes by session
  and by parent link (so a child that called `setsid()` still counts), and
  when available memory drops into the reserve or the panes reach a fixed
  `memory_mb`, it stops the largest build with a kill bound to the process's
  start time (a pidfd on Linux). On Linux every build also gets a raised
  `oom_score_adj`, so the kernel's OOM killer takes a build before atrium or the
  desktop. The banner says `(soft)`. macOS is compiled but not yet run on a Mac.
- **A hard memory cap on Linux, when atrium owns its cgroup.** Launched under
  `systemd-run --user --scope -p Delegate=yes`, atrium splits its scope into a
  leaf for itself and a leaf for the panes. The panes' leaf gets `memory.max`
  sized from the kernel's own `memory.current` with headroom that shrinks
  geometrically inside the machine's reserve (never pinned to current use),
  `memory.high` at 90% of that headroom, and swap closed, since
  `memory.max` counts RAM only and a capped pane with swap open was measured
  swapping instead of stopping. Past the cap the kernel's cgroup OOM killer
  acts inside the panes. The cgroup is taken before the first pane spawns (a
  pane inherits atrium's cgroup, and atrium can only take one it's alone in),
  and each pane moves in right after its spawn.
- **A deny list for agents.** Fleets take `deny` (session-wide, including
  ctl-spawned workers) and per-agent `deny`; `ATRIUM_DENY` adds operator
  rules. Entries are claude permission rules or bare command prefixes, and
  every claude pane also carries built-in rules refusing any command that
  names `CARGO_MAKEFLAGS`, so an agent can't strip the compile pool. The rules
  go to claude's `--disallowedTools`, which was measured to hold under
  `--dangerously-skip-permissions`, to beat a matching allow rule, and to
  check each part of a compound command. It matches command text, so it is a
  guardrail, not a sandbox. The fleet banner counts the rules and warns when
  a rule targets a non-claude agent it can't bind.

### Fixed
- **The ancestry check works on Linux under ssh, sudo and WSL.** The first run
  of the test suite on Linux found that every ancestry walk ended in "unknown":
  `/proc/<pid>/exe` of another user's process (`sshd-session`, `sudo`, WSL's
  root relay) is unreadable, and that was treated as "cannot tell". Another
  user's process can't have been renamed by our agent, so its name now decides
  it; one calling itself `atrium` still fails closed, as does any unreadable
  process of our own uid.
- **The suite passes on Linux.** Five tests assumed macOS: `exec -a` (Ubuntu's
  `/bin/sh` is dash), a small socket send buffer, a global git identity, and
  two tests that shared a socket path. The compile pool's FIFO transport is now
  tested on Linux, and cargo was measured obeying it there too.
- **A fleet agent's `prompt` is no longer silently dropped.** The `prompt` key
  becomes `--append-system-prompt`, and atrium then appended its own ctl
  directive and worktree norms as a second flag. claude keeps only the last
  one, so in any fleet with `allow_ctl` or worktrees the agent never saw its
  own prompt. atrium now folds every system-prompt payload into one flag: the
  agent's own first, then atrium's.
- **A pane that never takes delivery can no longer grow the send queue without
  bound.** Undelivered `ctl send`s were queued with no limit, and a pane wedged
  on an open dialog never drains its queue. Each target now holds at most 32.
  Past that, `ctl send` returns an error telling the sender to check `ctl
  status`, and a bus `--to` wake is skipped (the message stays on the bus).
- **Transcript tailing is bounded more tightly** (`nativelite-agsess` 0.2.1): an endless line can't
  grow a session's buffer, and the largest single read is 4 MiB instead of
  16 MiB. That 16 MiB read was the allocation that aborted atrium when a
  fleet's parallel builds exhausted system memory.

## [0.32.0] - 2026-09-14

### Added
- **Fleet tiles are labelled with the agent's name.** Every tile's top border
  showed `index:command`, and since a fleet's agents all run `claude`, a 2x4
  grid read ` 1:claude ` eight times. The border now shows the pane's role — the
  fleet agent name, or a `ctl spawn --role` — as ` 3:engine `, falling back to
  the command for panes without one. The role is sanitized before it is drawn: a
  ctl role arrives raw and an ESC in it would otherwise reach the real terminal.
- **Select and copy text inside one tile.** In a tiled window the host
  terminal's native selection runs across every neighbouring tile and the
  borders, and with mouse mode on (`Ctrl+A m`) atrium dropped drags, so text in
  an agent's tile could not be selected cleanly either way. With mouse mode on, a
  left drag now selects within the tile it started in — highlighted in reverse
  video and clamped to that tile's content however far the pointer strays — and
  the release copies it: OSC 52 to the host terminal, and on Windows also the
  system clipboard directly (no dependency on the terminal's OSC 52 support or
  ConPTY passthrough). Rows are joined with newlines, trailing padding trimmed,
  double-width glyphs copied once. A plain click still just focuses. Only the
  visible screen is selectable (no scrollback); single-pane and zoomed views keep
  the host's native selection with mouse mode off.

### Changed
- **Requires `nativelite-ansi` 0.3, `nativelite-vterm` 0.5, `nativelite-pty` 0.4
  and `nativelite-agsess` 0.2** (pty for `pty::cmdline`, agsess for
  `AgentSession::awaiting_tool`; all released alongside this version). Cell width
  is the `ansi::CellWidth` enum instead of a `0`/`1`/`2` `u8`, and a screen's
  cursor is a named `ansi::Cursor { row, col }` read through `cursor()` instead
  of a public tuple, so a transposed row/column no longer type-checks. vterm keeps
  one cursor (the active buffer's) instead of mirroring its own after every token,
  which also fixes one stale cursor: an app entering the alt screen and opening a
  synchronized update in one sequence (`?1049;2026h`) had atrium park the terminal
  cursor at the pane origin until the update closed. Otherwise vterm's final
  screens are checksum-identical to the old code, and feed throughput is within
  noise.
- **The launch trust mode is stored as the `TrustMode` enum, not a `u8` code.**
  The global used a hand-written codec whose numbering disagreed with
  `TrustMode::rank()` (so one integer mistaken for the other would silently raise
  or lower an agent's permission posture) and decoded any unknown code to `Off`.
  It now holds the enum itself; `rank()` is the only integer projection left.
  No behavior change. (r10 audit B3.)
- **Agent ids are a type, not a bare `usize`.** A pane carries two integer ids
  from different counters — its split-tree id and its ctl agent id, which the
  subtree authorization guard compares — and both were `usize`, so passing one
  for the other compiled cleanly and misrouted a `send`/`status`/`kill` scope
  check. The agent id is now `ctl::AgentId` through the spawn tree, target
  resolution, `in_subtree`, the audit log and the reply builders (a plain number
  on the wire), pinned by a `compile_fail` doctest. The token-authenticated caller
  is also no longer written back into the request's self-reported `caller` hint;
  it is passed separately as an `AgentId`. No behavior change. (r10 audit B4.)
- **Drift traps removed (r10 audit B5–B7), no behavior change.** `normalize_path`
  (folder-trust keys and worktree containment) had two byte-for-byte copies; now
  one, in `resolve`. A command's read-only posture and audit label moved onto
  `impl Cmd`, and the read-only gate is an exhaustive match, so a new command
  cannot silently fall out of it. The `--identity` and `-n`/`--grid` parsers
  share one separated/glued flag tokenizer (`argv::valued_flag`). The `/bin/ps`
  path and pid-column parsing used by the crash sweep, orphan scan and warden
  are single-sourced (`reap::PS_PATH`, `reap::pid_columns`).
- **Control replies are a typed `ctl::Reply` enum.** The ~17 `reply_*` builders
  each hand-assembled JSON from string keys, and the server re-parsed its own
  reply to fill the audit log. Every reply shape is now a `Reply` variant with
  one serializer (`Reply::to_value` / `to_json`); the builders return it, the
  server keeps it typed until the socket write, and the audit outcome is read
  from the enum. The wire JSON is byte-identical — pinned by a golden test whose
  21 expected strings were captured by running the pre-enum builders. (r10 audit
  B12; `reply_*` now return `Reply` instead of `String`.)
- **`bar::PaneInfo` carries `attention: Attention` instead of three bools**
  (`activity`, `exited`, `waiting`), so contradictory combinations can't be
  built and the exit-over-waiting-over-activity precedence lives in
  `Attention::from_facts`. Bar output is unchanged. (r10 audit B9; a breaking
  change for anyone constructing `PaneInfo` directly.)

### Fixed
- **Keys typed right after `Ctrl+A :` go to the command prompt, not the pane.**
  Only keys in a *later* terminal read reached the prompt: anything arriving in
  the same read as the `:` — a paste, a fast typist, a slow link — was forwarded
  to the focused pane, which ran it (and the prompt then swallowed whatever came
  next). They are now fed to the prompt that just opened.
- **Best-effort failures are no longer invisible.** A session snapshot that
  cannot be saved (so `atrium recover` would have nothing), an orphan watchdog
  that fails to start (unix), a warden decision the bus refuses, and a pane pty
  resize that fails are now shown in the status bar, once per failure streak. A
  failed snapshot is retried instead of being marked written; the watchdog is
  retried every few seconds instead of every tick; and on a failed resize the
  pane's emulator no longer changes size without its pty. (r10 audit B8.)
- **A failed crash-registry write is no longer reported as done.** The registry
  is the record a crash sweep kills from so pane process trees don't leak. The
  live rewrite dropped its `Result` and told the warden it had happened anyway,
  and teardown's `settle_registry` returned "survivors are on disk" even when the
  write failed — so the record could go silently stale and orphans leak after a
  crash with no signal. A failed write now keeps the warden's tamper baseline,
  is surfaced once per failure streak (audit log, `decision_needed` on the bus,
  status bar), and is retried every few seconds until it lands; teardown prints
  the unrecorded survivors instead of implying the watchdog has them.
  `reap::settle_registry` now returns `io::Result<bool>`. (r10 audit B2.)
- **Prompts, branch names and fleet args containing `&`, `|`, `%` or quotes no
  longer break Windows agent launches.** A `.cmd` shim (Claude Code's
  `claude.cmd`) ran as `cmd /C <shim> args…` with args quoted by argv rules, which
  cmd.exe does not use: a bare `&`/`|`/`^` split the line — every later flag
  (`--permission-mode`, `--session-id`) silently dropped, the r8 failure shape —
  and `%NAME%` expanded. atrium now spawns the shim directly and `pty` (≥ the
  `pty::cmdline` release) builds the cmd.exe line with the batch-safe encoding
  Rust std adopted after CVE-2024-24576. The second hand-built `cmd /c` line —
  `mklink /J` for sibling-crate junctions — uses the same encoding, so a path with
  `&` or `%` makes a junction instead of silently falling back to a copy. The
  shim-safety guard now covers the worktree norms as well as the ctl directive.
  (r10 audit B1.)
- **The bar names a window by the agent you're looking at.** A window's bar entry
  (`N:claude:<role>`) always took the window's *first* pane, so zooming or
  focusing any other fleet agent still read as the first one (`1:claude:lead`
  while you were in `engine`). It now follows the focused pane.
- **A `ctl send` / bus wake no longer lands on top of what the human is typing.**
  Delivery waited only for the target to reach its prompt, so if you were
  mid-sentence in that pane the queued text was appended to your draft and the
  Enter submitted both. atrium now tracks unsent input per pane from the keys it
  forwards (typing marks it dirty; Enter or Ctrl+C clears it; Esc, focus and mouse
  reports don't count) and holds deliveries while a draft is open. A draft left
  untouched for 5 minutes is treated as abandoned so a stray key can't wedge a
  pane's queue.
- **A delivery can no longer answer an open question or approve a plan.** agsess
  decays any session quiet for a minute to `Idle`, including one sitting on a
  question, permission or plan-approval dialog — and atrium delivered into `Idle`,
  so its Enter picked the highlighted option. Seen live: two plan-mode agents
  "approved" their own plans. Delivery now also waits while the transcript ends on
  an unresolved `tool_use` (agsess `AgentSession::awaiting_tool`), however old.

## [0.31.0] - 2026-09-12

### Added
- **`atrium --version` (and `-V`).** There was none: an unrecognized flag falls
  through to "the command to host", so `atrium --version` reached the terminal
  check and died with `stdin/stdout must be a terminal` — the first thing anyone
  types into a bug report, answering with an unrelated error. It now prints
  `atrium <version>` on stdout and exits 0, before the terminal is taken, and works
  after an `--identity` (which is stripped first).
- **A hung test can no longer wedge the machine that ran it.** `cargo test` has
  no per-test timeout and this project has no CI to kill a stuck job, so a test
  that deadlocked produced no failing line and no end — the last one was found
  only because someone noticed the terminal had not moved. `./dev.py test` now
  runs each invocation under a wall-clock budget (`ATRIUM_TEST_TIMEOUT`, default
  300 s; the suite takes ~15 s), kills the whole **process tree** on expiry —
  cargo alone would leave the panes, ptys and `ctl` clients a hung test spawned
  parked forever — and exits `124`, the code `timeout(1)` uses, so a hang is
  distinguishable from a failure. It then re-runs the suite serially to name the
  culprit: in parallel mode libtest prints a test's name only when it *finishes*,
  but under `--test-threads=1` it prints the name first, so the last
  unterminated line is the test that never came back (`!! THE HANG IS: …`). If
  the serial re-run passes, that is reported too — an intermittent hang, or one
  that needs parallelism, is a different bug and says so. Ctrl-C now kills the
  tree as well.

## [0.30.0] - 2026-09-06

### Added
- **`atrium reap` collects orphaned pane groups, and the watchdog no longer
  depends on a file to find them.** Every pane now carries
  `ATRIUM_SESSION=<owner pid>:<owner start time>` — injected unconditionally,
  where the ctl env was injected only under `--allow-ctl`, so a pane in a plain
  session carried no marker at all and nothing could recognise it afterwards.
  A pane is collected only when it carries the marker, is its own
  process-group leader, and its owner is provably gone; anything ambiguous is
  skipped, so concurrent sessions are safe by construction. Liveness uses
  `pid_running` (`kill(pid, 0)` succeeds on a zombie), the start time defeats
  pid reuse, and identity is `proc_pidpath` + `(dev, ino)` rather than the
  forgeable `argv[0]`. `atrium --reap-orphans` runs the same sweep at startup,
  opt-in, printing every victim. Unix only: on Windows the Job Object already
  enforces this in the kernel.

### Fixed
- **The pty stranding that made atrium degrade until reboot was never atrium's
  bug.** `pty-rs` leaked a terminal into every child it spawned: it set
  `FD_CLOEXEC` on the master and checked the result, but `fcntl` is variadic in
  C and was declared there as a plain three-argument function — on Apple ARM64
  a variadic argument travels on the stack while a fixed one travels in a
  register, so the flag never reached the kernel, and `fcntl` returned 0, so
  the error check reported success on a call that did nothing. The slave had no
  `FD_CLOEXEC` at all. Every pane child therefore inherited its own master on
  fd 3 and a second slave on fd 4, and a pane that outlived its atrium pinned
  terminals nothing could reclaim — the holders are already exiting, blocked
  revoking a controlling terminal another process still holds open, sitting in
  state `E` where SIGKILL does not touch them. That is what drained the pool to
  526 ptys against macOS's 511-slot limit, and why the only known recovery was
  a reboot. Fixed upstream in `pty-rs` `c0caa6d`; this is the dependency bump.

  The two lifecycle tests that failed intermittently
  (`a_sigkilled_atrium_still_takes_its_tree_down` and its no-registry twin) were
  never wrong about teardown. The watchdog woke on pipe EOF and killed the
  group correctly in under 800ms; the tests were timing out against corpses
  that could not finish exiting, because `kill -0` cannot tell a process stuck
  mid-exit from a live one. The suite goes from 68/70 to 70/70, adds zero
  stuck processes and zero leaked ptys per run (previously 4+ and ~10), and
  runs in 5s instead of 13-16s — with no change to atrium's own code.
- **A clean teardown deleted the crash registry even when panes had survived
  it.** The `remove_file` ran unconditionally, immediately after the check that
  had just proved survivors existed — so on the one path where recovery was
  needed, atrium destroyed the only record of what to kill, downgraded the
  failure to a warning printed to a terminal it was about to tear down, and
  exited. The watchdog then woke on pipe EOF, read an empty registry, and
  killed nothing. The registry is now rewritten with exactly the surviving
  groups (dead pgids are dropped, since a dead pane's pgid can be reused), and
  a survivor keeps the stamp the sweep needs to collect it later.
- **A fleet file could point an agent anywhere on the filesystem and nothing said
  so.** `cwd` and `add_dirs` were joined onto the fleet file's directory with no
  resolution and no disclosure, and `add_dirs` becomes `claude --add-dir` — read
  access to `~/.ssh`, `/etc` or a sibling checkout, granted by a file an *agent*
  may have written and a human approves by running it. `fleet up` now resolves
  every one of those entries **through symlinks** before the blocking Enter (see
  31774f0) and names, on that screen: each directory that is not a plain
  subdirectory of the anchor, where it really lands, whether it exists, and
  whether it is or contains a known credential store — plus the identity each
  agent comes up on, which was disclosed nowhere. Nothing is refused: a sibling
  checkout is a documented, legitimate use, and the README example is unchanged.
- **The banner and the launch were two different computations.** `cwd`/`add_dirs`
  were resolved once for validation and again inside the spawn, so a symlink
  re-pointed during the operator's Enter window turned an acknowledged path into
  a different grant. The child is now spawned with the *resolved* paths that were
  disclosed. (This narrows the race; it does not close it — re-pointing a
  directory component of the resolved path between the ack and the spawn would
  still move it.)
- **A fleet file could repaint the screen it was being approved on.** The JSON
  parser decodes `\u001b`, so an agent name, path or identity could carry a real
  ESC into the banner, `fleet ls`, the unknown-fleet-name list, or — through
  `pane.role` — the live status bar and overview. All of those are now defanged
  (controls, DEL, C1 and the bidi/invisible formatting characters rendered as
  visible `\u{..}`; backslashes deliberately left alone so Windows paths stay
  legible).
- **A `cwd` naming a regular file is now refused before the terminal is taken**
  (it is checked with `is_dir`, not existence), instead of failing in the pty
  spawn with panes already up.
- **The nested-session detector was dead code on macOS, and so was crash
  recovery.** `warden::session_pids` and `reap::reap_stale` scanned
  `std::env::temp_dir()` while registries are written to the fixed
  `reap::registry_dir()` (`/tmp` on unix, chosen precisely so `$TMPDIR` cannot
  move the ceiling). On macOS `$TMPDIR` is a per-user `/var/folders/…/T/`, so the
  two never met: the warden enumerated zero sessions on every tick, and a crashed
  session's pane trees were never swept while its registry accumulated on disk.
  Both now ask `reap` where registries live.
- **An `exec -a atrium` shim could lift the session ceiling in one line.** The
  ancestry walk decided "is this hop an atrium?" from `ps -eo comm=`, which on macOS
  prints **argv[0]** — chosen by the watched process. A pane could interpose a
  fake "atrium" between itself and its session; the walk stopped at the fake, read
  the fake's registry (nonexistent, or agent-authored), and applied no ceiling. No
  double-fork required. A hop now counts as atrium only when the *kernel's*
  executable for that pid is the same file as ours, by `(st_dev, st_ino)` —
  `proc_pidpath` on macOS, `/proc/<pid>/exe` on Linux.
- **Deleting the parent's registry no longer removes the ceiling.** The cap read
  the parent's policy from disk and, finding nothing, capped nothing — so
  `rm -f /tmp/atrium-session-$PPID.pids` from a pane turned it off. An unreadable
  policy now caps to `plan`: the kernel still says we are nested, and that half
  cannot be deleted.
- **An unreadable process table no longer means "no ceiling".** `atrium_ancestor`
  mapped every failure onto "no ancestor", which the caller read as "not nested".
  It now reports four states, and a walk that did not complete is *unproven* — the
  posture is left alone and the operator is told, rather than the ceiling
  silently disappearing.
- **A deleted session registry is reported.** Only a *changed* file alerted, so
  the stronger tamper — deleting it — was silent.
- **On Windows, any `ctl` request or reply larger than 8 KiB deadlocked.**
  `PIPE_NOWAIT` writes are all-or-nothing: a `WriteFile` whose length exceeds the
  free buffer space writes *zero* bytes, not a partial. Both the server's reply
  path and the client's write loop handed the OS the whole remaining payload, so
  anything over one pipe buffer wrote nothing, forever, and the exchange hung —
  measured as a hard wall at exactly 8192 bytes (1 KiB fine; 8192, 12k, 20k and
  32k all delivered 0). Every write is now capped to one pipe buffer, which
  always fits once the reader has drained; sizes 1 KiB through 32 KiB are
  delivered intact. Invisible from a Mac: the module type-checked against
  `--target x86_64-pc-windows-msvc` for weeks and this only appeared the first
  time it was executed on Windows hardware.

### Changed
- **`capped_by=` is gone from the session registry, and nothing self-declares any
  more.** It was a self-declaration in a mode-0644 file at a fixed path owned by
  the same uid the agent runs as. A parent now derives the same answer itself,
  from the process table and executable identity, applying the identical
  predicate the child applies. It also fixes the mismatch that made a correctly
  nested *grandchild* look like an escapee: `capped_by` recorded the nearest
  ancestor while descent was walked 64 hops.
- **A second descent signal: the pty session id.** A plain double-fork moves ppid
  to 1 but leaves the session id untouched, so an atrium launched that way inside a
  pane is now visible where the ancestry walk lost it. One `setsid()` still sheds
  it — the same act that already defeats process-group teardown.

### Removed
- **`ATRIUM_WARDEN=enforce`.** The warden no longer kills anything. Under a correct
  ancestry rule the enforceable set is empty by construction, and the only
  sessions left to accuse are indistinguishable from an ordinary reparenting — a
  pane's launcher shell exiting is the same shape as a deliberate double-fork.
  Worse, the kill was steerable by its target: `enforce` read the *suspect's own*
  registry and signalled every process group it listed, so one `printf` into a
  file at a predictable path turned the warden into an agent-directed kill
  primitive. `warden`'s module docs carry the full reasoning, including the part
  that has not changed: at the same uid nothing proves a descendant is *honouring*
  a ceiling, and this is a tripwire, not a boundary.

### Security
- **The `ctl` control channel was audited end to end, and the nine defects the
  audit found are closed on both platforms.** `atrium ctl` reaches a running atrium
  over a unix socket or a Windows named pipe, served by the single 15 ms event
  loop that drives every pane — so a defect there is not a slow command, it is
  every pane in every window frozen. What was wrong:

  * **A reply larger than the socket buffer was silently cut in half.**
    `respond()` called `write_all` on a *non-blocking* socket, which returns
    `WouldBlock` after a partial write, so `atrium ctl audit` on a real fleet
    printed half a JSON document and exited failure. Replies now go to a
    per-client outbox, flushed a slice per tick, and a writer that stalls is
    dropped on a deadline instead of parked forever.
  * **One silent client could take the whole channel out.** Connect, send
    nothing, hold the single accepted slot — no token required, so the denial
    was available pre-auth to anything that could reach the endpoint. There is
    now a bounded pool (`MAX_SLOTS = 8`) with a deadline on every slot. Refusals
    are counted and announced at a bounded rate, replacing an `eprint!` from
    inside the accept loop — an unbounded terminal write on the run-loop thread,
    at whatever rate an attacker connects.
  * **A hostile endpoint could make `atrium ctl` allocate without limit, and a
    truncated reply came back as success.** The client accumulated until a
    newline that never arrived (64 MiB pushed in 250 ms became a 67 MB `String`),
    and EOF before a newline returned `Ok` over a half-read answer. `MAX_REPLY`
    now caps the reply, EOF without a newline is an error, and three budgets
    bound the exchange — a stall deadline, a total deadline, and the poll
    interval — read by both platforms from one place instead of four unrelated
    literals.
  * **An oversize request took the one code path that skipped the cap.** The
    newline branch of the framer did not check `MAX_REQUEST`; it does now, and
    answers with a bounded error rather than growing a buffer.
  * **Windows: flushing a reply blocked the entire multiplexer.** `respond()`
    called `FlushFileBuffers`, which does not return until the client reads, so
    one `ctl` client that asked a question and never read the answer froze every
    pane. The flush could not simply be deleted — `respond()` disconnects
    immediately after, and `DisconnectNamedPipe` discards data the client has not
    read, so removing it alone would have traded a visible hang for silent reply
    loss. The disconnect is now deferred through a `Writing`/`Draining` state
    machine. Measured on Windows: `respond()` returns in 2.3 ms against a
    non-reading client, where before it never returned.
  * **Windows: a short `WriteFile` was reported as a complete reply, and any
    request over 8 KiB lost its head.** Message mode discarded the remainder of a
    message the 8 KiB read could not hold and handed the run loop a fragment
    beginning mid-payload. Byte mode with a reassembling framer replaces it, and
    a short write is now reported instead of returned as `Ok`.

  The unix hardening was then mutation-tested — nineteen one-line mutations
  against the shipping code, applied and reverted one at a time. Fifteen were
  caught by a precisely-named test; the four that were not exposed guards that
  could not fail, including one whose failure mode was to hang `cargo test`
  forever with no CI to kill it. All four are fixed and re-checked against the
  mutation that had survived them. The Windows half was written on a Mac and
  executed on a Windows box before it shipped; `tests/win_ipc_verify.rs` records
  the raw `(ok, n, err)` triples the OS actually returns.

  **What this does not claim, by design.** Every mitigation here admits a process
  running as the *same user*, which is exactly what a hosted agent is: peer-cred,
  mode 0600 and the Windows SDDL bound the damage, they do not prevent it.
  Defending against a same-user attacker is an explicit **non-goal** — atrium's
  scope is fleet and agent safety (a pane cannot impersonate a sibling or claim
  operator, credentials stay scoped) plus keeping a *different* user off a shared
  box. A process already running as you has won by far easier paths: your env,
  your files, `~/.claude.json`, your OS vault. So the unix endpoint tripwire (a
  `(dev, ino)` re-stat, which announces a socket swapped underneath atrium) is a
  cheap bonus the unix path happens to afford, and its absence on Windows — where
  a named pipe has no `(dev, ino)` and a same-user process can add an instance
  under atrium's name — is a documented non-goal, not an open defect. Closing it
  would need the server to authenticate itself to its clients with real crypto,
  which is over-engineering for a single-user local tool.
- **On Windows, a `..` that popped a directory which does not exist reported the
  path as *inside* the fleet's granted tree.** `real_path` relied on
  `canonicalize` failing for a missing component, which holds on unix; Windows
  collapses `..` *lexically* before touching the filesystem, so
  `<base>/not-created/..` resolved to `<base>` and the reachability guard
  answered `Inside` — the cannot-tell-renders-as-inside fail-open the module
  exists to prevent, on the path that decides which directories a fleet discloses
  and hands an agent via `--add-dir`. Every `..` must now pop a directory that
  actually exists (a filesystem check, not the lexical surgery the module rightly
  forbids) or the answer is `Unverifiable`. Unix behaviour is unchanged, and
  `link/..` still resolves through the filesystem.

## [0.23.0] - 2026-09-01

### Fixed
- **`board set` / `bus pub` accept unquoted spaced values.** The shell splits
  `msg=merged the PR` into three argv tokens; the parser now rejoins continuation
  words into the current field's value, so `atrium ctl bus pub deploy msg=merged the
  PR url=…` works without quoting (a token with `=` starts a new field; a token
  without `=` appends to the current one).
- **Text selection works by default.** Mouse capture is now **off** at startup, so
  dragging selects/copies text as in any terminal; `Ctrl+A m` turns capture on
  (click-to-focus, wheel-scrolls-the-hovered-tile) when you want it.
- **Pane labels are 1-based**, matching the status bar. The `board`/`bus` "by/from"
  attribution for an unnamed pane now reads `pane 1`, `pane 2` (was `pane 0`), so
  it lines up with the bar's `1:`, `2:`. (Roles remain the stable identity.)
- **atrium no longer freezes at startup on a machine with many/large agent
  transcripts.** The agent-status monitor (`agsess`) discovered stale sessions at
  cold start but left them un-tailed, so the first status poll `read_to_end`'d
  every historical transcript — on a box with a real fleet (hundreds of sessions,
  several hundred MB each) that was >1 GB of reads in one loop tick, freezing the
  event loop for tens of seconds (queued `ctl send`s never delivered, nothing
  repainted). Fixed in `agsess`: a stale session is marked *caught up* (length
  only, no read) so later polls tail only new bytes, and a single tail is now
  capped at 16 MiB (reads the recent tail, resyncs at a line boundary). atrium picks
  this up via its `agsess` dependency.

### Changed
- **The coordination layer (board + bus) moved into the new [`abus`] org crate**
  (the one-concern rule; atrium stays "multi-agent terminal + broker"). No behavior
  or API change — `atrium::board` / `atrium::bus` are re-exported from `abus`, so the
  `ctl` surface and everything else are byte-for-byte the same. The 16 board/bus
  unit tests moved with the code.

[`abus`]: https://github.com/nativelite/abus

### Added
- **Overview — `Ctrl+A o` — mission control for a fleet.** A full-screen panel of
  the agent tree colored by live status (green working, amber waiting-on-you, cyan
  waiting-for-a-message, grey idle, red exited), a counts header, and any open
  `decision_needed` events up top. A selection cursor moves with `j`/`k` or the
  arrows; **Enter dives into that agent** (focus + zoom its pane); Esc / `Ctrl+A o`
  closes. Built to scale past the `Ctrl+A <digit>` limit — you *select* an agent,
  you don't *number* it — so the same panel works at 3 agents and at 300. Updates
  live at ~1 Hz (calm, not flickering).
- **`atrium fleet up <name>` now takes `--allow-ctl` / `--trust <policy>`**, so a
  saved roster can coordinate over the control plane (board + bus) — the fleet
  path previously always ran without ctl. The ctl endpoint is bound *before* the
  fleet's panes spawn, so each agent is born with `ATRIUM_CTL` in its env (a fleet
  spawns its whole roster up front, unlike the single-pane path).
- **Fleet agents can auto-start** via a per-agent `"kickoff"` field in
  `atrium.fleet.json` — appended as the trailing positional prompt, so claude reads
  it as the first user message and begins working the moment the fleet comes up
  (no more waiting for a human to type). Absent ⇒ the agent idles as before.
- **`--identity` accepts multiple keys — one agent, several credentials.** Give a
  comma-separated list (`atrium --identity work,hf claude`) and each resolves to its
  own environment variable(s) and they're all injected into that pane. Pairs with
  the new `akey` per-key env-var support: `akey set hf --for huggingface` stores a
  Hugging Face token as `HF_TOKEN`, `akey set X --env VAR` for anything custom — so
  an agent can hold, say, `ANTHROPIC_API_KEY` + `HF_TOKEN` at once. A name that
  fails to resolve is surfaced in the bar without sinking the others.
- **Command prompt — `Ctrl+A :` — open any shell/program in a new pane.** Type a
  command line (e.g. `wsl`, `wsl -d Ubuntu`, `pwsh -NoLogo`, `claude`, a quoted
  path with spaces) and Enter opens it in a new window, mid-session — no longer
  limited to the command atrium was launched with. The prompt shows on the bar row
  with the cursor; Esc or Ctrl+C cancels, Backspace edits. Quoted arguments are
  honored so a path with spaces stays one argument.
- **The bus — topic-routed pub/sub for a coordinating team** (coordination layer
  part 2, the active complement to the board's durable state). A teammate
  publishes a **structured event** to a **topic**; teammates **pull** the topics
  they subscribe to. Command surface (all `--allow-ctl` gated, like the board):
  - `atrium ctl bus pub <topic> [--decision] <field=value…>` — publish. Default
    urgency is **`fyi`** (cheap, informational); `--decision` (or
    `--kind decision_needed`) marks an **escalation** that needs a human/lead
    answer.
  - `atrium ctl bus sub <topic…>` — subscribe (merged); `*` is the firehose.
    `atrium ctl bus unsub [topic…]` drops interest (empty ⇒ all).
  - `atrium ctl bus feed [--since <seq>]` — pull your subscribed events, resumable
    via the returned `cursor`. Rendered as a colored feed (amber `!` decisions,
    dim `·` FYI, clickable URLs); `--json` for the raw form.
  - `atrium ctl bus resolve <seq>` — mark a decision answered.
  - **Backpressure is built in:** no echo of your own events, pull-not-push (you
    only pay for topics you own), a per-agent publish **rate cap** (20 events /
    10 s), and a **bounded ring** (512 events, oldest fall off). The server
    derives *who* from the caller's role/pane, so a worker can't publish or
    subscribe as someone else.
  - **`ATRIUM_BUS=<file>`** persists the feed + subscriptions across a restart
    (atomic snapshot), mirroring `ATRIUM_BOARD`.
- **`Ctrl+A b` is now a board **+** bus dashboard.** The overlay shows the board on
  top and the bus feed below a divider — open `decision_needed` escalations first
  (amber), then recent events. Its title shows `N decisions awaiting you`.
- **Open decisions escalate on the status bar.** When the bus has unresolved
  `decision_needed` events and no flash note is up, the bar shows
  `N decisions need you · Ctrl+A b` — the bus's push channel to the human.

## [0.22.1] - 2026-08-31

### Fixed
- **Resizing during an agent's boot/reconnect no longer leaves it drawn in a
  corner.** A single pty resize can be missed by an app mid-boot (claude while
  `/rc` is connecting), so it kept rendering at the stale size in the top-left of
  the enlarged terminal. On a resize atrium now forces a full redraw of the focused
  passthrough pane with a second resize (size-1 → size) — which fires even during
  boot, unlike the previous nudge that only ran once the pane had painted. Size is
  also polled faster (150 ms, was 400 ms) so a resize settles sooner.

## [0.22.0] - 2026-08-31

### Added
- **Live board panel — `Ctrl+A b`.** A full-screen dashboard of the shared board:
  a status glyph + colored `status` (● done green, ○ blocked red, ◐ in-progress),
  the key bold, remaining fields dim with **clickable URLs**, and the writer in
  parens. It updates **live** — any `ctl board` write repaints it — while the panes
  keep running underneath (drained and emulated, just not painted); keystrokes are
  swallowed so they don't reach the hidden panes, and `Ctrl+A b` again drops you
  back with the panes repainted and the cursor restored. This is the visual payoff
  of the board (and the future home for pub/sub bus events). Status colors and the
  clickable-link rendering are now shared between the panel and the CLI board view.

## [0.21.3] - 2026-08-31

### Fixed
- **The status bar no longer disappears on initial load** (until the agent's UI
  settled / remote-control connected). A passthrough app emits a full-screen erase
  (`ESC[2J`) at startup and again as it settles; `2J` ignores the scroll region and
  wipes the bar row, and atrium only repainted the bar on a change or a 500 ms
  heartbeat. atrium now repaints the bar immediately after the splash→app handoff and
  after any full-screen clear, so the bar is present from the first frame.
- **A newly-switched passthrough pane no longer scrolls into the bar row** (seen as
  the `Ctrl+A !` shell "shrinking" a row after the first command). `switch_window`
  and the repaint nudge now re-assert the bar-protecting scroll region (`rows-1`)
  before clearing — a passthrough app can reset the real terminal's scroll region
  while it runs, and without restoring it the next pane could scroll over the bar.

## [0.21.2] - 2026-08-31

### Added
- **`Ctrl+A !` opens a plain shell in a new window.** Every other pane runs your
  launch command (e.g. claude); this gives you a shell to drive `atrium ctl` from —
  so you can run `atrium ctl board list` and actually *see* the rendered, colored,
  clickable board view (agent tool-output panes render it plainly). The shell gets
  the ctl env injected like any pane, but no trust posture (it isn't an agent).
  Uses `$SHELL` / `%COMSPEC%`.

## [0.21.1] - 2026-08-31

### Added
- **Rendered board view with clickable links.** `atrium ctl board list` / `get` /
  `set` now print a human table instead of raw JSON: one line per entry, the
  `status` field **colored** (green done/shipped, red blocked, cyan in-progress,
  amber waiting), any `http(s)` value rendered as an **OSC-8 clickable hyperlink**,
  and the writer shown dim (`by …`). Field names stay freeform — the coloring keys
  off whatever you put in `status`, and links off anything URL-shaped. Pass
  `--json` for the raw machine reply (scripting). `del` prints a one-line
  confirmation.

## [0.21.0] - 2026-08-31

### Added
- **The shared board — a source-of-truth tracker for a coordinating team.** New
  `atrium ctl board set <key> <field=value…> | get <key> | list | del <key>`. Where
  `send` is the ephemeral message stream, the board is the durable current truth
  (`auth: DONE, owner: Max, url: …`) — a schemaless `key → fields` map living in
  the atrium daemon. Because atrium is the single broker process, it's a plain map
  behind the pipe: single writer, no locking, no consensus. A lead reads
  `board list` for status/owner/blocker instead of re-scraping teammate
  transcripts (the readback gap from real use); teammates update their own entry
  as they work. Shared by the whole session (no per-teammate walls); every write
  records `by` and is audited. Gated by `--allow-ctl`; set `ATRIUM_BOARD=<file>` to
  persist across restarts (in-memory otherwise). The injected agent directive and
  the atrium-coordinate skill now teach teammates to keep the board current.

  This is the first increment of atrium's coordination layer; a topic-routed pub/sub
  bus (structured `fyi` vs `decision_needed` events, backpressure) is the planned
  second half, at which point the board + bus extract into an `abus` org crate.
  New `atrium::board` module (`Board`, `Entry`, snapshot persistence).

## [0.20.1] - 2026-08-31

### Fixed
- **Redraw fragments at the bottom of a passthrough pane** (e.g. claude's `/`
  command menu leaving overlapping text). The status bar painted itself with
  `ESC 7`/`ESC 8` (DECSC/DECRC), whose single cursor-save slot is **shared** with
  the hosted app — claude parks its cursor there to draw a popup and restores it
  later, so a bar repaint landing in between corrupted claude's saved cursor and
  its next draw landed in the wrong place. atrium now tracks the cursor itself (the
  tiled master carries it; a passthrough pane is fed to its emulator) and
  repositions with an explicit CUP after the bar instead of DECSC/DECRC — no
  shared state, no fragments. Tiled mode was already immune (the app's cursor
  saves never reach the real terminal).

## [0.20.0] - 2026-08-31

### Added
- **Scroll the tile your mouse is over.** The wheel now scrolls whichever tile the
  cursor is hovering — not just the focused one. atrium routes a wheel notch to the
  pane under the cursor, translated into that pane's inner coordinates, and
  forwards it as a mouse-wheel event to the app. It only forwards to a pane whose
  app actually enabled mouse tracking (sniffed per-pane from its output), so
  hovering a claude tile scrolls it while a bare shell never receives stray bytes.
- **Mouse capture is now ON by default** (was opt-in via `Ctrl+A m`): a click
  focuses the pane under the cursor and the wheel scrolls the hovered tile out of
  the box. Native text selection while captured is **Shift-drag**; `Ctrl+A m`
  still toggles capture off for the terminal's own mouse. Falls back to off if the
  terminal refuses capture.

## [0.19.0] - 2026-08-31

### Added
- **A themed color identity (`atrium::theme`).** One shared, vivid truecolor palette
  drives both the status bar and the tile borders, so the chrome reads as a
  designed system and states are distinguishable at a glance:
  - **Status bar** is now a dark themed statusline (was a raw reverse-video strip):
    a cyan **`atrium` signature chip**, and each window entry colored by its state in
    the *same* language as the tile borders — focused = bright cyan, waiting =
    amber, exited = red, background-activity = green, idle = dim grey. The visible
    text (and every column) is unchanged; only color was added.
  - **Tile borders** moved from muted 16-color indices to the shared vivid palette,
    so a focused pane (bright cyan) clearly jumps out from idle (dim grey) — the
    contrast complaint.
  - **Startup splash** wordmark now sweeps a cool per-letter gradient (cyan → azure
    → indigo → violet) instead of flat cyan.

  All colors live in one place (`src/theme.rs`) for easy tuning.

## [0.18.1] - 2026-08-31

### Fixed
- **`automode` and `skip` are now distinct policies (0.18.0 conflated them).**
  0.18.0 mapped `automode` straight to `--dangerously-skip-permissions`, but those
  are two different things. Per Claude Code v2.1.195 the permission modes are
  `default` / `acceptEdits` / `plan` / **`auto`** / `dontAsk` / `bypassPermissions`,
  and `--dangerously-skip-permissions` == `--permission-mode bypassPermissions`.
  So now: **`automode` → `--permission-mode auto`** (claude's "auto mode on":
  hands-off edits + commands with claude's guardrails) and a separate
  **`skip` → `--dangerously-skip-permissions`** (full bypass, the nuclear option,
  still confirmed at launch). Rank order is `plan < accept < automode < skip`;
  `--skip-permissions` is now the alias for `--trust skip`. New `TrustMode::Auto`.

## [0.18.0] - 2026-08-31

### Added
- **Session trust policy + per-teammate modes.** `--trust` now takes a policy
  argument — **`--trust plan|accept|automode`** — that sets the mode spawned agents
  run in *and* the ceiling they're capped at. Bare `--trust` = `accept` (today's
  behavior); `--skip-permissions` is an alias for `--trust automode`; new **`plan`**
  = claude's read-only plan mode (`--permission-mode plan`).
- **`ctl spawn --mode plan|accept|automode`** picks a teammate's mode instead of
  inheriting the policy. Governance: **the operator (root pane) may set any mode**
  (elevating a teammate is the human directing the session); **a spawned worker is
  capped at the policy** — it may match or de-escalate but never elevate itself.
  Anything capped or stripped is reported in the spawn reply's `note`, never
  silently. This resolves the tension from 0.17.0's flat "strip everything": the
  human can now say "spin these up in automode / plan" and have it take effect,
  while a rogue sub-agent still can't escalate on its own. New `TrustMode::Plan`,
  `TrustMode::rank`, `TrustMode::from_policy_keyword` / `policy_label`.

## [0.17.1] - 2026-08-31

### Fixed
- **`--here` grid: no thin stub row for non-rectangular counts.** 0.17.0 filled
  rows to `ceil(√n)`, leaving the remainder as a short last row (13 → 4/4/4/**1**,
  a ~1-tall sliver). The grid now uses `rows = floor(√n)` and spreads panes
  **evenly** across those rows (sizes differ by at most one), so every count tiles
  as a real grid with comparable row heights: 13 → three rows of 5/4/4, 3 → a
  single 1×3 row, 7 → 4/3. Perfect counts are unchanged (12 → 3×4, 9 → 3×3).

## [0.17.0] - 2026-08-31

### Fixed
- **`ctl spawn --here` now re-tiles into a balanced grid.** Each `--here` worker
  used to split the caller pane side-by-side, so N of them stacked into a
  degenerate `1×N` strip (12 tiles → twelve unusably-thin columns). The window is
  now re-gridded over all its panes on every `--here` spawn into a near-square
  layout (`cols = ceil(√n)`), so 2→1×2, 4→2×2, 6→2×3, 12→3×4, … stay balanced.
  Existing panes keep their ids; focus lands on the fresh worker. New
  `layout::Tree::grid_from_ids`.

### Security
- **atrium governs agent permissions — a spawned agent can no longer escalate its
  teammates.** A hosted agent could append `--dangerously-skip-permissions` (or
  `--permission-mode` / `--allowedTools "Bash(*)"`) to its `ctl spawn -- claude …`
  and hand teammates full bypass even when the human launched in safe `--trust`
  mode. `ctl spawn` now strips those atrium-governed permission flags from
  agent-supplied argv and reports what it removed in the spawn reply's `note`
  (visible, never silent); atrium's launch trust mode is the single source of
  truth. The injected delegation directive also now tells agents to spawn plain
  `claude` with no permission flags. New `ctl::sanitize_spawn_argv`.

## [0.16.3] - 2026-08-31

### Fixed
- **Startup splash: no more white-bar flash, no spinner pause.** Two initial-load
  glitches, same root cause — the splash was on a *separate* write path from the
  status bar. (1) The splash `2J`-cleared the whole screen ~8×/sec on its own
  atomic frame, wiping the bar a beat before the bar's separate frame repainted
  it, which read as the white bar flashing. The splash is now composited **into
  the tick's single synchronized frame** with the bar, so the whole screen
  repaints atomically and the bar never disappears. (2) At ~1 s in, the agent pane
  is still unbound, so agsess discovery (a full `read_dir` over the projects root)
  fired and blocked the loop for the better part of a second, freezing the
  spinner. Discovery is now **deferred while the sole pane is on the splash** —
  nothing is bound yet, so there is nothing to show — and resumes the moment the
  agent paints.

## [0.16.2] - 2026-08-31

### Fixed
- **Startup splash: hide the cursor.** The cursor blinked next to the spinner and
  flashed at handoff. The splash now hides the cursor (`?25l`) while it is up and
  restores it (`?25h`) when the agent takes over — clean spinner, no stray cursor.

## [0.16.1] - 2026-08-31

### Fixed
- **Startup splash never actually showed.** 0.16.0 marked a pane "painted" on its
  first byte, but an agent emits terminal-setup bytes within milliseconds (before
  any visible content), so the splash was wiped instantly. "Painted" now means the
  emulator has *visible* content; while still blank, the agent's pre-frame bytes
  are suppressed so they don't scribble under the splash, and on the agent's first
  frame the splash is wiped and the screen is painted straight from the emulator.
  So the `a m u x` splash + spinner now stays up for the whole boot.

## [0.16.0] - 2026-08-31

### Added
- **Animated startup splash for the initial (passthrough) load.** A single/zoomed
  pane that has not painted yet now shows a centered `a m u x` wordmark + spinner
  instead of a ~3-second blank screen while the agent boots — so the initial load
  reads as *loading*, not broken. It wipes itself the instant the agent produces
  output. (Complements the tiled per-pane loading spinner from 0.15.0.)
- **`ATRIUM_SPAWN_LOG=<file>`** — opt-in diagnostic: appends the exact command atrium
  launches for each pane (post trust-flags, post shim), so "why isn't this pane
  in the mode I expected" is answered by data. Confirmed with it that `--trust`'s
  `acceptEdits` + allowlist reach ctl-spawned teammates identically to the
  initial pane.

## [0.15.0] - 2026-08-31

### Added
- **Per-pane loading animation.** A tiled pane whose agent has not painted
  anything yet (a freshly-spawned teammate still booting) now shows an animated
  `⣾ starting <title>…` spinner centered in its box, instead of a dead blank
  rect — so an initializing pane reads as *loading*, not *broken*. The spinner
  advances ~8 fps while blank and stops driving repaints the moment the pane
  paints; the blank-check short-circuits, so a painted pane costs nothing.
  (Tiled mode only; a single passthrough pane shows claude's own startup.)

## [0.14.3] - 2026-08-31

### Fixed
- **Shudder during heavy data bursts.** The active window's panes were drained
  with an 8-read cap per tick (~64 KiB), so a big burst — a large `ctl send`, a
  wall of tool output — was composited half-drained; if it straddled a `?2026`
  block, the outer terminal stalled (the shudder). Active panes now drain fully
  before compositing (they already break the instant there is no more data, so
  the higher cap only bites on a genuine flood and never adds idle latency),
  matching what background panes already did.

## [0.14.2] - 2026-08-31

### Added
- **Teammate placement guidance.** The injected ctl directive and the
  `atrium-coordinate` skill now tell the agent about `--here` (tile the teammate
  beside you as a pane, for a one-view org chart) vs `--window` (a separate
  window/tab, the default — better for many teammates), and to follow the
  human's stated layout preference. Both were always available on `ctl spawn`;
  now the agent knows to use them, so you can just say "tile them" or "give each
  its own window". Also pulls vterm 0.3.0 (ECH + SU/SD scroll fidelity).

## [0.14.1] - 2026-08-31

### Fixed
- **Agent panes died on launch under `--allow-ctl` on Windows.** The ctl
  directive added in 0.14.0 contained shell-special characters (`"`, `<`, `>`,
  backticks) that broke the `cmd /C claude.cmd …` shim's argument quoting, so
  `atrium --allow-ctl --trust claude` opened and quit immediately (the pane's
  claude got a garbled command line and exited, taking atrium with it). The
  directive is now plain prose with no shell-special characters, so it survives
  the shim intact. (A loud comment on the constant guards against reintroducing
  a special character.)

## [0.14.0] - 2026-08-31

### Fixed
- **Buttery tiled rendering — synchronized output on emit.** atrium now wraps each
  composited frame it writes to the real terminal in DEC mode 2026
  (`?2026h … ?2026l`) and coalesces the tiled composite + the bar into a single
  write per tick, so the outer terminal paints each frame atomically instead of
  showing it half-drawn. This is the emit side of the same mode `vterm` already
  honors on input; it removes the tiled "shutter" when several agent panes
  animate at once. Terminals without mode 2026 ignore the markers (degrades
  cleanly), and an idle tick (empty frame) emits nothing.

### Added
- **Reliable ctl delegation — atrium teaches its agents about `ctl`.** When the
  control channel is live (`--allow-ctl`), atrium appends a short directive to
  every agent pane it launches (via `--append-system-prompt`): delegate through
  `atrium ctl spawn`/`send`/`status`/`kill` (visible panes), **not** the agent's
  own invisible Task/background-agents tool. This is always in the agent's
  context, so reliable coordination no longer depends on a skill happening to
  auto-surface. The `atrium-coordinate` / `atrium-delegate` skills are hardened with
  the same "use `atrium ctl`, never background agents" rule.

## [0.13.0] - 2026-08-31

### Changed
- **`--trust` is now safe by default.** It previously meant full bypass
  (`--dangerously-skip-permissions`); it now launches agents in claude's
  **auto-accept-edits** mode plus an **allowlist of safe dev commands**, so the
  edit/build/test loop runs hands-off while anything outside the allowlist
  (`curl`, `git push`, `rm` outside the working dir, critical paths) still
  surfaces as a **visible approval prompt** in its pane. The built-in allowlist
  covers `python`/`pytest`, `cargo test`/`build`/`check`/`clippy`/`fmt`,
  `go test`/`build`/`vet`, `node`, `npm test`; extend it with
  `ATRIUM_TRUST_ALLOW="cmd one,cmd two"` (each prefix → a `Bash(P *)` matcher).

### Added
- **`--skip-permissions`** — the previous full-bypass behavior
  (`--dangerously-skip-permissions`, every command runs ungated), now behind an
  explicit plain-English risk warning + a **launch confirmation**. Mutually
  exclusive with `--trust`. Full bypass is a conscious, confirmed choice, not the
  default trusted mode.
- `ATRIUM_TRUST_ALLOW` — configure the `--trust` safe-command allowlist.

Both trusted modes still pre-accept claude's per-directory folder-trust dialog
(unchanged from 0.12.0). Verified: `dev.py check` green (145 lib incl. new
flag-parsing + allowlist tests, 54 integ), clippy clean.

## [0.12.0] - 2026-08-30

### Fixed
- **`--trust` is now actually hands-off.** It appended claude's
  `--dangerously-skip-permissions` (no per-action prompts) but claude still
  blocked on its separate *"Do you trust the files in this folder?"* dialog —
  a per-directory gate stored in `~/.claude.json`, which that flag does **not**
  cover. `--trust` now also pre-accepts folder trust for each agent pane's
  working directory, so a fleet launched in a fresh folder no longer stops for a
  human to click through the dialog.

### Added
- **`atrium::trust`** — pre-accepts claude's folder-trust dialog by setting
  `projects["<dir>"].hasTrustDialogAccepted = true` in `~/.claude.json` (the same
  state claude writes when you accept). Only under `--trust`, only the trust bit,
  only for the pane's own directory; an atomic temp-then-rename write that
  preserves the rest of the file byte-for-byte, and **leaves a config it can't
  parse untouched** (never clobbers what it didn't understand). Honors
  `CLAUDE_CONFIG_DIR`. This is the one place atrium writes another tool's config —
  deliberate and opt-in; see the `--trust` note in the README.

## [0.11.0] - 2026-08-30

### Added
- **ctl C3 — `kill`, credential delegation, and an audit log.** The control
  plane gains the last milestone (design §5), so a hosted agent hierarchy is
  fully steerable *and* governed:
  - **`atrium ctl kill <target>`** tears down a worker **and its whole subtree**
    (a lead's `kill` reaps its ICs too). Subtree-scoped like `send`/`status`: a
    worker may only kill inside its own subtree; the operator kills anything.
    The reply lists the torn-down pane ids. Teardown reuses the interactive-kill
    reap path (collapse split tree, drop panes, remove any emptied window).
  - **`atrium ctl spawn --identity X`** delegates a credential identity to the
    worker — **scoped**: a worker may only pass down an identity it itself holds
    (its own, or the session/fleet default atrium launched with), so an IC can't
    mint `wif:prod` its lead was never granted. The operator (human root) is the
    trust root and may delegate any vault identity. Only the identity *name* is
    ever handled here; resolved secrets are re-resolved per spawn and never
    stored or logged (unchanged from identity path B).
  - **Audit log** — every ctl request is recorded (caller, action, a secret-free
    detail, outcome) to an in-memory ring, readable live via **`atrium ctl audit
    [N]`** (subtree-scoped: a worker sees only its own subtree's entries).
    Opt-in on-disk JSONL mirror via `ATRIUM_CTL_AUDIT=<file>`. `send` logs the
    text *length*, never the body; identity *names* only, never secrets.

### Fixed
- **Synchronized-output fidelity (via vterm 0.2.0).** Tiled panes hosting Claude
  Code no longer show stray leftover / overlapping text: vterm now honors DEC
  private mode 2026 (`?2026h`/`?2026l`), double-buffering across a synchronized
  update, so atrium's compositor never samples a pane mid-redraw. No atrium code
  change — the compositor already reads `term.screen()` each tick; this bumps
  the vterm git dependency to the fix.

## [0.10.0] - 2026-08-30

### Added
- **`--trust` — hands-off agent fleets.** `atrium --trust …` launches every agent
  pane atrium spawns (the initial one, splits, grid tiles, and **ctl-spawned
  workers**) with claude's `--dangerously-skip-permissions`, so a spawned worker
  comes up **trusted and in auto mode** — no workspace-trust dialog, no
  per-action prompts. This is what makes an agent-driven hierarchy (a lead
  `ctl spawn`-ing and tasking workers) run without a human clicking through a
  trust prompt for every new agent. Opt-in: with it on, agents run tools
  unsupervised. Only agent panes get the flag; a shell pane never does.

## [0.9.0] - 2026-08-30

### Added
- **Mouse mode — `Ctrl+A m` — click a pane to focus it.** Off by default (so the
  terminal's native drag-to-select / copy keeps working); toggle it on and a
  left-click focuses the tiled pane under the cursor. The bar hint shows `m:mouse`
  and a note reports the mode when toggled. While on, hold **Shift** and drag to
  select text (the terminal's override). The scanner parses SGR mouse reports
  (`ESC [ < Cb ; Cx ; Cy M`) only while mouse mode is on — a lone ESC keypress is
  never intercepted or delayed for a TUI in the pane when it's off, and non-mouse
  escapes (arrow keys) always pass through to the pane. Wheel and drag events are
  ignored (only a plain left click focuses). Built on `rawterm::Terminal::set_mouse`.

## [0.8.2] - 2026-08-30

### Fixed
- **You can select and copy text again.** atrium (via `rawterm`) was capturing the
  mouse and clearing the console's quick-edit mode, which disabled native
  drag-to-select — so copying out of a pane didn't work. atrium now leaves the
  mouse alone by default (picks up `rawterm` 0.2.1), so text selection/copy works
  in every mode. (Click-to-focus a pane will return as an explicit, opt-in mouse
  mode.)

## [0.8.1] - 2026-08-30

### Fixed
- **A `ctl`-spawned worker now paints full-size immediately.** A `ctl spawn`
  (new window) and `ctl spawn --here` (split) sized the worker's pty to a rough
  spawn estimate but never resized the window to its true rects, so the agent
  rendered short — content bunched at the top with a blank area below — until a
  manual terminal resize forced a recompute. Both paths now call `resize_window`
  right after spawning (as the interactive split handlers already did), so the
  worker fills its pane at once.

## [0.8.0] - 2026-08-30

### Added
- **`ctl` control plane (C2): task and observe the hierarchy.** Building on C1's
  channel + `spawn`/`list`:
  - `atrium ctl send <target> <text>` — deliver a task to a worker as a submitted
    prompt. **Queue-until-idle** (agsess-gated): if the target is mid-turn the
    text waits and is delivered (text, then Enter) once it goes idle, so a send
    never lands in the middle of a turn. `<target>` is a pane id or role label.
  - `atrium ctl status [<target>]` — a target's live `agsess` status, or (no
    target) the caller's subtree roll-up.
  - `atrium ctl spawn --here` — tile the worker *beside* the pane that spawned it
    (same window), so a lead and its ICs sit in one view; default `spawn` still
    opens a new window.
- **Subtree-scoped control (Decision 3).** `send`/`status` on a specific target
  are scoped to the caller's own subtree; a **root/operator** pane controls
  everything. A worker cannot steer a sibling's team — refused with a clear JSON
  error. (Pure `in_subtree` guard, unit-tested.)

## [0.7.0] - 2026-08-30

### Added
- **`ctl` control plane (C1) — opt-in.** atrium can now host a *controllable*
  hierarchy of agents. Launch with `atrium --allow-ctl [--max-depth <N>] …` and
  atrium binds a per-process control channel (a Windows **named pipe** / unix
  **socket**, zero third-party deps), injecting its address (`ATRIUM_CTL`) and each
  pane's id (`ATRIUM_PANE`) into every pane it spawns. From inside a pane:
  - `atrium ctl spawn [--role R] -- <cmd>` opens a **visible** new worker pane
    (returns its agent id + session id as JSON);
  - `atrium ctl list` returns the spawn tree (id, parent, role, depth, live
    `agsess` status) as JSON.
  The channel is drained non-blocking from the run loop (no thread). **Off by
  default:** without `--allow-ctl` there is no pipe, `atrium ctl` refuses, and
  behavior is identical to before.
- **Spawn-tree safety guards.** `ctl spawn` accepts only commands on the agent
  allowlist (`{claude}`, extensible per-session via `ATRIUM_CTL_ALLOW`), and a
  `--max-depth` ceiling (default 6, `0` = unlimited) bounds *recursion* — never
  fleet width — as a fork-bomb circuit-breaker. Every worker is a normal pane:
  visible in the bar, killable, in the org chart.

_Not yet: `ctl send` / `status` / `kill`, identity delegation, `--here` splits
(they arrive in C2–C3)._

## [0.6.1] - 2026-08-29

### Fixed
- **Non-power-of-2 grids now tile evenly.** The layout engine split every node
  50/50 by space, but an N-wide row is a left-leaning binary tree
  (`split(a, split(b, c))`), so a 3-column line came out **50% / 25% / 25%**
  (`-n 6`, `8`, `12` were all lopsided; only powers of two happened to halve
  evenly). Each split now divides its span **proportionally to the leaf count**
  of its two children, so `split(a, split(b, c))` gives `a` one-third and its
  two-leaf sibling two-thirds → even thirds. Concretely, an 80-column 3-wide row
  was `40 / 20 / 20` and is now `26 / 27 / 27`. A plain two-pane split is 1 leaf
  vs 1 leaf, so it stays 50/50 — manual splits are unchanged.
- **Tiled view no longer garbles on terminal resize.** On a size change the run
  loop now clears the screen (`\x1b[2J\x1b[H`, matching the window-switch and
  passthrough-repaint paths) before recomputing the grid and resizing each pane's
  emulator and pty to its new inner rect, then forces a full recompose. Without
  the clear, cells from the previous (larger) frame lingered outside the new,
  smaller master. Passthrough (single-pane / zoomed) resize is unchanged.

## [0.6.0] - 2026-08-29

### Added
- **Saved rosters — `atrium fleet up <name>`.** Bring up a whole squad of agents
  already in-role — identity, working directory, context dirs, and instructions —
  from one command. A fleet is defined in a project-local **`atrium.fleet.json`**
  (checked into the repo so a team shares it), with a user-global fallback
  (`%APPDATA%\atrium\fleet.json` on Windows / `~/.config/atrium/fleet.json`
  elsewhere). `atrium fleet up review-crew` reads the file (read-only), builds one
  tiled window with a pane per agent — laid out by the fleet's `"grid"` or an
  auto balanced grid — and spawns each agent's `cmd` in its `cwd` (so its
  `CLAUDE.md` auto-loads), under its identity (per-agent, else a fleet default,
  resolved via `akey` and injected per-pane), with `--add-dir` (`add_dirs`),
  `--append-system-prompt` (`prompt`), `--model`, and `--effort` when set, plus
  the usual `--session-id` so status binding works per pane. Each pane wears its
  identity `·<name>` tag exactly as `--identity` panes do — the **name** only,
  never a secret. `atrium fleet ls` lists the fleet names. Any error before
  spawning — no file (the message names both locations), malformed JSON, unknown
  fleet, a fleet with zero agents, a grid that does not fit the agent count, or a
  `cwd` that does not exist — is reported and **nothing is spawned** (never a
  partial fleet). Unknown JSON fields are ignored, so the schema can grow without
  breaking older files. Reuses the existing per-pane spawn machinery (identity /
  `--session-id` / effective-command / cwd), so atrium adds no secret handling.
  Depends on the `json` crate (org, zero-dep) and pty 0.3.0's `spawn_full` (cwd).

## [0.5.0] - 2026-08-29

### Added
- **Mass-spawn — open N agent panes at once (`-n <N>` / `--grid <R>x<C>`).** One
  command now opens a whole balanced grid of agent tiles in a single window
  instead of N interactive splits: `atrium -n 4 claude` gives a 2×2 square,
  `atrium -n 6 claude` a 2×3, `atrium -n 8 claude` a 2×4. `-n <N>` takes a positive
  **multiple of 2** (an odd or zero N is a clear startup error:
  `-n must be a positive multiple of 2`); `--grid <R>x<C>` sets the shape
  explicitly (`--grid 2x3`, product ≥ 2). The flags are atrium's own, stripped off
  the front after `--identity`, before the hosted command — a later `-n` that
  belongs to the hosted program is never eaten. Every tile runs the same command,
  **each its own session** (its own `--session-id` via the existing bind path),
  all under the same `--identity` if one was given. The grid is built with
  `layout::Tree::grid`, so focus (`hjkl`/arrows), zoom, kill-retile, and all the
  agent/identity chrome behave exactly as for a hand-split grid.

### Fixed
- **Identity `·<name>` tag now reads as colored *text*, not a filled chip.** The
  status bar is reverse-video, so setting a foreground color on the still-reversed
  tag cell swapped to a filled background block (an accidental color chip). The
  tag now drops `reverse` so its identity color lands on the *text* — the same SGR
  the tiled border already uses — on the bar's normal background, then restores the
  base reverse-video style so nothing bleeds. The `·<name>` **text is always
  present** (color is a redundant a11y channel).

## [0.4.1] - 2026-08-29

### Fixed
- **Terminal restored cleanly on exit (atrium owns the alt screen).** A hosted app
  that toggles the **alternate screen buffer** (`ESC[?1049h/l`, or the legacy
  `?1047`/`?47`) in passthrough was fighting atrium's own alt screen, so on quit the
  agent's last frame (e.g. Claude's "custom API key detected" prompt) stayed on
  screen instead of the user's pre-atrium shell. atrium now **owns** the alt screen
  tmux-style: the passthrough filter strips a pane's alt-screen enter/leave
  (alongside the win32-input-mode toggles it already stripped), so panes render
  into atrium's buffer and never touch the real terminal's. `cleanup_screen` is now
  a full sanitize — reset SGR, disable mouse reporting and bracketed paste, show
  the cursor, reset the scroll region, then leave the alt screen — run on every
  exit path so a hosted app that left modes on can't corrupt the terminal.
- **Identity `·<name>` tag is now colored in the status bar.** The per-identity
  palette color (the same one the tiled border uses) was only applied on the
  tiled border, so a single-pane (passthrough) user never saw it. The bar now
  colors just the `·<name>` tag segment and restores its reverse-video style
  afterward so the color doesn't bleed into the rest of the line. The `·<name>`
  **text is always present** (color is a redundant a11y channel).

## [0.4.0] - 2026-08-29

### Added
- **Per-pane agent identity — `--identity <name>` (short `-I <name>`).** atrium
  now launches an agent pane under a chosen credential identity: it resolves the
  target's environment via [`akey`](https://github.com/nativelite/akey)
  (`akey::resolve` — a key name → `ANTHROPIC_API_KEY`; `wif:<name>` → the five
  federation vars) and injects it into that one child via the new
  `pty::Pty::spawn_with_env`. This is path B of the atrium ⨯ akey design (native
  flag, not the wrapper). Usage: `atrium --identity work claude`.
- **Inherit-on-split.** The identity applies to the initial agent pane and is
  inherited by every split / new pane. It is re-resolved on **each** spawn; only
  the identity **name** is stored on the pane — never the resolved secret.
- **Identity tag in the chrome (name only).** A `·<name>` tag renders after the
  `index:title` in a pane's top border (e.g. `2:claude ·work`, `2:claude
  ·wif:prod`) and next to the window's entry in the status bar. A `wif:` identity
  reads apart from a static key at a glance. The tag carries a deterministic
  per-identity color from a small, tunable palette (blue/magenta) chosen to avoid
  the status hues; the `·<name>` **text is always rendered** (never color-only).
- **Visible resolve failure.** If `akey::resolve` errors (no such target, vault
  locked) the reason is surfaced in the pane bar and the agent spawns *without*
  the credential — never silently, never unauthenticated-without-saying-so.

atrium renders identity **names** only: no key, no token, ever. The resolved env
lives only for the spawn call and is never logged, printed, or persisted (the
`ATRIUM_DEBUG` traces never include it). New dependency: the org crate `akey`;
`pty` bumped to 0.2.0 for `spawn_with_env`. Third-party dependencies remain zero.

## [0.3.0] - 2026-08-29

### Added
- **Agent-aware pane borders.** When atrium launches an agent pane (`claude`) it
  mints a fresh session id and passes `claude --session-id <uuid>` (unless the
  user already supplied `--session-id`/`--resume`/`--continue`), so the pane's
  transcript path is known exactly. The [`agsess`](https://github.com/nativelite/agsess)
  crate derives that session's attention `Status` from the transcript files
  (read-only, status only), and the binder maps pane → status by id.
- Attention chrome on **unfocused** bound agent panes: bright-yellow border +
  `?` title badge when the agent is **waiting on your approval**; grey when
  waiting for a prompt / idle; default with a `~` badge while working. The
  focused pane is never escalated; a dead child (red) and focus (cyan) still
  outrank an agent mark.
- Status bar: a `?` marker on any window whose bound agent is waiting, plus a
  `| N waiting` fleet note so a blocked agent in a backgrounded window surfaces
  off-screen. Border and bar render **status only** — never any transcript text.
- Tiered agent-state poll on the loop's existing `Instant`-throttle (no
  threads): bound transcripts tail ~1 s, discovery ~5 s (accelerated to ~1 s
  while any agent pane is still unbound). The first refresh uses
  `agsess::World::refresh_since(process_start_ms)` so the cold history scan can't
  freeze keystrokes at startup.

Agents launched *inside* a shell pane (`$ claude`) are not bound — a documented
v1 limitation. New dependency: the org crate `agsess`. Third-party dependencies
remain zero. M5 of the atrium 0.3 agent-aware feature.

## [0.2.1] - 2026-08-28

### Added
- **Boxed pane borders + liveness color.** Every tiled pane is drawn as a full
  four-sided box with its `index:title` embedded in the top edge, and the border
  is tinted by the pane's liveness: focused = bold bright cyan, exited = red,
  idle = grey, background-active = default. Checked in strict priority order.

## [0.2.0] - 2026-08-28

### Added
- **Tiled splits.** `Ctrl+A "` (stacked) and `Ctrl+A %` (side-by-side) split the
  focused pane; `h`/`j`/`k`/`l` or the arrow keys move focus between tiles;
  `Ctrl+A z` zooms the focused pane to full-screen passthrough and back. A window
  with one pane (or a zoomed pane) stays in the 0.1 passthrough path; a window
  with two or more visible panes renders tiled — each pane driving a `vterm`
  emulator, all composited into one master screen written by diff. Windows
  (`Ctrl+A c`, `1`-`9`, `n`/`p`) and splits coexist.

## [0.1.0] - 2026-08-28

### Added
- Multi-pane terminal hosting arbitrary CLIs on real PTYs (`pty` crate):
  full-screen active pane with byte-level passthrough in both directions
  (`rawterm::read_bytes`), tmux-window-style switching, and a reserved
  status bar (scroll-region pinned, reverse video via `ansi`) with
  active/activity/idle/exited markers.
- `Ctrl+A` prefix keys: `c` new pane, `1`-`9` switch, `n`/`p` cycle, `x`
  kill, `q` quit, doubled prefix for a literal `Ctrl+A`. Panes close on
  child exit; atrium exits with the last pane.
- Pane-switch repaint via ConPTY's resize-repaint contract (resize nudge);
  resize propagation to all panes; per-pane background-activity flagging.
- Host-level mode-negotiation filtering: a pane's `ESC[?9001h/l`
  (win32-input-mode) request terminates at atrium instead of tunneling to
  the outer terminal and silently re-encoding atrium's own stdin — the bug
  the first e2e run shipped, kept fixed by a split-safe filter test.
- Diagnostics: `--stdin-probe` (hex of delivered input) and `ATRIUM_DEBUG`
  stage markers.
- 14 tests: pure scanner/bar/filter units plus end-to-end suites running
  atrium itself inside a `pty` with real keystrokes (passthrough +
  auto-exit, interactive round-trip + bar + quit, literal prefix).

The nativelite **agent terminal** suite flagship (see
`roadmap/agent-terminal-suite.md` in `nativelite/ops`).

[Unreleased]: https://github.com/nativelite/atrium/compare/v0.40.4...HEAD
[0.40.4]: https://github.com/nativelite/atrium/compare/v0.40.3...v0.40.4
[0.40.3]: https://github.com/nativelite/atrium/compare/v0.40.2...v0.40.3
[0.40.2]: https://github.com/nativelite/atrium/compare/v0.40.1...v0.40.2
[0.40.1]: https://github.com/nativelite/atrium/compare/v0.40.0...v0.40.1
[0.40.0]: https://github.com/nativelite/atrium/compare/v0.39.0...v0.40.0
[0.39.0]: https://github.com/nativelite/atrium/compare/v0.38.0...v0.39.0
[0.38.0]: https://github.com/nativelite/atrium/compare/v0.37.2...v0.38.0
[0.37.2]: https://github.com/nativelite/atrium/compare/v0.37.1...v0.37.2
[0.37.1]: https://github.com/nativelite/atrium/compare/v0.37.0...v0.37.1
[0.37.0]: https://github.com/nativelite/atrium/compare/v0.36.1...v0.37.0
[0.36.1]: https://github.com/nativelite/atrium/compare/v0.36.0...v0.36.1
[0.36.0]: https://github.com/nativelite/atrium/compare/v0.35.1...v0.36.0
[0.35.1]: https://github.com/nativelite/atrium/compare/v0.35.0...v0.35.1
[0.35.0]: https://github.com/nativelite/atrium/compare/v0.34.0...v0.35.0
[0.34.0]: https://github.com/nativelite/atrium/compare/v0.33.0...v0.34.0
[0.33.0]: https://github.com/nativelite/atrium/compare/v0.32.0...v0.33.0
[0.32.0]: https://github.com/nativelite/atrium/compare/v0.31.0...v0.32.0
[0.31.0]: https://github.com/nativelite/atrium/compare/v0.30.3...v0.31.0
[0.3.0]: https://github.com/nativelite/atrium/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/nativelite/atrium/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/nativelite/atrium/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/nativelite/atrium/releases/tag/v0.1.0
