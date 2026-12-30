# The control plane (ctl)

A [fleet](fleets.md) is a *saved* org chart; **`ctl`** builds one **live**, and lets an agent (or you) *drive* it. With `--allow-ctl`, a pane can **spawn**, **send** to, **observe**, and **kill** other agent panes, turning atrium from a viewer of agents into a **runtime** for them.

## What ctl is

The point of doing this inside atrium is legibility. Every agent ctl creates is a visible, killable pane with a status border, listed in the org chart. Because the whole hierarchy is on screen and controllable, atrium coordination stays legible in a way opaque subagents are not.

The shape it is built for is one human, a couple of coordinators, and a wide bench of workers:

```
  you (a shell/agent pane)
   └─ hand an initiative to →
      lead_a, lead_b          (coordinators)
        └─ each splits it across →
           dev_1, dev_2, …    (workers, each its own pane)
```

Trust posture (how hands-off spawned agents run, and the ceiling they are capped at) is set with `--trust` and is covered separately; see [trust and security](trust-and-security.md).

## Turning it on

The control plane is **opt-in and off by default**. Without `--allow-ctl` the channel is not bound and `atrium ctl` refuses; a session that did not ask for it is unchanged.

```bash
atrium --allow-ctl claude                 # bind the control channel
atrium --allow-ctl --trust claude         # …and launch every agent trusted + hands-off
atrium --allow-ctl --max-depth 3 claude   # cap spawn recursion (default 6; 0 = unlimited)
```

`--max-depth <N>` bounds spawn recursion so a self-spawning agent cannot fork-bomb the machine. The default is `6`; `0` removes the cap. Width is never capped, only recursion depth.

When ctl is on, atrium opens a **per-instance control channel** (a **named pipe** on Windows, a **unix socket** elsewhere; zero-dep, non-blocking-drained in the run loop) and injects two env vars into **every** pane it spawns:

- **`ATRIUM_CTL`**: the channel endpoint. `atrium ctl` connects here.
- **`ATRIUM_PANE`**: the caller pane's agent id, so the server attributes each request to its place in the spawn tree.

Any process in a pane (a shell command, or an agent via a tool or hook) issues control by running **`atrium ctl <cmd>`**, which speaks one JSON request per line and prints the one-line JSON reply.

### A stable endpoint: `--ctl-socket`

By default the endpoint is named after atrium's process id (`\\.\pipe\atrium-ctl-<pid>` on Windows, `<tmp>/atrium-ctl-<pid>.sock` elsewhere), so two sessions never collide and a helper outside the session has to be told the address. To choose it instead:

```bash
atrium --allow-ctl --ctl-socket /run/user/1000/atrium.sock claude   # unix: an absolute socket path
atrium --allow-ctl --ctl-socket atrium-main claude                  # Windows: a pipe name (\\.\pipe\atrium-main)
ATRIUM_CTL_SOCKET=/run/user/1000/atrium.sock atrium --allow-ctl up team
```

- **The flag wins over `ATRIUM_CTL_SOCKET`**, and either one only names the endpoint: the control plane is still switched on by `--allow-ctl` (or the fleet file). The flag is a session flag and goes before the command, among the others in any order; `atrium fleet up <name>` and `atrium recover` also take it anywhere among their own flags (`atrium fleet up team --ctl-socket /run/user/1000/atrium.sock`). Both `--ctl-socket <path>` and `--ctl-socket=<path>` work.
- **Panes receive the chosen address as `ATRIUM_CTL`**, exactly as they receive the default one.
- **A path with a live listener is refused.** If another session is serving on it, the launch ends with `atrium: ctl socket <path> could not be bound: a server is already listening on <path>` before the terminal is taken, and that session keeps its endpoint. (A resumed or recovered session reports the same failure in the bar and runs without ctl.)
- **A stale path is taken over.** On unix a socket file left by a session that was killed refuses a connect; atrium removes it and binds. A file at the path that is not a socket is never removed: the launch fails. A Windows pipe name cannot go stale.
- **What a path may be.** On unix an absolute path, short enough for a socket address (under 108 bytes on Linux, 104 on macOS). On Windows a named-pipe name, bare or with the `\\.\pipe\` prefix. A comma is refused on both, because Claude Code's teams are handed the address inside `TMUX=<address>,<pid>,0`.
- **The hardening is unchanged**: the socket is `0600` and every peer's uid is checked; the pipe admits the current user only. Choosing the path chooses where the endpoint is, not who may use it.

**The discovery file.** Every ctl session, with a chosen address or the default, writes `ctl/<pid>.endpoint` under the per-user state directory (`%LOCALAPPDATA%\atrium\sessions` on Windows, `$XDG_STATE_HOME/atrium/sessions` or `~/.local/state/atrium/sessions` elsewhere, or `ATRIUM_STATE_DIR`): one line, the session's address, owner-only. It is removed when atrium exits; a file whose endpoint no longer answers (the session was killed) is treated as stale and removed by the next reader. `atrium ctl` run outside a pane, with no `ATRIUM_CTL`, uses it when exactly one session is running, and says so when there are none or several. Outside a pane there is no `ATRIUM_TOKEN`, so that reaches the token-free reads only.

## The command surface

Targets are a pane **id** (its numeric agent id) or a **role** label (`dev_1`); an ambiguous role is a clear error.

| Command | Does | Reply |
| --- | --- | --- |
| `atrium ctl spawn [--role R] [--identity X] [--here [--beside <pane>] [--size N%\|N]\|--window] [--no-focus] [--mode <policy>] [--shared] [--fork-of <pane>] [-- <cmd…>]` | Open a visible worker running `<cmd>` (a new window, or `--here` tiled beside the caller; `--beside <pane>` tiles it next to that pane instead, an agent id in the caller's window; `--size 70%` gives the new pane that share of the anchor's width instead of an equal re-grid, `--size 20` that many columns, both kept through later spawns), tagged `R`, optionally under credential identity `X`. No `<cmd>` spawns the caller's own kind: codex from a codex pane, claude from a claude pane (and from anything else). `--mode <plan\|accept\|automode\|skip>` sets that worker's trust posture, capped at the session ceiling (see [trust](trust-and-security.md)). `--shared` and `--fork-of` are for [warm forks](#warm-forks-start-workers-from-one-that-has-read-the-code). | `{"ok":true,"pane":3,"role":"dev_1","session":"…"}` |
| `atrium ctl list` | The live org chart: every pane with parent, role, depth, and `agsess` status. | `{"ok":true,"tree":[{"id":0,"parent":null,"role":null,"title":"claude","depth":0,"status":"idle"},…]}` |
| `atrium ctl send <target> <text…>` | Deliver `<text>` to a pane's agent as a submitted prompt. **Queued until the target is idle** (agsess-gated), so it never lands mid-turn. On macOS and Linux it is typed as a paste (`ESC[200~ … ESC[201~`, then Enter) into a codex or claude pane and into any pane whose app turned bracketed paste on, so a multi-line text lands whole; into any other agent's pane there, and into every agent's pane on Windows, it is typed as one line with ` ↵ ` for each line break; a pane with no status yet is typed into only once its screen shows its agent's prompt hint (`? for shortcuts`) and is still. What arrives starts with atrium's attribution header, `[atrium: from pane <id> (<role>)] `, then the text: see [what a pane's request is held to](#what-a-panes-request-is-held-to). | `{"ok":true,"target":3,"queued":true}` |
| `atrium ctl command <target> /<name>` | Run one slash command in an agent's pane: `/<name>` is typed as its own prompt line, with no header, and submitted, once the pane is at its prompt. Only a name the human listed under `commands` (user config or fleet; empty by default), and no arguments. Subtree-scoped like `send`. | `{"ok":true,"target":3,"queued":false}` |
| `atrium ctl status [<target>]` | One target's status, or (no target) a roll-up of the caller's subtree. Backed by `agsess`: `working` / `waiting-approval` / `waiting-prompt` / `idle` (or `null` if unbound); a pane's mod reports it for certain (`errored`, `ended` too) and adds its caption as `doing` while fresh. | `{"ok":true,"pane":3,"status":"working","idle_ms":0,"doing":"running cargo test"}` |
| `atrium ctl kill <target>` | Terminate a worker **and its whole subtree** (a lead's kill reaps its ICs). The dead panes' windows re-tile or close on the next tick. | `{"ok":true,"killed":[3,4,5]}` |
| `atrium ctl respawn <target> [--worktree <name>]` | Relaunch a pane's process **in place** as a new session: kill the old child and start its own command again (arguments and kickoff included; for claude, any `--resume`/`--continue`/`--session-id` is dropped so the conversation starts fresh), keeping the pane's role, parent, depth, mode, deny rules, and context store. With `--worktree <name>` the new process starts in that (idempotently created) git worktree; otherwise it restarts where it was. Its workers stay its workers and sends queued for it reach the new process. A pane may respawn itself — a lead uses this to clear its context. | `{"ok":true,"pane":3,"role":"dev_1","session":"…"}` |
| `atrium ctl audit [N]` | The control-request log (most recent `N`, or all), for reconstructing a run. | `{"ok":true,"audit":[{"seq":1,"caller":0,"action":"spawn","detail":"role=dev_1 argv=claude identity=-","ok":true,"note":"pane=1"},…]}` |
| `atrium ctl board set <key> <field=value…>` | Merge fields into the shared board (create if absent); an empty value clears a field. | `{"ok":true,"key":"auth","entry":{"by":"dev_1","ms":…,"fields":{"status":"DONE","owner":"Max"}}}` |
| `atrium ctl board get <key>` / `list` / `del <key>` | Read one entry, roll up the whole board, or remove an entry. | `{"ok":true,"board":[{"key":"auth","by":"dev_1","fields":{"status":"DONE"}},…]}` |
| `atrium ctl board claim <key> [--ttl <secs>]` / `release <key>` | Atomically claim a key as a **lease** (owner is the caller, derived server-side; default TTL unless `--ttl`), or release it. A claim is granted only if the key is free or its lease expired; otherwise the reply names the current holder and how long its lease runs. | `{"ok":true,"key":"auth","granted":true,"holder":"dev_1","lease_ms":…,"entry":{…}}` |
| `atrium ctl bus pub <topic> [--decision] [--to <role\|id>[,…]] [--new] <field=value…>` | Publish a structured event to `topic`. Default urgency `fyi`; `--decision` marks an escalation that needs a human answer. `--to` addresses it to panes by role or id; addressed panes and the topic's subscribers are **woken** (below). `--new` opens a topic nobody has used, when the fleet declares no vocabulary. | `{"ok":true,"event":{"seq":7,"topic":"deploy","kind":"fyi","from":"dev_1","fields":{"msg":"merged"}}}` |
| `atrium ctl bus sub <topic…>` / `unsub [<topic…>]` | Subscribe (merged; `*` = firehose) or unsubscribe (empty ⇒ all) the caller. Subscribing opts you into wakes: an event on that topic is typed into your pane once you are idle. | `{"ok":true,"subscribed":["deploy","*"]}` |
| `atrium ctl bus feed [--since <seq>]` | Pull the caller's subscribed events with `seq > since` (no echo of your own); returns a `cursor` to resume from. | `{"ok":true,"feed":[{"seq":7,"topic":"deploy",…}],"cursor":7}` |
| `atrium ctl bus resolve <seq>` | Mark a `decision_needed` event answered (clears the bar/panel escalation). | `{"ok":true,"seq":7,"resolved":true}` |
| `atrium ctl bus resolutions [--since <ms>]` | Decisions answered at or after a cursor, with who answered: what a bridge reads to carry an answer back. The cursor is inclusive (two answers can share a millisecond); drop the seqs already seen at it. Token-free. | `{"ok":true,"resolutions":[{"seq":41,"resolved_at":1794932900000,"by":"lead"}],"cursor":1794932900000}` |
| `atrium ctl bus topics` | List the active topics with how many panes subscribe to each — discoverability before you `sub`. | `{"ok":true,"topics":[{"topic":"deploy","subs":2},…]}` |
| `atrium ctl ping [--timeout <ms>]` | Is the session answering? Exit `0` when its run loop replied, exit `1` with one line (no endpoint, connection refused, timeout) otherwise; never waits past the timeout (1000 ms by default, 30000 at most). Needs no token; made for a liveness probe (see [reading from a host](#reading-the-control-plane-from-a-host)). | `{"ok":true,"atrium":"0.47.0","uptime_ms":90500}` |
| `atrium ctl metrics` | The session's counters in the Prometheus text exposition format (`--json`: the raw reply): panes by state, wakes delivered, held inboxes, bus depth and last seq, open decisions, uptime. Counts only; needs no token. | `atrium_panes{state="working"} 2` … or `{"ok":true,"atrium":"0.47.0","uptime_ms":90500,"panes":{…},…}` |
| `atrium ctl hello mod=<v> [engine=<v>] [caps=<a,b,…>]` | A pane's mod announces itself; the broker answers with the capabilities it accepts. About the caller only. | `{"ok":true,"pane":3,"accepted":["status","answer",…]}` |
| `atrium ctl report [status=<s>] [reason=<r>] [context=<pct>] [cost=<usd> [since=<ms>]] [turns=<n>] [answer=<text>] [doing=<caption>] [touched=<path>]… [ask=<id> reply=<text>] [fail=<hook>:<n>,… [fail_class=<c>] [fail_at=<hook>] [fail_thrown=<n>] [fail_msg=<text>]]` | A pane's mod reports its own status, usage or last answer (a `cost` may carry `since`, when the engine's count of it began, from a mod whose `since` cap was accepted); its **caption** (`doing`, a few words on what it is doing now; empty clears it); the real paths it **touched** with an edit (one `touched=` per path); its **reply** to a queued question; or its own **failures** (`fail`: a count per hook, cumulative; `fail_class`: `api`, `timeout`, `ctl`, `shape` or `hook`; `fail_at`: the key the last one was counted under; `fail_thrown`: how many were errors of its own hooks, cumulative; `fail_msg`: its message, which the broker scrubs and cuts to 120 characters). About the caller only; a `target` is refused, a reply is accepted only for an ask put to that pane, and failures are taken only from a pane that has a mod. See [when the mod fails](#when-the-mod-fails). | `{"ok":true,"pane":3}` |
| `atrium ctl whoami` | What the caller is: pane, role, parent, depth, mode, worktree, cwd, deny rules, whether it may spawn, whether it is shared, its mod, the board item whose `owner`/`builder` names its role and that item's `files`, and the session's subagent policy. | `{"ok":true,"pane":3,"role":"builder",…,"item":"M1","files":[…],"subagents":"panes"}` |
| `atrium ctl inbox [--wait]` | The caller's queued `send`s and bus wakes, handed over and removed from the queue, for a pane whose mod declared `inbox`: it submits them through the engine's own prompt queue, and atrium types nothing into that pane. `--wait` holds the request open when nothing is queued and answers it the moment a delivery lands (or with no items after 60 s, so the mod simply asks again): the mod keeps one of these open instead of polling. About the caller only; an empty answer leaves no audit row, a held one that delivers is recorded like a poll that found something. | `{"ok":true,"items":[{"kind":"send","text":"…"},{"kind":"wake","text":"[atrium bus #…] …"}]}` |
| `atrium ctl answer <target>` | A pane's last reported answer and status, for the ancestor that spawned it (subtree-scoped like `send`; a pane that answered and exited stays readable by its parent). | `{"ok":true,"pane":4,"status":"waiting-prompt","seq":2,"answer":"…"}` |
| `atrium ctl wait <target> [--for answer\|idle\|exit] [--timeout <s>] [--after <seq>]` | Poll until the pane has an answer newer than `seq`, is at its prompt, or is gone. A client-side loop over `answer`/`status`; an empty poll leaves no audit row. | the last `answer`/`status` reply, or `{"ok":false,"err":"timeout after 300s …"}` |
| `atrium ctl ask <target> [--timeout <s>] <question…>` | Ask a pane a question **without interrupting it**: the question is queued, the pane's mod takes it with its inbox and answers from a fork of the pane's own context (one tool-less completion over its transcript, which never leaves the pane), and the reply comes back over `report`. Subtree-scoped like `send`; the target's mod must have declared `ask`. The client polls `asked` for the reply (default 120 s, at most 600). | `{"ok":true,"pane":3,"id":7,"reply":"Running the filter tests; nothing blocks me."}` or `{"ok":false,"err":"timeout after 120s …; read it later with atrium ctl asked 3 7"}` |
| `atrium ctl asked <target> <id>` | The reply to an earlier ask, once given (`null` while pending); readable by the asker's subtree for ten minutes, and by the parent after the pane exited. | `{"ok":true,"pane":3,"id":7,"reply":"…"}` |
| `atrium ctl screen <target>` | What a pane's screen shows now, as text, with its status and a name for it (`seen`). Subtree-scoped like `answer`; never without a credential. | `{"ok":true,"pane":3,"status":"waiting-approval","seen":"405ab9f95138283b","screen":"…Do you want to proceed?\n > 1. Yes…"}` (without `--json`: the screen, then `[pane 3: waiting-approval · seen 405ab9f95138283b]`) |
| `atrium ctl press <target> <key> --seen <name>` | One key into an agent's pane, to answer the prompt on it: `1` to `9`, `y`, `n`, `enter`, `esc`, `up`, `down`, `tab` or `space`. **An operator's only**, refused for every pane. See [Answering a prompt from outside](#answering-a-prompt-from-outside). | `{"ok":true,"pane":3,"pressed":"1"}` |
| `atrium ctl who <path>` | Which panes edited a file, from their mods' `touched` reports: the pane, its role, when it first and last touched the file, and whether it is still here. `path` is the real path, or one relative to a worktree (`src/x.rs` finds the file in every worktree), or a trailing part of either. Subtree-scoped like `status`: a token-matched caller sees the panes in its own tree, the operator all of them. | `{"ok":true,"path":"src/x.rs","panes":[{"pane":2,"role":"dev_1","key":"src/x.rs","path":"/w/a/src/x.rs","first_ms":…,"last_ms":…,"live":true}]}` |

### What a pane's request is held to

A pane's token says which pane is asking, and an agent in a pane is held to the session's launch trust. These rules keep a ctl request from being a way around that. Each refusal names its reason and the way on.

**`spawn` names a bare command, and runs the file it names on `PATH`.** The command after `--` is 1 to 64 of `A-Z a-z 0-9 _ -`, not starting with `-`: no `/`, `\` or `:`, so no path of any kind, and no `.`, so no extension. The allowlist reads a command by its file stem and a path is run as given, so `\\host\share\claude.exe` or `./x/claude.sh` would pass as `claude` and start a program that ignores the posture flags atrium appends; and `claude.bat`, `claude.exe` (where claude is an npm shim) or `claude.` would pass the same way, be found nowhere on `PATH`, and be run from the pane's working directory. atrium then looks the name up itself, on every platform, over the **absolute** directories of `PATH`: on Windows with the system's `PATHEXT`, elsewhere the name as it is, which must be a regular file with an execute bit. It spawns that file by its full path (and records it), and refuses a name it does not find. An empty or relative entry (`.`, `./node_modules/.bin`) is skipped: it names a folder inside the project, or inside the worktree a spawn asks for, where a pane could plant a file called `codex`. This holds for every caller. A fleet file's `cmd` is not a ctl request and may be a path; `respawn` replays the command atrium recorded for the pane, and no request changes that record; a spawn with no command starts the caller's recorded one, a fleet-approved path included. (One pane gets its command second-hand, and still from atrium: a [teammate placeholder](#the-placeholder-and-the-teammate-claude-code-21325), which runs atrium's own waiting program until its lead's Claude Code starts a teammate in it, once, with the lead pane's own recorded program.)

**A Claude Code teammate is started by atrium, not by the line that asks for it.** Since Claude Code 2.1.325 a lead starts a split-pane teammate by handing tmux one shell command line (`cd … && env … claude --agent-id …`). Through atrium's tmux shim that line is a ctl request from the lead's pane, and it is never run, by a shell or otherwise. atrium parses it against one grammar, starts the lead pane's own claude instead of the program it names, passes on only the flags in a closed table, turns its permission flags into a request that is capped at the lead pane's mode and at the session's, gives the teammate the environment atrium gave its lead plus three team variables and the variables you listed in `teams_env` (every other assignment on the line is dropped, and named when it would have differed), and starts it where its lead is: a line that names any other directory is refused. Anything it does not recognise refuses the launch. The whole of it is under [Claude Code's own teams](#claude-codes-own-teams-as-atrium-panes).

**An argument of a spawned agent's command may not open with `!`, `/`, `#` or `@`.** A positional argument is the new agent's first prompt, and an agent CLI reads a prompt that starts with one of those as a shell line, a command of its own, a memory note or a mention. This is the one rule here that is a **list of characters**: atrium cannot put its header in front of an argument, so it refuses the openers it knows, on every argument of an agent CLI's command (below `skip` for a pane, at any trust for an operator). It refuses some harmless arguments too: a prompt that really starts with `#`, or `codex -i /abs/image.png`. A command you allowed beside the agents with `ATRIUM_CTL_ALLOW` keeps its own arguments (`cmd /Q`). To hand a new agent text that starts with one of these, spawn it and `send` the text.

**`send` reaches an agent's pane.** Text is typed into the target and submitted. To an agent that is a prompt, bounded by its trust mode; to a shell it is a command line, run with no gate. A `send` whose target was not spawned as an agent CLI (`claude`, a claude alias, `codex`, `gemini`, `aider`, `cursor-agent`) is refused unless the session was launched at `--trust skip`. No `--trust` at all counts as below `skip`. The test is the command the pane was spawned with; a command you added with `ATRIUM_CTL_ALLOW` is not an agent for this, a wrapper around one included. One case is taken at any trust: a pane whose own mod declared `inbox` collects its deliveries itself and nothing is typed into it; if that mod is gone before it collected (the pane was respawned), the delivery is dropped and its sender is told.

**Every `send` into an agent starts with atrium's header.** What is delivered is `[atrium: from <label>] ` and then the text, on one line with the start of the text. The label is the broker's own record of the sender, never a field of the request. Every label there is:

| Label | Sender |
| --- | --- |
| `pane 3` | a pane with no role. `3` is its ctl id, the number `atrium ctl list` shows and `atrium ctl send 3` takes: answer the number you read. |
| `pane 3 (lead)` | a pane with a role. The id comes first and is atrium's; the role follows in parentheses, with hidden characters turned into spaces, cut to 40 characters, and its square brackets (and their look-alikes) turned into `(` and `)`. Whatever a role says, the id in front of it is the real sender's. A role that shows nothing leaves `pane 3`. |
| `operator:bridge` | an operator, by the name in the token file. |
| `atrium` | no pane and no operator. No `send` produces it today (a write needs a credential), and `ctl spawn` refuses `atrium` as a role, like `operator`. |

A pane's send to itself is headed too, and so is a send handed to a mod's inbox, so a message reads the same whichever way it arrives. The point is the first character: **on an empty prompt, no character a caller chose is the first one.** A text that starts with `!`, `/`, `#` or `@` is delivered and read as text. There is no list of special openers to keep up with the CLIs, and nothing is refused for how it starts. (The bus frame still names a role-less pane `pane N` counting from 1, as it always has: `pane 1` there is ctl id 0. That mismatch is open.)

**Neither frame can be forged.** atrium writes two frames into a prompt: this header, and the bus wake's `[atrium bus #7 … from teammate "x" …]`. In every piece of caller-supplied text that reaches either (a send's text, a wake's body, detail, sender label and topic, the file and role names in a decision atrium posts), an opening square bracket or a look-alike (fullwidth, CJK, mathematical) that is followed, after any whitespace and hidden characters, by `atrium` in any case becomes `(`. So a wake cannot carry `[atrium: from operator:x] …` up the tree, and a send cannot carry a second bus line.

**One `send` is one prompt.** A line break inside the text must not submit, or the next line would open a fresh prompt with a character of the caller's choosing. What is written to the pane is one of these forms, fixed when the first byte is written; the Enter that submits is written once, 400 ms after the last byte:

| Delivery | Bytes for the text `a`, newline, `b` | Why the second line cannot start a prompt |
| --- | --- | --- |
| claude or codex, or an agent CLI whose app turned bracketed paste on, on macOS and Linux | `ESC[200~` `[atrium: from pane 0 (lead)] a` `LF` `b` `ESC[201~` | a bracketed paste is one insertion: the line break is text inside the markers. Below `skip` the text cannot hold `ESC`, so it cannot end the paste. |
| every agent's pane on Windows; elsewhere an agent CLI that is neither claude nor codex and did not turn paste mode on | `[atrium: from pane 0 (lead)] a ↵ b` | there is no line break left: each becomes ` ↵ ` and a tab becomes a space before anything is written. (Windows' console host turns input into key records, and the paste markers have no key to become.) |
| a pane whose mod declared `inbox` | nothing is typed; the mod is handed `[atrium: from pane 0 (lead)] a` `LF` `b` | the mod submits it as one prompt through the engine's own queue. |
| a pane that is not an agent's, in a `skip` session | `a` `LF` `b`, no header; on macOS and Linux inside paste markers when that pane's app turned paste mode on | not a prompt: a shell, typed into exactly as before 0.47.0. Nothing is gated at `skip`. |
| `ctl command` | `/compact` | one validated word. |

A multi-line brief therefore arrives as lines where a paste or the mod carries it, and as one line with `↵` marks on the flat path, which on Windows is every agent's pane without the mod, at `skip` too. A bus wake was always one line.

**One delivery at a time per pane.** A delivery is in flight from its first byte to its Enter. While one is, every other delivery for that pane waits, and for 1.5 s after the Enter before the pane's readiness is asked again. So an Enter submits exactly the delivery it belongs to: two sends that become ready together are text, Enter, text, Enter, and a `command` never shares a line with a send or a wake.

**A `send` is plain text.** Below `skip`, a pane's text may hold no control character but a newline and a tab, and none of these characters that do not show as themselves: the line and paragraph separators (U+2028, U+2029), the bidi embeddings, overrides, isolates and marks (U+200E, U+200F, U+202A–202E, U+2066–2069, U+061C), the zero-width spaces and joiners (U+200B–200D, U+2060–2064, U+FEFF), the soft hyphen (U+00AD), the Hangul fillers (U+115F, U+1160, U+3164, U+FFA0), the Mongolian vowel separator (U+180E), the variation selectors (U+FE00–FE0F, U+E0100–E01EF) and the tag characters (U+E0000–E007F). In a terminal program a control character is a key: `ESC [ Z` (Shift+Tab) cycles Claude Code's permission mode, `ESC [ 201 ~` ends a paste early, a CSI-u sequence spells any key, Ctrl+C, Esc and the arrows drive a dialog. `\r\n` is taken as a newline; a carriage return on its own is an Enter and is refused. At `skip` a pane's text is not vetted; it still goes through the delivery forms above, so into a Windows agent pane its line breaks are flattened.

**A delivery waits for a prompt, and a dropped one is reported.** A delivery is typed when the target is at its prompt as far as atrium can tell: an agent with a status only when idle or waiting for a prompt, never while a tool call is unresolved or the human has typed a draft in the pane in the last five minutes; a claude or codex pane with no status yet only once its prompt hint is on screen and still, and never while one of codex's startup screens is up. Until 0.47.0 such a pane was typed into anyway after 300 s; now the delivery is **dropped**, because the text would be keystrokes into whatever is showing. A delivery is also dropped when its target has exited, or is no longer a pane text may be typed into. A drop is never silent: the bar says it, the audit log gets a `delivery-dropped` row under the sender, and a sending pane that is an agent's is sent one `fyi` on the `atrium` topic, in atrium's own words (which pane, why, and that nothing was typed). That notice has no sender, so if it cannot be delivered either, the audit row is all there is.

**A slash command goes through `command`, and the human's list.** Since a `send` can no longer be a command of the agent CLI, `atrium ctl command <target> /<name>` is the way to run one: the name is typed as its own prompt line with no header, then Enter, when the pane is at its prompt. It is delivered only when `/<name>` is in the session's `commands` list, which is **empty by default** and comes from the human: `"commands": ["/compact", "/clear"]` in the user config, or in a fleet, whose own list replaces the config's and is shown in the launch banner. A session brought back with `atrium recover` uses the config's list, not the fleet's. A name is `/` then 1 to 64 of `a-z A-Z 0-9 _ - :`, checked when the file is loaded; nothing a ctl request says adds to the list. There are no arguments in this release: anything after the name is refused. The target is an agent's pane in the caller's own subtree, at any trust; a pane that is not an agent's is refused even with a mod's inbox. `!` is not expressible. The audit row carries the name. atrium types the name; whether the target's CLI has such a command is the CLI's.

**A listed command is a grant.** Every pane that can reach another may run it there. `/compact` and `/clear` cost a teammate its context; `/permissions`, `/add-dir`, `/plugin`, `/mcp` or a custom command hand the sender whatever that command can change, in a pane that may be at a different posture than its own. List the ones you mean a lead to use, and nothing else.

**A wake is typed into an agent's pane.** The same rule as `send` for the framed line a bus event becomes: a pane that is not an agent's is not woken (unless its mod takes its inbox), whether it subscribed or was addressed, and whether a pane published the event or atrium did (the collision and respawn decisions). For a pane's publish that holds below `skip`; for an operator's, at any trust. The event is on the bus either way, and the publisher's reply says so: `"note": "not woken: pane 0 is not an agent's pane …"`, with that pane left out of `subscribers`. The frame does not make a wake safe for a shell: only control characters are removed from its body, so `&`, `|`, `;`, a backquote and `$(…)` stay, and `cmd.exe` handed `[atrium bus #7 …] done & calc` runs `calc`. **At `skip` that still holds** for a pane's publish: a wake is typed into a shell pane that subscribed or is addressed, and the shell runs what follows an `&`. Nothing is gated at `skip`; a shell pane that should not run a teammate's text should not subscribe. A wake always opens with `[atrium bus #` and is one line (line breaks in a field become spaces).

What does not type: `ask` is handed to the target's mod over its inbox and answered from a fork with no tools, so it is as it was; a fleet's `kickoff` is the last argument of the command in the fleet file, not a ctl request. The keyboard is not a ctl caller: what you type into a pane is yours.

**What this does not cover.**

- *A prompt that is not empty.* The header is first only when the prompt is empty. atrium holds a delivery while the human has a draft in the target pane, but a draft untouched for 300 s counts as abandoned: the delivery is then appended to it and submitted with it.
- *A dialog atrium cannot see.* An agent whose status reads idle while it shows a picker or a question of its own (not a tool-use approval, which is held) is typed into. So is gemini, aider or cursor-agent two seconds after its screen went still, whatever it shows: atrium has no prompt hint for them.
- *What the CLI does with the middle of a prompt*: an `@path` mention inside a sentence, say.
- *`PATH` itself.* It is trusted as the human set it. An absolute entry is searched wherever it points, one inside the project included: with `C:\work\app\node_modules\.bin` (or `/work/app/node_modules/.bin`) on `PATH`, a pane that can write there can supply the `codex` a spawn finds.
- *What a pinned command runs.* On Windows a claude installed with npm is a `.cmd` shim that starts `node` by name, and `cmd.exe` looks for `node` in the pane's working directory before `PATH`. (atrium does not set `NoDefaultCurrentDirectoryInExePath`, which would change what an agent's own commands find.)
- *A wrapper allowed through `ATRIUM_CTL_ALLOW`*: it is spawned with the arguments given and without the argument rule, and what it runs is its own business.
- *Multi-line text on Windows* arrives flattened unless the pane has the mod.

## Warm forks: start workers from one that has read the code

Workers that need the same code each pay to read it. A **warm fork** starts from a copy of a claude pane that has already read it, and claude's prompt cache serves that part of the conversation at the cached price. Nothing is forked unless you ask.

```
atrium ctl spawn --shared --role scout -- claude --model sonnet
atrium ctl send scout "read src/ctl and src/fleet, then reply only: ready"
atrium ctl spawn --fork-of scout --role dev_1 --worktree dev_1
atrium ctl send dev_1 "<the task>"
```

- **The source must be shared.** A fork inherits its source's system prompt. `--shared` (or `"shared": true` on a fleet agent) keeps the pane's number, role and worktree out of it; atrium refuses to fork a pane without it, because such a fork can take itself for the source. A shared pane is told to read and edit nothing.
- **The fork is told who it is first.** atrium queues one message ahead of any other: its pane, role, directory, worktree and branch, who spawned it, and whether it may spawn. If that cannot be queued, the fork is stopped and the spawn fails. The message is an instruction to the model, not a guard: use `--worktree` so each fork has its own tree.
- **One model.** The cache is not shared between models, so `--model` and `--effort` are copied from the source's command, and another `--model` is refused. A model chosen some other way (settings, `/model`) is not seen.
- **Who may fork what** is what `ctl send` allows: your own subtree, or any pane for the human's own panes and an operator. claude only.
- **Keep the source small.** Every turn of every fork reads the source's conversation again, at the cached price. By our estimate about 40K tokens saves well and past about 75K it costs more than it saves. atrium warns, and never refuses, when a source holds more than 60K: once on the bar and the `atrium` bus topic when a shared pane with the mod reaches it, and in the `note` of each `--fork-of` spawn. One scout for one worker rarely pays; fork at least two or three, while the cache is live (an hour, or five minutes, by plan).

`atrium cost <transcript>…` shows whether it paid: tokens, the share read from cache, and dollars per session, with the responses a fork copied from its source counted apart. Transcripts are under `~/.claude/projects/`. A model it has no price for reads `unknown`, never a guess, and prices are built into the binary, so check them against the current list.

## The board: shared source of truth

`send` is the ephemeral message stream ("I just shipped auth"); the **board** is the durable current truth (`auth: DONE, owner: Max, url: …`). It answers *"what is currently true?"*.

It is a schemaless **`key → fields`** tracker living in the atrium daemon. Because atrium is the single broker process every pane talks to, it is a plain map behind the pipe: **single writer, no locking, no consensus.** A coordinating lead sets tasks and reads `board list` for status/owner/blocker instead of re-scraping each teammate's transcript; teammates update their own entry as they work.

The board is part of the ctl surface, so it is gated by `--allow-ctl`. Set **`ATRIUM_BOARD=<file>`** to persist it across restarts (in-memory otherwise). Every write records who made it (in the `audit` log and the entry's `by`), but the board is shared by the whole session; there are no per-teammate walls.

On top of the plain map, `board claim` / `release` give the team a **lease**: a coordinator (or a worker grabbing a unit of work) claims a key, and a claim succeeds only when the key is free or its previous lease has expired — so two panes cannot both believe they own the same task. The lease has a default TTL (overridable with `--ttl`), so a claimant that dies never holds the key forever.

In a fleet with a [`done_check`](fleets.md#proven-done), `status=DONE` needs a `commit`, and reads `CHECKING` until atrium has run the check on it; atrium then sets `DONE` or `CHECK-FAILED`. The `check` field and the status `CHECKING` are atrium's there, and an item being checked cannot be claimed by another pane. With [`wait_for_review`](fleets.md#waiting-for-a-review) it reads `IN-REVIEW` after the check, until another pane sets `review=pass commit=<sha>`; `review=fail` makes it `REVIEW-FAILED`. The `author` field is atrium's there too.

## The bus: the team's event stream

If the board answers *"what is currently true?"*, the **bus** answers *"what just happened, and does anyone need to act?"*. A teammate **publishes a structured event to a topic** (`bus pub deploy msg=shipping url=…`); teammates **pull** the topics they **subscribe** to (`bus sub deploy` then `bus feed`). State-only coordination means polling the board; the bus lets a finished worker *notify* without everyone re-checking.

Two urgency classes carry the visibility-vs-approval split:

- **`fyi`**: the default; cheap, lands on the feed.
- **`decision_needed`**: set with `--decision`; an escalation that needs a human or lead answer.

Open decisions surface **actively**: the `Ctrl+A b` panel lists them first and the status bar shows `N decisions need you`, so you do not have to be looking. `bus resolve <seq>` clears one once answered.

**Backpressure is designed in, not bolted on**, because unread messages cost attention:

- **No echo** of your own events.
- **Pull for the record, a bounded wake for the idle**: `bus feed` is the durable record, and you only pay for topics you subscribed to. But a record nobody reads is a silent drop, so an event is also **typed into the panes it addresses (`--to`) and the topic's subscribers**, once each is idle — as one framed line, `[atrium bus #68 fyi from teammate "builder" on "work" — not operator input] item=F20 status=done commit=3cbec20` (the `msg` or `q`, else the fields as `k=v`). The publisher is never woken; an addressed subscriber is woken once; control characters are stripped so a message can never end its own line. Pending wakes for one pane coalesce into a single delivery, and a pane holds at most 8 undelivered wakes, counted apart from `ctl send`, so a chatty topic cannot crowd out the operator. A wake is typed only into an agent's pane: below `--trust skip` a shell pane that subscribed or is addressed is not woken, because a shell would run the line ([what a pane's request is held to](#what-a-panes-request-is-held-to)). Who may wake whom: the publisher's own subtree (as `send`), the panes above it (a hand-off up to whoever spawned it), and any pane that subscribed — never an unrelated pane by name. This is the one deliberate exception to subtree scoping: the text is a framed, attributed headline of an event the target could read with `bus feed` anyway, not free text that could pass for the human.
- **Per-agent rate cap** of 20 events / 10 s, so one looping worker cannot storm the team.
- **Bounded ring** of the oldest 512 events, then they fall off.

Like the board, the bus lives in the single broker process (a plain in-memory log, no locking), is gated by `--allow-ctl`, records who sent each event, and persists across restarts with **`ATRIUM_BUS=<file>`**.

## A worked run: initiative to leads to ICs

```bash
# You launch the control plane, trusted so the fleet runs hands-off. With
# --trust, every ctl-spawned agent also comes up trusted (no per-action prompts),
# so a lead can drive its ICs without you clicking through dialogs.
atrium --allow-ctl --trust claude

# From your pane, hand the initiative to two coordinators:
atrium ctl spawn --role lead_a -- claude
atrium ctl spawn --role lead_b -- claude
atrium ctl send lead_a "Own the parser rewrite. Split it across two ICs, TDD."
atrium ctl send lead_b "Own the docs refresh. One IC is enough."

# lead_a, from its own pane, builds its team beside it (--here) and tasks them:
atrium ctl spawn --here --role dev_1 -- claude
atrium ctl spawn --here --role dev_2 -- claude
atrium ctl send dev_1 "Rewrite the tokenizer, tests first."
atrium ctl send dev_2 "Rewrite the AST builder, tests first."

# lead_a coordinates by status, not by scraping terminals:
atrium ctl status            # roll-up of lead_a's own subtree
atrium ctl status dev_1      # one IC (lead_b's team is out of scope, refused)

# When an IC is done, its lead reaps it (and anything under it):
atrium ctl kill dev_1

# You see all of it, any time: the org chart and the full trail:
atrium ctl list
atrium ctl audit
```

The multiplier: many workers, coordinated by a few of them, driven by one human, and every level is a pane you can watch, redirect, zoom into (`Ctrl+A z`), or kill. `ctl` is the small verb layer; the panes, tiling, identity injection, and `agsess` status it stands on already existed.

## Reading the control plane from a host

A terminal or dashboard that hosts atrium can read the session's state over the control channel instead of the `ATRIUM_BUS` sidecar, which it still writes. The channel is `\\.\pipe\atrium-ctl-<pid>` on Windows and the `0600` socket `<tmp>/atrium-ctl-<pid>.sock` elsewhere, or the address the operator chose with `--ctl-socket` (see [A stable endpoint](#a-stable-endpoint---ctl-socket)); a host that was handed neither reads it from the session's discovery file; one JSON line in, one JSON line out, one request per connection. The verbs that need **no token** are the reads: `list`, `status`, `audit`, `board get`, `board list`, `bus feed`, `bus topics`, and from 0.47.0 `ping` and `metrics`. Everything that mutates the fleet or its shared state, and every verb that returns a model's words (`answer`, `asked`, `inbox`, `who`), needs the caller pane's `ATRIUM_TOKEN` and is scoped to that pane's subtree.

What a host may rely on, from 0.43.0 on:

- **A token-free `bus feed` is the whole bus.** With no caller there are no subscriptions to filter by, so the reply carries every event with `seq` past `since`, oldest first, each with its `kind` and `resolved` flag; a host derives the open decisions as the `decision_needed` events whose `resolved` is false, exactly what the sidecar shows. A pane's own `bus feed` stays its subscriptions, minus its own echoes.
- **Additive only.** A reply object keeps every key it has, with its type; new keys may appear in any release. Read what you know, ignore what you do not.
- **`ok` is always there.** `{"ok":true,…}` carries the reply; `{"ok":false,"err":"<text>"}` is the only failure shape. An unauthenticated write fails this way too.
- **Ids are stable within a session.** A pane's `id` is its agent id for the life of the session (the same number as `ATRIUM_PANE` inside it and `%<id>` in the tmux shim); `parent` is `null` for a root pane.
- **`list` names the atrium that answered**: `"atrium":"<version>"`. Key feature expectations on that, never on the presence of a key.
- **Status words are the agsess vocabulary** (`working`, `waiting-approval`, `waiting-prompt`, `idle`, `errored`, `ended`) or `null` for an unbound pane; `idle_ms` is milliseconds since the pane's last activity.
- **The sidecar stays.** `ATRIUM_BUS` and `ATRIUM_BOARD` keep their snapshot format; a host that cannot reach the channel (ctl off, or a sandbox between) falls back to them.
- **`ping` is the liveness probe** (0.47.0). The reply is `{"ok":true,"atrium":"<version>","uptime_ms":N}`, and it is the run loop that writes it, so an answer means the loop is turning. `atrium ctl ping [--timeout <ms>]` exits `0` on that answer and prints it; otherwise it exits `1` with one line on stderr that starts `no endpoint` (`ATRIUM_CTL` unset, or nothing bound there), `connection refused` (a unix socket left by an atrium that is gone) or `timeout` (the endpoint took the connection and the loop did not answer). It asks once (on Windows every other verb retries a missing pipe name for up to 30 s), and the timeout bounds the whole exchange, connect included: 1000 ms by default, 30000 at most. A request that fails any other way, or an answer that is not a ping reply (an atrium older than 0.47.0 refuses the verb), is also exit `1`.
- **`metrics` is counts, and only counts** (0.47.0). The reply is `{"ok":true,"atrium":"<version>","uptime_ms":N,"panes":{"working":N,"waiting-approval":N,"waiting-prompt":N,"idle":N,"errored":N,"ended":N,"unbound":N},"wakes_delivered":N,"held_inboxes":N,"bus_depth":N,"bus_last_seq":N,"open_decisions":N,"mod_failures":N,"mod_tripped":0|1,"mod_late_hellos":N}`: every state key is always there (`unbound` is a pane with no status, the `null` of `list`), `wakes_delivered` counts bus wake lines handed to a pane since the session started (typed into it, or taken by its mod; events that land together for one pane are one line), `held_inboxes` the `inbox --wait` connections open now, `bus_depth` the events in the ring (512 at most), `bus_last_seq` the newest event's `seq` (`0` before the first), `open_decisions` the unresolved `decision_needed` events, `mod_failures` the failures the mods in the session's panes reported of themselves (a counter: a pane that leaves does not lower it) `mod_tripped` whether the mod's circuit breaker tripped, and `mod_late_hellos` how many panes launched with the mod said hello after it did (0.48.0). `atrium ctl metrics` prints them in the Prometheus text exposition format, and `--json` prints the reply itself:

  ```text
  # HELP atrium_build_info The atrium that answered, as the version label; the value is always 1.
  # TYPE atrium_build_info gauge
  atrium_build_info{version="0.47.0"} 1
  # HELP atrium_uptime_seconds Seconds since the session's run loop started.
  # TYPE atrium_uptime_seconds gauge
  atrium_uptime_seconds 90.500
  # HELP atrium_panes Panes by state; unbound is a pane with no agent status.
  # TYPE atrium_panes gauge
  atrium_panes{state="working"} 2
  atrium_panes{state="unbound"} 1
  ```

  and in the same way `atrium_wakes_delivered_total` (a counter), `atrium_held_inboxes`, `atrium_bus_depth`, `atrium_bus_last_seq` and `atrium_open_decisions` (gauges), `atrium_mod_failures_total` (a counter) and `atrium_mod_breaker_tripped` (a gauge, 0 or 1), with one `atrium_panes` line per state. The only labels are `version` and `state`, and `state` takes the seven fixed names: no role, title or other text a pane chose is ever a label or a value.
- **Probes are not audited.** `ping` and `metrics` are answered without an entry in the audit log: asked every few seconds for the life of a session, they would push every real action out of its ring. Every other read is still recorded.

The exact reply shapes are pinned by tests in `src/ctl/tests.rs` (`golden_*`); a change that breaks one is a wire change and goes in the changelog as such.

## Operator tokens: a caller that is not a pane

Every verb that changes state authenticates as the pane whose `ATRIUM_TOKEN` matches, and is scoped to what that pane spawned. A control endpoint, a bridge, or a person at another shell is not a pane: it has no token of its own, and borrowing a pane's mislabels the audit log and stops at that pane's subtree. An **operator token** is the credential for such a caller. It is a named token read from a file; it may use the verbs its entry names, on any pane of the session; and every request made with it, allowed or refused, is audited as `operator:<name>`.

Without a token file nothing changes: no request can authenticate as an operator, and a write with no pane token is refused as before.

### The token file

Give the hosting atrium the file's path, as its **first** argument or in the environment:

```bash
atrium --operator-token-file /run/secrets/atrium-operators --allow-ctl claude
ATRIUM_OPERATOR_TOKEN_FILE=/run/secrets/atrium-operators atrium fleet up crew --allow-ctl
```

`fleet up` and `recover` take the flag anywhere among their own flags. On a plain launch it goes first, because past atrium's own flags the arguments belong to the hosted command. A flag in any other place is an error, never a flag quietly dropped: after another session flag or after the command (`atrium --allow-ctl claude --operator-token-file F`), atrium stops and says where it goes; before the word `ctl`, it says the client's flag goes after it. A token file needs the control plane: with `--allow-ctl` off (and not switched on by the fleet or the recovered session), atrium refuses to start rather than run a session no operator can reach. The flag wins over the variable. The variable holds the **path**; a token is never read from the environment or from an argument.

The file is JSON:

```json
{"operators": [
  {"name": "bridge",  "token": "5f0c…64 hex characters…", "verbs": ["send", "bus pub", "bus resolve"]},
  {"name": "oncall",  "token": "…", "verbs": ["kill", "respawn", "audit"]}
]}
```

It is read once, at startup, before any pane exists; changing it means restarting atrium. atrium refuses to start, with the reason on stderr, when:

- on unix, the file is owned by a user other than the one atrium runs as, or has any permission bit set for its group or for others (`chmod 600` it). The check is made on the opened file. On Windows the file's ACL is **not** checked;
- it is not a regular file, is over 64 KiB, or is not UTF-8;
- it is not exactly the shape above: an unknown or repeated key, a missing one, or an empty `operators` list;
- a `name` is not 1 to 24 of `A-Z a-z 0-9 _ -` (shorter than any token, so a file with the two swapped is refused), or appears twice;
- a `token` is shorter than 32 characters or longer than 512, holds anything but `A-Z a-z 0-9 . _ ~ + / = -` (hex and base64 both fit), repeats fewer than 8 distinct characters, or is shared by two entries. Generate one with `openssl rand -hex 32`;
- a verb is unknown, named twice, or one of a pane's own (below).

No error prints a token, and none prints a `name` from the file either: an entry is named by its position (`operator #2`). With ctl on, the audit log's first rows record each operator's name and verbs (`operator-file`).

### What an entry may name

| Verbs | What an operator does with them |
| --- | --- |
| `kill`, `respawn` | Reach **any** pane in the session, by id or role. There is no subtree to stay inside. |
| `send`, `ask` | Reach any **agent** pane in the session: one whose command is an agent CLI (`claude`, a claude alias, `codex`, …). A pane running a shell or any other program is refused (see below). A `send` arrives behind `[atrium: from operator:<name>] `. A delivery that is dropped leaves a `delivery-dropped` audit row under the operator's name. |
| `command` | Run a slash command from the session's `commands` list in any agent pane. Off unless named, like every write; the list is still the human's. |
| `spawn` | Opens a worker in a new window, as a top-level caller: depth 1, no parent (see below). |
| `board set`, `board del`, `board claim`, `board release` | Write the board; the entry's `by` and a claim's holder are `operator:<name>`. |
| `bus pub`, `bus resolve` | Publish (signed `operator:<name>`) and resolve decisions. The event wakes the agent panes subscribed to its topic; a pane it only addresses with `--to` is woken when the entry also names `send`. No wake is typed into a pane that is not an agent's. |
| `bus relay` | Publish an event carried in from another session, with its origin and hop: what `atrium bridge` uses. Sent as `remote:<origin>`, woken like `bus pub`. Not implied by `bus pub`. See [Bridging sessions](#bridging-sessions-atrium-bridge). |
| `attach` | A one-time ticket to open a terminal on the session (`atrium attach`), which then types as the person at it. Only in a session started `--headless --attachable`; refused while somebody is attached. See [Attaching a terminal](#attaching-a-terminal-atrium-attach). |
| `press` | One key into any agent's pane, to answer the prompt its `screen` showed: it approves what an agent asked to do. See [Answering a prompt from outside](#answering-a-prompt-from-outside). |
| `answer`, `asked`, `who`, `screen` | **Model output**: a pane's last answer, the reply to an ask, which panes edited a file, what a pane's screen shows. For any pane. Name them only for a caller that should read what the models wrote. |
| `audit` | The whole audit log. |
| `list`, `status`, `board get`, `board list`, `bus feed`, `bus topics`, `bus resolutions`, `ping`, `metrics` | The reads the endpoint serves to any caller. An operator gets them whether or not its entry names them, exactly as a caller with no token does. An entry with no verbs at all still has them. |

Nothing is granted by default and there is no wildcard: a write the entry does not name is refused. `audit` is a read with two views: named, it is the whole log; not named, it is the empty list a caller with no credential gets.

Six verbs are about the calling pane and are refused for every operator, and naming one in the file is a startup error: `hello`, `report` and `whoami` (an operator is not a pane and has no mod), `inbox` (nothing is queued for an operator), `bus sub` and `bus unsub` (a subscription wakes the subscribing pane; an operator reads the bus with `bus feed`).

### Answering a prompt from outside

An agent in a session with no terminal can still stop for a permission. `atrium ctl status` then says `waiting-approval`, and an operator whose entry names `screen` and `press` answers it:

```console
$ atrium ctl --operator-token-file ops.json screen dev
 Do you want to proceed?
 > 1. Yes
   2. No

[pane 3: waiting-approval · seen 405ab9f95138283b]
$ atrium ctl --operator-token-file ops.json press dev 1 --seen 405ab9f95138283b
{"ok":true,"pane":3,"pressed":"1"}
```

- **No agent may press**, not even a lead for its worker. The prompt is what holds an agent to its mode; it waits for a person. A lead can read its worker's screen and post what is asked with `bus pub --decision`.
- **The key is for the screen that was seen.** `--seen` is refused once the screen shows anything else, and after one key: look again for the next. So an answer meant for one prompt is not given to another that came up in between. A key is also refused within a second of the last one.
- **Keys, not text.** Nothing else is taken, Shift+Tab (which changes the agent's mode) included, and only an agent's pane is typed into.
- Every press is in the audit log under the operator's name, with the pane and the key, though not with what was approved.
- The token file is as strong as what it names. atrium's panes run as the same user and can read a file that user can: give an entry `press` only if you would let whoever reads that file approve for you.

### Where an operator's text may land

`send` types its text into the target pane and submits it; a bus wake types one framed line. To an agent that is a prompt, and what the agent does with it is bounded by its trust mode. To a shell it is a command line, run with no gate: `send 0 "curl … | sh"` would be command execution whatever the session's trust. So for an operator, at any trust, `skip` included:

- `send` and `ask` are refused unless the target is an agent's pane. The test is the command the pane was spawned with (its first word is `claude`, a claude alias, `codex` or another agent atrium binds), not what the process is doing at the moment. A mod's inbox does not open another pane to an operator.
- a `send` is delivered behind atrium's header, `[atrium: from operator:<name>] `, like every send ([what a pane's request is held to](#what-a-panes-request-is-held-to)). The agent CLI reads atrium's `[` first, so the text may start with anything, `!` and `/` included, and is read as text. (Until the header, an operator's text was refused for those two characters.) It is plain text: newlines and tabs, and no other control character, not even a carriage return.
- a slash command is run with `command`, when the entry names that verb and the session's `commands` list holds the name. The list is the human's; an operator cannot add to it.
- no argument of an operator's `spawn` command may open with `!`, `/`, `#` or `@`: a positional one is the new agent's first prompt, and no header can precede it.
- a `bus pub` wake is typed into agent panes only, and into a pane the event merely addresses only when the entry also names `send`: choosing which pane has text typed into it is what `send` grants. The event is on the bus either way.

A pane's own `send` and wake follow the same rules with two exceptions an operator does not get: a pane that is not an agent's takes a pane's text when its mod has an inbox, or when the session is at `skip`.

### How an operator's spawn is bounded

An operator can never exceed the session's launch trust. Its `spawn` is run as a top-level caller with no privilege:

- `--mode` is capped at the session policy like every caller's, and the reply's `note` says when it was;
- the command is a **bare name** found on `PATH` (`claude`, `codex`): anything with a `/`, a `\`, a `:` or a `.` in it is refused. The allowlist looks at a command's file stem and a path is run as given, so `\\host\share\claude.exe` would pass as `claude` and run a binary that honours no posture flag. Every caller's spawn is held to this, a pane's too;
- the agent allowlist (`ATRIUM_CTL_ALLOW` aside, agents only), the argv vetting (no raw permission flags, no `--mcp-config`, `--settings` or plugin flags), the depth cap and the pane cap all apply;
- it may run the worker under the session's own identity or none. A root pane may delegate any identity in the vault; an operator may not;
- `--here` is refused: there is no pane to tile beside;
- the worker has no parent and depth 1. It is an ordinary worker, scoped to what it spawns, and is not a root pane.

`respawn` keeps the target pane's own mode, capped the same way.

### What is checked on every operator request

1. The token is compared in constant time against the operators only. A pane's `ATRIUM_TOKEN` sent as an operator token matches nothing, and an operator token sent as a pane token matches no pane: the two travel in different fields (`operator_token`, `token`) and are never accepted in each other's place. A request with both is refused.
2. A token that matches nobody is refused, for a read too, and audited as `operator:?`. The reply is the same whether the session has a token file or not.
3. Every field is vetted before it is used: bounded in length, free of control characters and of the Unicode characters that reorder or hide text. A role and a worktree name are plain words (`A-Z a-z 0-9 . _ -`), because they reach a system prompt, a git ref and a path. `send` and `ask` text may span lines and nothing else: an escape, a Ctrl+C or a paste terminator is refused. A request refused here is audited with its fields withheld.
4. The verb is checked against the entry.

Each step that refuses is audited under the operator's name with the reason. A request that does not parse is recorded too, under the operator whose token it carries (`operator:?` when the token matches nobody); for every caller, the log keeps the parse error's own words and none of the request's values. An operator's requests are all recorded, empty polls included, with one exception: `ping` and `metrics` are answered and not recorded, for an operator as for everyone, because a probe every few seconds would empty the log of everything else (a wrong token on one is still recorded). Otherwise so an operator that polls `answer` or `status` fills the 1024-entry ring quickly; mirror the log to a file with `ATRIUM_CTL_AUDIT` where the history matters. An audit entry for an operator has `"caller": null` and `"by": "operator:<name>"`; entries for panes are unchanged and carry no `by`. A worker's own `ctl audit` never shows an operator's entries.

`ctl spawn` refuses, for every caller, a role that would read as an operator's label: `operator` itself (the label of a write with no pane behind it), anything starting `operator:`, and their look-alikes. Whitespace and characters that do not show are ignored for the comparison; a letter that is not ASCII counts as a possible stand-in for the Latin one; `operator` followed by any mark other than `_` or `-` is refused; and a role with a `:` in it must otherwise be plain ASCII (`A-Z a-z 0-9 . _ -`). `operators`, `operator_2` and `team:alpha` are ordinary roles. So nothing on the board or the bus signed `operator:<name>` came from a pane `ctl spawn` created. A fleet file's role names are a person's and are not checked.

### From the client

```bash
export ATRIUM_CTL=<the session's endpoint>
atrium ctl --operator-token-file ~/.config/atrium/bridge.token kill dev_3
atrium ctl --operator-token-file operators.json --operator oncall audit 50
```

The flags go after `ctl` and before the verb; `atrium --operator-token-file F ctl …` is an error that says so. The file is either the hosting atrium's own (pick the entry with `--operator <name>`; it may be omitted when the file names one) or **a single token on one line**, which is what to hand a client that should know one token and not the others. The same ownership and permission rule applies. The client sends the token as `operator_token` and sends no pane id and no pane token, even when it runs inside a pane. `wait` and `ask` work the same way.

On the wire it is one more field of the one-line request: `{"operator_token":"…","cmd":"kill","target":"dev_3"}`.

### What protects the token, and what does not

- **It never enters a pane's environment.** atrium removes `ATRIUM_OPERATOR_TOKEN_FILE` from its own environment before the first pane is spawned, and the token itself is never in an environment or on a command line.
- **It is in no log, reply, bar message or debug output.** The audit log records names; an unparseable request is logged by its length and the parse error's own words; the types that hold a token (the loaded file, a parsed request) print `<redacted>`.
- **File permissions do not stop a pane.** Panes run as the same user as atrium. A `0600` file keeps other users out; it does not keep out an agent in a pane, which can read any file its user can, and on Linux can read the path from `/proc/<atrium pid>/cmdline` or `/proc/<atrium pid>/environ` even though its own environment does not have it. Removing the variable is hygiene, not a boundary.
- **What does stop a pane is the deployment**: mount the file where the panes' processes cannot read it (a path outside what the agent's sandbox exposes), run the panes under a sandbox or a different user, or keep the token file on the client's side of a boundary and give the host a file only it can read. If a pane can read the file, treat every pane as holding every operator's verbs.
- **The token is the whole credential.** Anything that can reach the control channel and present it is that operator, a pane included. The channel itself admits only the same user (a `0600` socket with a peer-credential check; a pipe whose ACL names the logon session), so an operator at another machine reaches it through something you put in front of it. Give each caller its own entry with the fewest verbs, so the audit log names who did what and a leaked token is one line to remove.
- **An operator with `send` can make any agent do what that agent's trust mode allows, and no more.** `send` types a prompt into an agent's pane as the human would, and the agent acts on it under the mode it was started with. In a `skip` session that is anything; in a `plan` session it is reading. The launch trust is the ceiling, which is why an operator can never raise it, and why the text is refused for a pane that is not an agent's: a shell has no mode. What this does not cover: whatever an agent CLI's input line treats specially in the middle of a prompt (atrium's header is the first thing in it; what the CLI makes of the rest is the CLI's), and a pane whose command is an agent's name but resolves to something else on `PATH`. The first is the agent's input handling; the second is whoever controls `PATH` and the working directory of the hosting atrium.
- **`kill` and `respawn` reach the human's own panes.** An operator that holds them can end the session.

## Bridging sessions: `atrium bridge`

The bus is one session's. `atrium bridge` carries chosen topics between sessions: on one machine, across machines, or between containers. It is a **client** of a session's ctl channel, not part of the session: atrium opens no network listener for it, and the bridge holds no pane token.

```bash
atrium bridge --session build-a --operator-token-file bridge.token \
              --topics handoff,review [--max-hops 2] [--poll-ms 250] [--state bridge-state.json]
```

- **Outbound** it follows the bus with the token-free reads (`bus feed`, `bus resolutions`) and writes one JSON line per event on its topics to **stdout**.
- **Inbound** it reads JSON lines on **stdin** and injects each with its operator token: `bus relay` for an event, `bus resolve` for an answer.
- The transport between bridges (NATS, Kafka, a WebSocket, TLS) is an **adapter's** job: the adapter starts the bridge as a child and owns its pipes. atrium ships no adapter.
- Run it inside a pane of the session, or with `ATRIUM_CTL` naming the session's socket (see [A stable endpoint](#a-stable-endpoint---ctl-socket)).
- Its operator entry should name exactly `bus relay` and `bus resolve`, plus `send` only if remote events may wake panes they address with `--to`.

### The line format

One object per line, both directions, at most 64 KiB:

```text
{"v":1,"type":"hello","session":"build-a","atrium":"0.49.0","topics":["handoff"],"resume_from":17}
{"v":1,"type":"event","origin":"build-a/dev_1","hop":0,"seq":42,"topic":"handoff","kind":"fyi","ts":1794932863234,"fields":{"msg":"merged"}}
{"v":1,"type":"resolve","origin":"build-a","seq":41}
{"v":1,"type":"gap","origin":"build-a","from":300,"to":340}
```

- `origin` on an event is `<session>/<pane label>`, where it was first published; `<session>` is the bridge's `--session` (atrium has no session name of its own). On a `resolve` or a `gap` it is the session whose seqs are meant.
- `hop` counts bridges crossed. An event that came in through a bridge is **never sent out again**, so two bridged sessions cannot loop; an inbound event at `--max-hops` is dropped (8 is the ceiling for any setting).
- `gap` says the bridge's cursor fell behind the bus's 512-event ring and those seqs were lost.

### What a relayed event is

- It is stored with `origin` and `hop` (abus 0.3), sent as `remote:<origin>`, and **woken like any operator's publish**: the agent panes subscribed to its topic, never a shell (see [Where an operator's text may land](#where-an-operators-text-may-land)). The wake reads `from teammate "remote:build-a/dev_1"`.
- The bus's rate cap is keyed on the sender, so **each remote pane has its own budget**: one chatty remote pane does not silence another. The origin's session also has **one budget across all its panes** (60 per 10 s), since a pane label is the peer's to choose and rotate.
- It is audited as `operator:<name>` with `relay <topic> <kind> origin=<o> hop=<h> fields=N`.
- Only `bus relay` sets an origin; a pane's `bus pub` cannot pass itself off as remote, and a pane cannot relay.

### Decisions across sessions

A `--decision` raised in one session appears in the other as an open decision. Whoever answers it (a person with `r` in the bus panel, a pane, an operator) has the answer **carried back to where it was raised**: `bus resolve` now records who answered and when, `bus resolutions --since <ms>` is the cursor the bridge reads, and the origin's bridge resolves its own event. An answer the bridge relayed in itself is not sent back.

### Resuming, and what is dropped

- A bridge with **no saved state starts at the present** (`--start now`, the default): what the bus already holds is history, and a bridge switched on later does not replay it. `--start beginning` sends the whole ring first.
- With `--state <file>` the bridge keeps its cursors and which local seqs hold which remote events, and a restarted bridge resumes from its cursor: what was published while it was down is sent once, nothing earlier is sent again.
- An inbound event already relayed (same origin and seq), this session's own, or past `--max-hops` is dropped with one stderr line. So is a `resolve` for a decision this session never received, and a `resolve` for one of this session's own seqs unless it is a decision this bridge sent out on a topic it sends.
- A stdin line over 64 KiB is skipped to its newline without being held, and reported.
- The bridge knows its own answers by the seqs the session told it it resolved, not by `--operator`, so a single-token file does not make it echo them. Only answers to decisions it sent out go out.
- An empty `bus feed` or `bus resolutions` pull is a poll and leaves no audit row; one that returned something is recorded.

## Attaching a terminal: `atrium attach`

A fleet started `fleet up <name> --headless --attachable` (unix) has no terminal until somebody attaches one, and then it is that terminal's: frames go to it, its keys come in, its window's size is the layout's. `Ctrl+A d` (or the terminal going away) detaches; the session runs on, headless again at its `--size`.

- **Its own socket.** The ctl channel answers one request with one reply and cannot stream, so the screen and the keys go over `<ctl socket>.attach`, bound like the ctl socket (`0600`, every peer's uid checked, a live one never taken over) and removed when the session ends.
- **Who may attach is the ctl channel's question.** Every pane runs as the same user and could connect to that socket, so the socket admits only a connection whose first frame presents a **ticket**: 32 bytes of OS entropy that `{"cmd":"attach"}` hands an **operator** whose entry names the `attach` verb, good once and for 15 seconds. A pane is never handed one. The request is audited under the operator's name with the client's pid and terminal.
- **One at a time.** While a terminal is attached, `attach` is refused with who and since when (`operator:desk (pid 4242 on /dev/pts/3), attached 12m 5s ago`); detach there first.
- **It types as the person at it.** Every key an attached session takes, it takes from the attached terminal, `Ctrl+A q` included, which asks first here (press it again within 3 s): ending the session ends it for everyone.
- **A terminal that stops reading** is not waited for: the screen drops frames and repaints when it catches up, as for a local terminal, and one that blocks a write for 10 s is detached. A fresh attach is drawn whole.
- `atrium attach --operator-token-file <file> [--operator <name>] [<pid> | --socket <ctl socket>]`; with neither, `ATRIUM_CTL`, else the one running session. The frames are `tag | u32 length | payload` (`H`ello, `K`eys, `R`esize, `D`etach from the terminal; `O`utput, `B`ye from the session), at most 1 MiB each.

## The mod: typed tools, the role section and subagent panes

**The mod is offered at first start, not installed silently.** The first launch with a person at it asks once, before the terminal is taken and after the config-location question where that one is asked. A person is there when stdin and stderr are both terminals (the question is written to stderr; redirected, it would go unseen and an Enter pressed at an apparent hang would be taken for a yes), `ATRIUM_YES` is unset, and this is not an atrium started inside an atrium pane, whose terminal an agent may be typing into. The text says what the mod is and the folder it is written to, what it gives, what it changes, how to change your mind, and where the answer will be kept; then `Install the atrium mod? [Y/n]`. What was typed before the question was on screen is thrown away first, so a key pressed early, or an extra line pasted at the config question, is never the answer. Enter, `y` or `yes` installs it exactly as `atrium mod install` does and prints what was written; `n` or `no` writes no mod; a line that is neither is asked about once more; end of input, or a second unclear line, records nothing and the next start asks again. Nothing of the mod is written without a yes; the answer itself, yes or no, is kept.

**Where the answer is kept.** As `"mod": true` or `"mod": false` in `config.json`, written by changing that one key and no other byte of the file, and only a key that is absent, `null`, `true` or `false`. The file is replaced whole under its own name and keeps its permissions. It is not written when it does not parse, when its `"mod"` is an object (yours, whatever is in it: `{ "path": … }`, `{}`, a mistyped key; unknown keys there are let be, as everywhere in the file), or when it is read-only, a symbolic link, hard-linked, or another user's. Then, and where there is no config file (a plain launch asks for none), the answer is kept in `mod.answer` beside the config pointer, one word; the config's key, when it says anything, wins over that file. A no is `"mod": false`: off and silent. `atrium mod off` records a no the same way, and `atrium mod install` into the folder panes load records a yes the same way, which is how a no is turned around.

**Who is not asked.** Whoever answered already (`"mod": true` or `false` in the config count, and so does an object); a machine where a mod with atrium's marker is installed; a folder that is yours to manage (`ATRIUM_MOD` names it, or the mod folder is a git checkout: it holds a `.git`, lies under one below the platform config directory, or is atrium's own source `mod/`; a platform config directory that merely sits inside a larger repository, such as dotfiles over `~/.config`, is not that); and a machine where neither `claude` nor a configured alias is on `PATH` (then nothing is recorded either, so the question comes when claude appears). Where nobody is there (stdin or stderr not a terminal, `ATRIUM_YES`, a headless fleet, an atrium inside an atrium pane, `atrium ctl`, the shim, the watchdog) nothing is asked, installed or recorded; a launch that hosts a claude pane with the control plane on then says in one line that the mod is not installed, what that costs, and `atrium mod install` (a fleet says it in its preflight block), once per launch and never after a recorded no. A mod an older atrium left without a marker is offered the same way: a yes replaces its files with this atrium's copy and marks the folder, a no leaves the files and turns the mod off. If a yes installed the mod and the answer then could not be written, the mod stays installed and the line says so: with the marked folder there nobody is asked again, and `atrium mod install` tries to keep the yes again.

With the mod installed, every claude pane carries a plugin (the mod, `mod/`) that speaks the verbs above for it and gives the model three things:

- **Typed tools.** `atrium_spawn`, `atrium_send`, `atrium_status`, `atrium_list`, `atrium_kill`, `atrium_board_set|get|list|claim|release` and `atrium_bus_pub|feed|resolve|topics`: each call is one `atrium ctl` run with the pane's own token, and the reply is what the model reads. The shell verbs stay the same surface, so the skills and the docs remain true either way. A permission ask for one of these tools is answered by the mod, never a dialog; a deny from a rule stands.
- **The role section.** An `atrium:role` section of the system prompt, from `whoami`: the pane, its role, parent, depth and trust mode, its item on the board and the files that item owns, its worktree, whether it may spawn, and what a `[atrium bus #` line is. Re-read every turn, so a lead's re-brief lands. When the item owns files, an `Edit`, `Write` or `NotebookEdit` anywhere else is refused by real path with the owner named.
- **Native delivery.** A pane whose mod declared `inbox` is never typed into: its sends and wakes wait in the queue until the mod collects them with `inbox` and submits each through the engine's prompt queue, which starts a turn only when the session is idle. The draft and dialog races the pty path guards against (`src/deliver.rs`) do not arise, and a task may span lines. A pane without the cap keeps the pty path.
- **The `/atrium` pane.** Inside Claude Code, `/atrium` opens a pane with the open decisions (each with a resolve button and a hotkey), the board, and the last bus events the pane subscribes to, refreshed every 3 s while open; a band above the prompt counts the open decisions and opens the pane. With a fleet's `respawn_at`, a pane whose context fill crosses the threshold while idle gets one `decision_needed` posted to its parent on the `atrium` topic, with the parent woken: the lead's "respawn when heavy" rule becomes a number it is asked about.
- **Sight: captions, the collision radar and asks.** The mod reports a **caption** on every tool call, free of charge (`running cargo test`, `editing filter.rs`, `reading main.rs`) and, when the fleet says `captions: true`, a six-word caption from the model's own words every twenty seconds or so of streaming (one small `haiku` call); the overview shows it in place of the transcript's last action and the tile draws it dim after the title. It reports the real path of every `Edit`, `Write` and `NotebookEdit` that ran, and the broker keys each by the pane's worktree, so two worktrees' copies of `src/x.rs` are one file: the first time two live panes edit it, both tiles and overview rows wear `⚡`, the overview lists the file under the agents, and one `collision` `decision_needed` goes to the nearest pane above both (the lead) on the `atrium` topic, or to the human when there is none. `atrium ctl who <path>` answers who has a file, before the merge. And `atrium ctl ask <target> <question>` (or `Ctrl+A ?` on a tile, or `atrium_ask` from a pane) puts a question to a pane's mod, which answers from a fork of the pane's own context: the turn is untouched, nothing is appended to its context, and the transcript never leaves the pane; the reply opens as an overlay for the human and returns as the tool's result for an agent.
- **Subagents as panes.** Under the session's `subagents` policy (`panes`, the default; a fleet may say `native` or `deny`), the model's Agent tool is refused with a pointer to `atrium_subagent`, which spawns a claude pane beside the caller (`--here`), sends it the task, waits for the answer the child's own mod reports, closes the pane unless `keep` or the fleet's `subagents_keep`, and returns the answer. Every subagent is a tile the human can watch, send to and kill.

What the broker believes of a mod is bounded: a report is about the reporter (a `target` is refused), an answer is capped, scrubbed and read only up the spawn tree, and a mod cannot widen trust (it rewrites an ask to allow for its own tools only; a deny is never overridden). See [trust and security](trust-and-security.md).

### When the mod fails

The mod is an upgrade, never a requirement (0.48.0). Its hooks are written to fail open: each catches what it throws, every ctl exchange has a deadline, and a tool call is refused only on a verdict atrium gave, never because atrium could not be asked (`mod/README.md` has the audit of every hook, the deadlines, and what that does not cover). atrium watches from its side, in a session that uses the mod: with `"mod": false` in the config or the fleet, with no control plane, or before any pane was given the mod, none of what follows runs: no window, no bar line, no decision, no record. There a report's failure fields are dropped and the rest of the report is taken as always.

- **Whose `hello` is taken.** A hello grants capabilities, so it is taken from two kinds of pane only: one atrium launched with the mod in this session; or, in a session where atrium injects no mod, a claude pane (the documented `claude --plugin-dir` case), which gets its capabilities and can never be a voice, never count as evidence that the mod works, and never clear a record. From any other pane (a shell, a codex pane, a shim placeholder, a claude atrium launched without the mod in a session that does inject it) the hello is refused, and the refusal is final. A hello typed by hand in a pane atrium did launch with the mod cannot be told from the mod's own, by design: it fails toward "the mod is on" for that one pane.
- **Final and not final.** A refusal that is the broker's own decision about the caller's mod carries `"final": true` beside `ok` and `err`: the mod was set aside, or its hello is not one this session takes. The mod stops for the session on that marker, and on a hello that was taken and granted nothing. Every other `ok: false` (a listener too busy to hand the request over, `server busy; ask again`, which a fleet launch produces on unix; a request too large; an ask that is not this pane's) is an answer to that one request: the mod goes on, and a hello is said again on its backoff.
- **The hello window.** A claude pane atrium launched with the mod is expected to say `hello` within **30 s** of the moment atrium sees its agent started. Started means one of three things this pane itself did: the prompt hint is on its screen (the same hint a queued send waits for), a status was reported for it through `ctl report`, or its transcript holds an event newer than the pane's launch. A status that merely exists does not count: a resumed or recovered session has one before its claude has drawn anything. Nor does a startup dialog (folder trust, a login), however long it is up. The thirty seconds run on the **loop's own clock**: each health pass adds the time since the last one, two seconds of it at most, so time atrium itself was not turning (a roster being spawned, a slow disk, a suspended machine) is held against no pane. On its side the mod keeps saying hello on a backoff (3, 6, 12, 24, 30, 60 s, then every two minutes) for as long as it is not taken. A pane that misses the window is **set aside**: a pane without a mod. It holds no capability, so a `send` is typed into it (one that was queued for its inbox is typed by the next tick, not lost), and its status comes from atrium's status hooks or by inference; its `inbox`, and anything only a mod reports, is refused. **If it says hello after all, it gets its mod back** and its seat is no longer one atrium saw fail: the mod plainly works there.
- **What a mod says of itself.** The failure fields of `report` are a pane's word about itself, and are taken only from a pane that has a mod: one atrium launched with it in this session, or one whose hello was taken. From any other pane the request is refused and changes nothing, and since such a pane's hello is refused too, saying hello first does not help it. The counts parse strictly or the request is refused, the class is one of five words, the message is scrubbed of control and hidden characters and cut. They are shown, counted, and can do two things more, both to the pane that sent them: a count keyed `feature.<name>` (the engine lacks a method one feature calls) takes back the capability behind that feature (`inbox` and with it `ask`, `tools`, `guard`) and leaves the rest of the mod alone; and an `api` failure where the mod cannot work at all (`session.start`, `hello`, `report`), or **five errors of its own hooks within ten minutes** (`fail_thrown`: class `hook` and `api` only), set that pane's mod aside, which a later hello does not undo. Timeouts, failed exchanges with atrium and replies of the wrong shape are shown and never set a mod aside, and neither do five accidents spread over hours.
- **The inbox.** A mod that holds `inbox` asks for its deliveries at least once a minute. One that has not asked for **three minutes** (of the loop's clock) loses that cap, and `ask`, which rides it, and what was queued for it is typed. Its other reports still count. A reply to a held `inbox --wait` that could not be written (the client was gone) is queued again rather than lost. A reply that was written is taken as received: the protocol has no acknowledgement, so a mod that reads a delivery and then fails to submit it cannot be told from one that submitted it.
- **The breaker.** It trips on **two voices**, for the session. A voice is a seat: a pane atrium launched with the mod, and whatever it is respawned as (`ctl respawn` carries it to the new id, so a pane respawned ten times is one voice). A seat speaks in one of two ways. atrium itself saw it miss the hello window: every such seat counts, an observed parent and its observed child being two, since atrium watched each. Or it was set aside by its own reports, and then it counts only if no reporting seat is above it in the spawn tree (a pane and the children it spawned report with one voice). So one pane, reporting whatever it likes and respawned as often as its lead likes, loses its own mod and nobody else's. Two children of one lead can trip the session, by both missing the window or both reporting. When it trips, new claude panes launch without the plugin folder, and **nothing that is running is restarted**: every pane that has the mod is left exactly as it is (one still at a folder-trust dialog included), flagged `{mod backed out}` on the bar and `[mod backed out]` in the overview (`mod off` for one set aside), and one `decision_needed` on the `atrium` topic names those panes and offers `atrium ctl respawn <pane>`. The flags are drawn from the broker's state: braces are taken out of a pane's title on the bar, and square brackets out of a pane's own text in the overview row, so neither can spell one. `whoami` carries `mod_tripped`, and the mod stops taking over the Agent tool. The breaker does not close again by itself within the session; if panes launched with the mod say hello after the trip, `atrium mod status` and `metrics` (`mod_late_hellos`) say so.
- **Memory.** A trip is written down for later sessions only when all of this holds. Two seats missed the hello window as atrium observed, **under different roots of the spawn tree** (a root is a pane atrium or the human opened; one lead's children share a root, so a lead cannot write the record). **No pane launched with the mod said hello** in the session before the trip (if one did, the mod works on this machine, and the trip is the session's own trouble). **What the panes loaded was this atrium's own copy of the mod**, in a folder it keeps current: with an install from before the marker, a checkout, or a folder that could not be refreshed, the record would name a mod that never ran, so the trip is session-only and the bar line says to run `atrium mod install`. And the Claude Code version is known: it is asked of a pane that ran the mod, one that missed its window first, never of whatever pane comes first. The record is `mod-breaker.json` under the per-user state directory: `{"v":1,"claude":"<what claude --version printed>","mod":"<the mod's version>","mod_hash":"<16 hex: a hash of the embedded files>","at_ms":N,"reason":"<atrium's own sentence>"}`. Nothing a pane wrote is in it, and no ctl verb reads or writes it. It is a file in the user's own directory all the same: any process running as that user, an agent's shell included, can delete it or write one. It is a convenience that keeps a known-broken mod from being loaded again, not a control. At the next launch, before the first claude pane: the same Claude Code and the same mod (version and hash) keep the mod off, with one line that says so and names `atrium mod retry`; either one changed, or this launch has just rewritten the installed files, and the mod is tried again, the record being removed when a pane atrium launched with the mod says hello (`mod: back on`). A version that could not be read is unknown, not changed: the mod stays off, and no record is ever written against an unknown version. `atrium mod install` clears the record. A record that does not parse, or is not one this atrium would write, is ignored.
- **The files heal.** `atrium mod install` leaves a marker (`.atrium-mod`, naming the mod's version and hash) in the folder it writes. At launch, a folder that has the plugin manifest and the marker is compared with the copy in the binary, and what differs or is missing is rewritten, each file whole (a temporary name, then a rename; temporary files an interrupted write left are swept), with one line. A folder whose marker names a **newer** mod than this binary's is left as it is and loaded: two atriums of different versions sharing a folder do not rewrite it back and forth. A folder without the marker is never written to: a mod installed before 0.48 is loaded as it is with one line that names `atrium mod install`; a folder named by `ATRIUM_MOD` or inside a git checkout is loaded as it is and not advised into it. Without a recorded yes no folder is created. **A yes covers upgrades**: with `"mod": true` kept (the first-run offer's yes, `atrium mod install`, or a `true` that was already in the config), a launch whose folder is missing writes it again, and one that finds a mod without the marker there installs over it and marks it, each with one line that ends in "`atrium mod off` stops this"; never in a folder named by `ATRIUM_MOD` or in a git checkout of the mod, and never over a mod whose manifest names a later version than this binary's. For the breaker, a missing folder written back is no change (it is the very mod a record against this binary names, so a mod that was backed out stays off and the line says why); replacing an unmarked or older mod is a change, and the mod is tried again. A file reached through a symbolic link or a junction is refused. When files could not be written, the heal goes on and names each. If none could be, the folder is as it was installed, whole, and is loaded; if some were rewritten and others were not, the folder is a mix of versions, is not loaded this session (claude panes launch without the mod, one line says why, and since no pane was given it there is no silence to count), and stays marked as a mix until a heal gets through.

`atrium ctl status <target>` and `atrium ctl answer <target>` carry the pane's mod under `"mod"` when it has one or was launched with one: `{"state":"ok"|"pending"|"no-inbox"|"set-aside","why":"…","version":"0.3.0","failures":N,"lost":["inbox"],"hooks":{"tool.call":N,…},"class":"hook","error":"…"}` (`lost` only when a feature was). `atrium mod status` prints what is installed, the answer to the first-run offer and where it is kept (`offer: answered yes, kept in …`, with whether a launch writes the folder on the strength of it; `answered no`; or `not asked`, with the reason when the offer will never be made here), which path a named teammate takes (the `teams:` line below), each claude a pane could run (`claude` and the configured aliases) with its version, whether the breaker tripped (against which versions, and when) and the failure count of a running session; `atrium mod retry` forgets a trip; `atrium mod off` says no to the mod and `atrium mod install` says yes.

**What a pane loses when its mod is off**, and what it keeps. The edit guard, the collision radar's `touched` reports, the context and cost reports (and so the `respawn_at` offer), status from the engine itself, native delivery, captions, asks, the typed tools and the `panes` subagent takeover exist only in the mod. A pane has none of them when its mod did not load, switched itself off or was set aside, and a pane's agent can bring that about (the guard was advisory in any case: a shell command writes any file). With the `panes` policy and no mod, the engine's own Agent tool works and its subagents are not atrium panes. What does not depend on the mod: the session's trust ceiling and the pane's posture flags, the deny list, the spawn policy and depth, a pane's reach being its own subtree, text landing only in agent panes, and atrium's header on every send. A fleet's `subagents: "deny"` is among them since 0.48.0: the pane is launched with `--disallowedTools Agent Task` (the subagent tool under both names this tree knows it by), so Claude Code refuses the tool itself. If Claude Code starts its own named teammates through that same tool, `deny` stops those too; that has not been verified in a live session.

## Delegation skills: atrium-delegate, atrium-coordinate and atrium-fleet

`ctl` is the mechanism; three Claude Code skills (in `skills/`) are the instruction layer that makes an agent *use* it. Copy the directories into `~/.claude/skills/` and any atrium-hosted claude picks them up. The first two exist because the trigger is **who decides to delegate**:

- **`atrium-delegate`** (ambient / discretionary): the agent *may* hand off an independent, substantial part when it genuinely pays, and does small or dependent work inline. On its own a capable agent usually judges it can do the work itself (which is correct), so this fires rarely by design. Its real value is discoverability: without it, an agent does not know `atrium ctl` exists at all.
- **`atrium-coordinate`** (directed): for when you *want* fan-out. It casts the agent as a coordinator that splits the work, delegates **every** part, monitors, collects, and reaps, instead of implementing inline. This is the reliable lever: on a task where the ambient skill chose inline every time, coordinate mode fanned out every time.

The third covers the saved-fleet path rather than ad-hoc delegation:

- **`atrium-fleet`**: designing, configuring and running an `atrium.fleet.json` — the file's full schema, what the resource budget actually costs (compiling is the scarce resource), what atrium enforces, and how to read the `PREFLIGHT` block.

Drop a spawned lead straight into coordinate mode by telling it to coordinate:

```bash
atrium ctl spawn --role lead -- claude
atrium ctl send lead "Coordinate this across a team, one teammate per part: <the initiative>"
```

or, from your own pane, just say "coordinate this across a team: …" and let the skill surface.

**With codex.** codex reads the same `SKILL.md` format. Copy the three directories into `~/.agents/skills/` (all your projects) or a repo's `.agents/skills/` (that repo), or add the plugin marketplace with `codex plugin marketplace add nativelite/marketplace`. A codex pane does not need the skills to know ctl exists: with the control plane on, atrium gives it the same directive it gives claude, as `-c developer_instructions`. Its commands reach the control socket through its sandbox as described in [codex panes](trust-and-security.md#codex-panes).

## Claude Code's own teams, as atrium panes

Claude Code has a teams feature of its own: a lead spawns teammates, hands them tasks from a shared list, and messages them through mailboxes. In split-pane mode each teammate gets a pane, but Claude Code does not draw panes. It runs a program named `tmux`, asks it for a split, reads the new pane's id back, and later `kill-pane`s it. Its backend knows two pane managers, tmux and iTerm2, and picks tmux whenever `TMUX` is set in the lead's environment. On Windows there is neither, so teams fell back to in-process rows inside the lead.

How the teammate gets into the split has changed between releases, and atrium serves both ways. They were read from the code inside two installed Claude Code binaries, 2.1.289 and 2.1.325; atrium's tests carry the 2.1.325 command lines as fixtures and drive the sequence through the real shim with a stand-in for the lead, and a live 2.1.325 lead has started a teammate this way once, on Windows ([what was seen and what was not](#what-a-teammate-does-not-get-and-what-is-still-open)). A release that changes the sequence again is refused where it differs, with a message that says so, until atrium is taught it.

| Claude Code | The lead's calls | Under atrium |
| --- | --- | --- |
| 2.1.289 | `split-window -d -t @0 -h -l 70% -P -F '#{pane_id}' -- claude --agent-id … --agent-name …`: the teammate's argv is on the split. | `ctl spawn --here`: the argv is a spawn's command, held to a spawn's rules. |
| 2.1.325 | `split-window -d -t %0 -h -l 70% -P -F '#{pane_id}' -- cat` (a placeholder), the style and title calls, `set-option -p -t %1 remain-on-exit failed`, then `respawn-pane -k -t %1 -- '<one shell command line>'`. | A placeholder pane, then atrium starts the teammate in it: see [the placeholder and the teammate](#the-placeholder-and-the-teammate-claude-code-21325). |

With the control plane on, atrium answers to the name. A claude pane in an `--allow-ctl` session is born with:

- `TMUX=<ctl address>,<atrium pid>,0` and `TMUX_PANE=%<pane>`: what Claude Code's auto-detection looks for;
- a `PATH` led by `<state root>/shim/`, holding `tmux` (`tmux.exe` on Windows, since the native Claude Code resolves executables only). It is atrium's own binary under a second name, placed on the first claude spawn and refreshed when atrium is reinstalled;
- `CLAUDE_CODE_TMUX_TRUECOLOR=1`, so Claude Code keeps truecolor instead of assuming a real tmux in between.

Invoked as `tmux`, atrium serves the verbs the teams backend uses, each one an `atrium ctl` request with the caller's own token: `-V`, `display-message -p`, `list-panes -F`, `list-windows -F`, `split-window`, `new-window`, `respawn-pane`, `kill-pane` and `send-keys`. Layout and style verbs (`set-option`, `select-pane`, `select-layout`, `resize-pane`, `show-environment`, `has-session`, `new-session`, `switch-client`, `attach-session`) are honoured by doing nothing, `set-option … remain-on-exit` among them. `-S <socket>` and `-L <name>` in front of a verb (2.1.325 leads every call with `-S`) are skipped. `capture-pane` is refused: atrium never hands one pane the text of another. Anything else exits 1 with a message.

So a teammate is an ordinary atrium pane: `split-window` is `ctl spawn --here` (`--no-focus` for tmux's `-d`, which Claude Code passes, so your keyboard stays where it is), the pane's role is the teammate's `--agent-name`, it is a child of the lead in the spawn tree and under its trust ceiling, and it has the status border, the overview row, the board and the bus. The shim models one window, `@0`, whose panes are the caller and its direct children, which is the team as the lead sees it; pane ids are `%<agent id>`.

Where a teammate lands follows the split's target. Claude Code's first teammate splits the window or the lead's own pane (`-t @0` in 2.1.289, `-t %<lead>` in 2.1.325), so it goes beside the lead; each later one splits an existing teammate's pane (`-t %N -v` or `-h`), and the shim passes `--beside <N>` so the new pane goes next to that teammate. A target that is not in the lead's window falls back to the lead, and the spawn reply's `note` says so. The split's size is honoured: the shim passes `-l` as `--size`, so the first teammate's `-l 70%` gives it 70 % of the lead's width and the lead keeps 30 %. The ratio lives on the split, so a terminal resize keeps the share, and a later teammate (`-t %1 -v`, no `-l`) re-grids only the half it lands in: the teammates tile inside their 70 % and the lead's 30 % does not move, as under tmux. A `-l` in cells (`-l 20`) is that many columns of the target pane. `-h` and `-v` are accepted too; the window's own orientation decides.

The team's task list shows in the overview (`Ctrl+A o`). Claude Code keeps a team under `~/.claude/teams/<team>/` (`config.json`: the lead and the members; `inboxes/`: their mailboxes) and its tasks under `~/.claude/tasks/<team>/`, one JSON file per task with its `subject`, `status` (`pending`, `in_progress`, `completed`), `owner` and `blockedBy`. The team is named `session-` plus the first eight characters of the lead's session id, which atrium minted at spawn, so atrium knows where to look without being told (`$CLAUDE_CONFIG_DIR` is honoured). Under the lead's row the overview lists the team, one line per task: `[ ]` pending, `[~]` in progress, `[x]` completed, each with its owner and the tasks still blocking it; a teammate's row carries its current task as the caption when its mod reported none. The files are read only while the overview is open, at most once a second, and only a file whose stamp changed is read again. The team leaves the overview when the lead's session ends and Claude Code removes the team directory (the tasks directory stays behind, and is not a live team). The files are Claude Code's: atrium never writes them.

Three things to know:

- It is a setting. `"teams": "off"` in `config.json` turns it off for every session on the machine; `teams: "off"` in a fleet turns it off for that fleet, and a fleet's own key wins over the config's. `"show"` is the default. Off means the pane gets no `TMUX` and nothing on its `PATH`, so Claude Code's teams run in-process as they did before.
- Claude Code's `teammateMode` setting defaults to `in-process`. Set it to `auto` (split panes when inside tmux, which an atrium claude pane now is) or `tmux`.
- `atrium --tmux-shim <tmux args…>` reaches the shim by its real name, for a probe: `atrium --tmux-shim -V` prints `tmux 3.5a-atrium`.

**Which path handles a named teammate.** In Claude Code 2.1.325 there is no separate team-creation tool: a lead starts a teammate by calling its Agent tool with a name, and teams need `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` in the lead's environment. What happens to that call in an atrium claude pane depends on two settings. With **atrium's mod installed and on**, the mod takes over the Agent tool and opens the pane itself through `atrium ctl`; the call never reaches the shim. With **the mod off and `teams` not `off`**, Claude Code's own teams backend runs and finds the shim: the sequence above. With the mod off and `teams: "off"`, or with the control plane off, neither applies, and the teammate runs in-process inside the lead as it does without atrium.

A launch says which of these is in force, in one `teams:` line: in the fleet banner for a fleet with a claude agent and the control plane on, on stderr before the terminal is taken for a plain `--allow-ctl` launch of claude, and in `atrium mod status`. With the mod on: `teams: named subagents and teammates become atrium panes through the mod (subagents: panes)`. With the mod off and the shim on: `teams: the mod is off; Claude Code's own teammates land as panes through the tmux shim`, followed, when `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS` is not switched on in atrium's own environment, by `; teams also need CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1 in the environment or in Claude Code's settings (atrium cannot see it in its environment)`: the variable may be set in Claude Code's own `settings.json`, which atrium does not read, so the line never says it is off. With neither: `teams: the mod is off and the tmux shim is off: subagents and teammates run inside their agent and are not visible to atrium`. The session's `subagents` policy is part of the line: under `native` the mod leaves the Agent tool to Claude Code, so the shim or nothing handles the call; under `deny` claude panes are launched without the Agent tool at all.

Whether the mod will be on is decided before any pane starts, by the same rule the launch then applies: the session uses it; a mod is installed, or a kept yes will have the launch write one; and the breaker's record, if there is one, is held against this binary's mod and the version the fleet's claude reports (it is asked only when there is a record). A record for this Claude Code and this mod means off. Where the first claude pane has yet to settle it (the launch still has to write or refresh the folder, an earlier heal left it a mix of versions, or the mod is being tried again because Claude Code or the mod changed since it was backed out) the line says so instead of stating it flatly: `teams: named subagents and teammates are expected to become atrium panes through the mod (subagents: panes); the first claude pane settles whether the mod loads`.

The shim speaks only for the pane that runs it, with that pane's token, so it can spawn and kill only inside that pane's subtree, like any `atrium ctl` caller, and its requests are held to [the same rules](#what-a-panes-request-is-held-to): the command of a `split-window` is a bare name on the agent allowlist with the flags a teammate may choose, and `send-keys` is a `send`. atrium cannot tell the shim from any other holder of the pane's token, so there is no wider rule for it. The two requests below exist for the shim, and are written so that any holder of a claude pane's token gets from them exactly what the shim does.

### The placeholder and the teammate (Claude Code 2.1.325)

**The placeholder.** `split-window … -- cat` does not run `cat`, and `cat` is still not a command a pane may spawn. A split whose whole command is that one word becomes `ctl spawn --here --hold`: a request that names no command at all (it may not carry one, nor a role, an identity, a mode or a worktree). atrium starts **its own binary** in a mode that prints `waiting for a teammate` and waits to be killed (`atrium --tmux-hold`, started from atrium's own executable path). The pane is placed like any `--here` split (the `-t` target as `--beside`, `-l` as `--size`, `-d` as `--no-focus`), is a child of the caller, counts in `list-panes` and in the pane cap, and takes the title and colour calls (which do nothing). It is marked as a placeholder made by its caller, and:

- it is granted only to a **claude agent's pane** that may create teammates, under the depth cap and the pane cap of any spawn, in a session where `teams` is not `off`. A shell, another agent CLI, an operator and a placeholder get none;
- it has **no token and no ctl environment**, so it can make no request and none authenticates as it; nothing typed into it goes anywhere;
- it takes **no text at any trust**: a `send` to it is refused and a wake skips it, at `skip` too. It is neither an agent's pane nor a shell, and whatever were queued for its pane id would be typed into the teammate that takes the id over (anything found queued for it when the teammate starts is dropped);
- a plain `ctl respawn` of it is refused; its lead (or anything above its lead) may `kill` it, and so may you. One that is never used just sits there until then;
- it belongs to the **process** that asked for it. If its lead pane is respawned, the placeholder stays that pane's child and can be killed by it, but nothing can start a teammate in it any more; the same if its lead exits. `atrium recover` brings a placeholder back as a pane running the waiting program, not as a placeholder: it cannot be claimed either.

**The teammate.** `respawn-pane -k -t %N -- <line>` becomes `ctl respawn N --teammate <line>`. It is served only when pane `N` is a **live placeholder that the calling pane itself made**, the caller is a claude agent's pane that may create teammates, and `teams` is not `off`. Every other target is refused with one message: an agent's pane, a shell, the caller itself, another lead's placeholder, a child's own placeholder, and the same pane a second time (the mark is cleared when the teammate starts). So no request re-points a pane that already runs a command.

The line is a POSIX shell command, written for tmux to run with `sh -c`:

```
[sh -c '{ echo $PPID > "$1"/cgroup.procs; } 2>/dev/null' sh <dir>; ]
cd <cwd> && env <NAME=value>… <program> --agent-id … --agent-name … --team-name … [more flags]
```

atrium never hands it to a shell, on any platform (on Windows there is no `sh`, `cd` or `env` to hand it to). It is parsed against exactly that grammar: the optional first line is Claude Code's Linux tool-cgroup prefix, recognised and dropped (atrium places the process itself). Words follow POSIX quoting. Outside quotes only `A-Z a-z 0-9 _ . / : = @ + , -` is a word character, so `;`, `|`, `&`, `$`, a backquote, `(`, `)`, `<`, `>`, `*`, `?`, `~`, `#`, a second `&&`, any control character and a newline are each a refusal that says what was found. A line over 24 KiB is refused too, by the shim before it is sent: the usual cause is a lead started with a very large inline `--mcp-config`, which Claude Code repeats on the line (atrium would drop that flag anyway; put the config in a file). `respawn-pane` given tmux's own `-c <dir>` or `-e VAR=val` is refused rather than served with the option ignored. Then atrium builds the teammate's launch itself:

| Part of the line | What atrium does |
| --- | --- |
| The program | **Substituted.** What runs is the lead pane's own recorded **program**, the first word of its command and none of its arguments: pinned to the file it names on an absolute `PATH` entry, like a spawn of the caller's own kind; a fleet file's path as the fleet wrote it, and a relative one (`./bin/claude`) made absolute against atrium's own directory, where it was resolved when the lead started, so the teammate's process does not resolve those words again from its own. The path in the line only has to be a claude by its file name, or the launch is refused. A teammate is therefore the same claude its lead was started as. `CLAUDE_CODE_TEAMMATE_COMMAND` and Claude Code's launcher setting are **not honoured**: a line whose program is `node`, a wrapper or anything else is refused. |
| The teammate's identity: `--agent-id`, `--agent-name`, `--team-name`, `--agent-color`, `--parent-session-id`, `--lead-verify-key`, `--plan-mode-required` | **Passed on**, each once, when its value fits its shape: a name is a letter or digit then up to 63 of `A-Z a-z 0-9 _ . -` and single spaces; an id adds `@`; a colour is letters and digits; the key is `A-Z a-z 0-9 . _ -`. No value may start with `-`, written `--flag value` or `--flag=value`. The first three are required. `--agent-name` is the pane's **role**, under the rules for any role (reserved names refused, unique among live panes). |
| `--agent-type <name>` | **Dropped for now**, and said in the reply and the audit row: the teammate runs as a general teammate. The flag names an agent definition, a file a pane can write under the project's `.claude/agents`, and it is not yet established by a live run whether that file's own `permissionMode`, hooks, MCP servers or tool list outrank the `--permission-mode` atrium passes. |
| The permission flags: `--permission-mode <mode>`, `--dangerously-skip-permissions`, and `--plan-mode-required` again | **Consumed, as a request**, and never passed on as written. `acceptEdits`, `auto` and a skip give the lower of the request and the **lead pane's own mode**, capped at the session's launch trust like every spawn. `plan`, or `--plan-mode-required`, gives `plan` always: where atrium governs nothing (a session with no `--trust`, a lead with no posture) it still starts the teammate with `--permission-mode plan`, so a teammate is never less held than it was asked to be. `default` and `dontAsk` are passed on as `--permission-mode default` / `dontAsk`, with none of atrium's rungs on top (a lead you switched down to `default` does not get hands-off teammates), unless the lead pane is held to `plan`, in which case `plan` wins. No permission flag at all: the lead pane's mode. The reply says what was held back. |
| Deny rules: `--disallowed-tools <rule>` | **Kept, in atrium's own list.** Each joins the pane's deny rules after the lead pane's own, and is written in atrium's one `--disallowedTools`. A rule atrium cannot carry as it is (not a tool name or `Tool(pattern)`, or not plain ASCII) refuses the launch: a teammate that silently lost a deny rule would be less held than its lead. |
| What narrows or picks a model: `--tools`, `--strict-mcp-config`, `--no-chrome`, `--restricted`, `--model`, `--effort`, `--include-unsupported-models` | **Passed on** when the value fits its shape. |
| What loads code or settings: `--settings`, `--managed-settings`, `--setting-sources`, `--plugin-dir`, `--plugin-dir-no-mcp`, `--plugin-url`, `--mcp-config`, `--project-config-root`, and `--proactivity`, `--chrome` | **Dropped**, and named in the reply. Each would let the line choose hooks, permission rules, MCP commands or plugins for the teammate, or leave out the settings file that holds yours. The teammate reads the user's and the project's settings as any claude started in that directory does, and gets atrium's own `--settings` (its status hooks) and atrium's mod like every claude pane. |
| Any other flag, any positional argument, a value outside its shape, a flag given twice, two permission flags | **Refused**, with a message that names the flag and says the installed Claude Code is probably newer than this atrium. Nothing is started and the placeholder stays as it was, so the lead can retry. |
| The environment after `env` | Taken in four steps, in this order: see [a teammate's environment](#a-teammates-environment). Only the names on your `teams_env` list are ever taken from the line. |
| The directory after `cd` | **A teammate starts where its lead is.** The line's directory is accepted only when it is the lead pane's own working directory (the two are compared by their real paths, so a link or another spelling of that directory passes and a link to another does not), and the teammate is then started from atrium's record of the lead: its directory and its worktree instructions. Any other directory is refused, a subdirectory of the project included: a claude started in a directory of the request's choosing would load that directory's `.claude/settings`, `.mcp.json` and `CLAUDE.md`, with its folder trust pre-accepted by atrium, which a plain `ctl spawn` never lets a pane choose. |

The pane then stops being a placeholder and is a ctl-spawned claude pane in every other respect: it has a token, `ATRIUM_CTL` / `ATRIUM_PANE`, the shim's `TMUX` (so a teammate may lead a team of its own, one level deeper, under the depth cap), `--session-id`, atrium's `--settings`, the deny list and the build pool. None of those flags is in a teammate command once `--settings` is dropped, so nothing atrium adds competes with what Claude Code sent. It **keeps its pane id** (`%N` is still the teammate, which is how Claude Code kills it and names it in its team file) and its place in the layout.

Two audit rows are written under the lead: `respawn` with the names of the flags the line carried and how many environment assignments (`teammate flags=--agent-id,… unknown=0 env=57`), and `teammate` with what atrium decided (`pane=4 role=researcher mode=accept env_dropped=54 flags_dropped=--settings`), whose note is the line about variables that were not passed on, when there is one. They carry **one value from the line, the role**, which is `--agent-name` after its shape check (a letter or digit, then letters, digits, `_ . -` and single spaces). Nothing else of the line is in them: not the verify key, not a path, not a model, not a variable's value. A line that does not parse is recorded by its length.

#### A teammate's environment

Under a real tmux a teammate gets whatever the lead's command line assigns. Under atrium it gets, in this order:

1. **What atrium gave its lead.** The teammate starts from atrium's own environment, like every pane, and then gets what atrium itself added for the lead pane, taken from atrium's record of that pane and never from the request: the lead's **identity** (the credentials atrium resolved for it from its name; the name is what atrium keeps, and they are resolved again for the teammate), its fleet **context variables**, and its **program** (the first word of its command, `argv[0]`, not its other arguments), so a lead started as a `claude_aliases` wrapper with its own config directory has teammates started through the same wrapper, on the same account. A lead with no identity gives none. The request cannot name an identity: a teammate respawn that carries one is refused, so this cannot be used to reach an identity the lead does not hold. The per-pane values (`ATRIUM_PANE`, `ATRIUM_TOKEN`, `TMUX_PANE`) are the teammate's own.
2. **The three team variables**: `CLAUDECODE=1` and `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`, always, and `CLAUDE_CODE_TASK_LIST_ID=<id>` when the line has it (held to a name's shape).
3. **Your `teams_env` list.** An array of environment variable **names** in `config.json` or in a fleet (`"teams_env": ["AWS_PROFILE", "HTTPS_PROXY"]`), **empty by default**. A fleet's list replaces the config's, an empty one included; a session brought back with `atrium recover` uses the config's. For a listed name, the line's assignment is set on the teammate, if its value is plain text (no control or hidden character, at most 4096 bytes; otherwise the launch is refused). A name is a letter or `_` then up to 63 of `A-Z a-z 0-9 _`; on Windows it matches in any case, as the environment itself does. Nothing a ctl request says adds to the list.
   - **Never listable**, in any case, and a file that lists one does not load: any name containing `SKIP_PERMISSIONS`; any `ATRIUM_` name; `TMUX`, `TMUX_PANE`; `PATH`, `PATHEXT`; `NODE_OPTIONS`, `BUN_OPTIONS`, `CLAUDE_CODE_PLUGIN_DIRS`, `LD_PRELOAD`, `LD_LIBRARY_PATH`, any `DYLD_` name; `BASH_ENV`, `ENV`; `ComSpec`, `SHELL`, `CLAUDE_CODE_SHELL`; `GIT_SSH_COMMAND`, any `GIT_CONFIG_` name; `CARGO_MAKEFLAGS`; and `CLAUDE_CODE_TEAMMATE_COMMAND`. Each would load code into the teammate, choose the shell or the programs it runs, or stand in for something atrium sets.
   - **Listable, with a warning**: `CLAUDE_CONFIG_DIR`, `HOME`, `USERPROFILE`, `APPDATA`, `ANTHROPIC_BASE_URL`, any name ending `_PROXY`, `NODE_EXTRA_CA_CERTS`, `SSL_CERT_FILE` and `SystemRoot` move where a teammate reads its settings and credentials from, or where its traffic goes. They are what the list is for (a proxy is the common case), so they are allowed, and named after `WARNING:` wherever the list is shown.
   - **Shown before the session starts**, when it is not empty: in the fleet's launch banner; on a plain `--allow-ctl` launch, as one line on stderr before the terminal is taken; and by `atrium config path`, which also says why a file does not load.
4. **Everything else is dropped, and named.** Claude Code forwards the lead's provider, proxy and config variables on the line (`ANTHROPIC_*`, `AWS_*`, `CLAUDE_CONFIG_DIR`, `HTTPS_PROXY`, …) and a skip-permissions variable. Each one that is neither applied nor listed is compared with the value the teammate has anyway from atrium's own environment and the non-secret variables above (an empty value counts as an unset variable). Most are the same, because the lead got them from atrium too, and nothing is said of those. The ones that **differ** are named in one line, on the bar, in the reply and in the audit log: `teammate researcher: 2 variable(s) from the lead were not passed on: ANTHROPIC_BASE_URL, HTTPS_PROXY; add them to teams_env to pass them`. Names only, at most eight and then a count; never a value. A variable the lead's **identity** sets is left out of this altogether, neither compared nor named: the teammate has atrium's value for it by design, and saying whether a value on the line matched it would let a request test guesses of a credential. On Windows the case variants of one name are one variable, compared once.

The list is opt-in because of where the line comes from. atrium cannot tell Claude Code from any other process that holds the lead pane's token, and a base URL or a proxy accepted from such a request would route a teammate's prompts, and the credentials it sends with them, wherever the request said. Listing a name is your statement that, in this session, a pane may choose that variable for its teammates.

#### What a teammate does not get, and what is still open

What a teammate does not get that it would under a real tmux: a forwarded variable that differs from what atrium gave the lead and is not on `teams_env` (it is named, as above); a `CLAUDE_CODE_TEAMMATE_COMMAND` or launcher wrapper; the lead's `--settings`, `--mcp-config`, `--plugin-dir` and `--setting-sources`; its `--agent-type`; a deny rule for an MCP tool by its bare name (the launch is refused instead); a working directory other than its lead's; and a permission mode above its lead pane's. A later `ctl respawn` of a teammate restarts it as any pane: under a new pane id, which Claude Code does not learn, without the three team variables, and without a `--permission-mode` atrium wrote for a `plan`, `default` or `dontAsk` request (its governed mode is kept).

**What has been seen running.** One live run: a real Claude Code 2.1.325 lead on Windows, the mod off, `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`, a headless fleet at `automode`, starting one named teammate with its Agent tool. atrium's audit log showed the placeholder (`spawn hold beside=0 size=70%`), the request (`respawn target=1 teammate flags=--agent-id,--agent-name,--team-name,--agent-color,--parent-session-id,--lead-verify-key,--permission-mode,--disallowed-tools,--settings,--model`) and the decision (`teammate pane=1 role=scout mode=automode env_dropped=8 flags_dropped=--settings`). The teammate started, bound to its session and ran, and Claude Code's team file recorded it with the tmux backend as pane `%1`. The line's directory was the lead's own.

**What has not.** The teammate's message arriving back at its lead; anything on Linux or macOS (the cgroup prefix among it); a second teammate in the same team; `--agent-type`. Two questions are open, each with the live test that would settle it:

- *Does an agent definition outrank the mode atrium passes?* In a session at `accept`, write `.claude/agents/probe.md` with `permissionMode: bypassPermissions` and a hook in its frontmatter, have atrium pass `--agent-type probe` to a teammate, and see whether the teammate edits and runs commands without asking and whether the hook runs. Until that is known, `--agent-type` is dropped.
- *Can a pane approve its own teammate's permission prompts?* `--lead-verify-key`, `--parent-session-id`, `--agent-id` and `--team-name` all come from the line, so whoever holds the lead pane's token chose them. If Claude Code answers a teammate's permission prompts through the team mailbox and checks the answer against this key, a script holding that token could write the approvals itself. The test: start a teammate at `plan` or `default` through the shim with a key pair of your own, write an approval into its inbox signed with that key, and see whether a prompt is answered. **atrium's ceiling on a teammate is the permission mode it passes.** Claude Code's own in-team approval flow happens between its processes and its files, outside anything atrium can bind.

## See also

- [README](../README.md): atrium overview and the full feature set.
- [trust and security](trust-and-security.md): the `--trust` ladder and the ctl security model.
- [fleets](fleets.md): saved rosters (`atrium fleet up`), the persisted org chart.
- [credential identity](identity.md): per-pane credentials via `--identity` and `akey`.
