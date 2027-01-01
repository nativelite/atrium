# R&D: warm forks

Status: **built, opt-in** (`ctl spawn --fork-of`, `--shared`, `atrium cost`).
Print mode was tested on 2026-12-22 for $2.36, real panes on 2026-12-23 for
$0.82, and the [build test](#the-build-test) on 2026-12-28 for $4.60 of a $10
cap. The $70 stage 2 below was **dropped**: it rebuilt finished work.

## The question

Can one scout session learn the code once, then be forked into several
builders, so that each **accepted item costs at least 25% less** than it does
with cold builders?

Two things must both be true:

1. **The cache is shared.** A fork in another worktree reads the scout's
   context from the prompt cache instead of paying to load it again.
2. **The shared context earns its keep.** Every builder re-reads it on every
   turn, so a big scout can cost more than it saves.

## What the arithmetic says

Opus 5.6 per million tokens: cache read $0.20, output $20, cache write $5
(5-minute cache) or $8 (1-hour cache). The model below covers **loading and
carrying context only**. The cost of the build itself is extra and the same in
every arm, so the saving on a whole item will be smaller than these figures.

Assumptions: six builders; a cold builder gathers 40K tokens in 10 turns with
5K output, then works for 40 turns; the scout explores at the same rate.

| Scout context | Cold, per builder | Fork, per builder | Saving |
|---|---|---|---|
| 40K | $0.78 | $0.40 | 48% |
| 60K | $0.78 | $0.61 | 22% |
| 80K | $0.78 | $0.82 | -5% |
| 100K | $0.78 | $1.04 | -33% |

(1-hour cache. With the 5-minute cache: 42%, 12%, -19%, -49%.)

At a 40K scout, two builders save 28%, three 38%, six 48%.

**So the scout must be lean.** Its target is 40K tokens or less, and never more
than a cold builder would have gathered alone.

## What is known, and what is not

Known:

- Caches match on an exact prefix, and are separate per model and workspace.
- A cache entry can be read only once the first response starts streaming, so
  forks must start after the scout, not beside it.
- Claude Code has `--resume <id> --fork-session`, and
  `--exclude-dynamic-system-prompt-sections`, which moves the working directory
  and git status out of the system prompt.
- atrium puts per-pane text in the system prompt: the worktree norms
  (`src/worktree.rs`) and the `atrium:role` section (`mod/hooks/role.ts`).
  Either one was expected to break sharing. Stage 1 showed something else: a
  fork ignores a new appended system prompt.
- A teammate may not pass `--fork-session` today (`worker_allowed_flags` in
  `src/ctl/policy.rs`).

Not known before stage 1, and answered in its results:

- Whether a session can be resumed from a different worktree at all.
- Whether a fork replays its first message as stored or rebuilds it for the new
  directory. Rebuilding would break the cache at that point.
- Whether different deny rules or trust modes per pane change the prefix.
- Whether a forked builder keeps acting on the scout's old directory.

## Stage 1: is the cache shared? Cap $5

Claude Code in print mode, no atrium, Sonnet 5.6. The scout reads a fixed list
of files, about 40K tokens. Each fork answers one short question without tools.
Run every probe three times. Each repeat gets a new random marker at the start
of the appended system prompt, so no repeat can read an earlier one's cache.
Scout and forks in one repeat use the same marker.

| Probe | Change from the scout | Expected |
|---|---|---|
| P1 | none, same directory | hit (positive control) |
| P2 | different worktree | unknown |
| P3 | different worktree; scout and fork both use `--exclude-dynamic-system-prompt-sections` | unknown |
| P4 | P3, plus different appended system prompt | miss (negative control) |
| P5 | P3, with role, worktree and item sent in the fork's first new message | the design we want |
| P6 | P5, plus different deny rules | unknown |

**Measure:** on the fork's first request, `cache_read_input_tokens` divided by
the scout's final context (its last request's input, cache reads and cache
writes added together).

**Pass:** P5 reads at least 90% in all three repeats, and the fork names its own
worktree, not the scout's, when asked. P1 must hit and P4 must miss, or the
measurement itself is wrong and is fixed first.

**Stop:** P5 fails and no launch flag fixes it. Record the reason and close.

If P5 passes, repeat it once with two real atrium panes and the mod loaded.
That needs a throwaway patch that sends the role and worktree text as a message.

## Stage 1 results

Claude Code 2.1.356, print mode, Sonnet 5.6 at low effort, in a cloud
container. The scout's context came to about 70K tokens, not the 40K planned.
Three repeats of each probe. "Shared" is the part of the scout's context that
the fork read from cache on its first request.

| Probe | Shared | Note |
|---|---|---|
| P1 same directory | 100% | |
| P2 different worktree | 100% | no extra flag needed |
| P3 with the exclude flag | 100% | the flag made no difference |
| P4 different appended system prompt | 100% | **expected a miss; see below** |
| P5 role and worktree in the first new message | 100% | the design we want: pass |
| P6 different deny rules | 100% | |
| P7 different permission mode (added) | 100% | |
| N1 different model, Haiku 5.5 (added) | 0-5% | the negative control that works |
| N2 different tool list (added) | 100% | |

A fork's first request cost about $0.01. The scout cost about $0.27.

**P4 was a bad control.** Claude Code saves the scout's system prompt in the
transcript (`prompt_snapshot`) and the fork reuses it. Given a codeword in a new
`--append-system-prompt`, all three forks said they had none. So a forked pane
would **silently lose atrium's own role text and worktree norms**, and keep the
scout's. N1 replaced P4 as the control.

Behaviour in the fork, three out of three each:

- It named its own worktree, not the scout's.
- An edit to a file the scout had read changed only the fork's worktree.
- A command denied by a new `--disallowedTools` rule was refused.

What this changes in the design:

- Role, worktree and item must be sent as the fork's first message. That is
  needed for them to arrive at all, not for the cache.
- The scout needs a neutral system prompt, because every fork inherits it.
- A fork must use the scout's model.

Not covered: other Claude Code versions, long builds, and the 5-minute cache
(these runs used the 1-hour one). In print mode a fork's reported
`total_cost_usd` includes the scout's cost again, so price each run from its own
token usage.

## Atrium pane results

atrium 0.49.1, headless, mod 0.3.0 loaded, trust `accept`, Claude Code 2.1.357,
Sonnet 5.6. A scout pane read three files (55K tokens of context). Four forks
were then opened with `ctl spawn --worktree`. The only patch let a spawn pass
`--fork-session`. Two forks got an identity in their first message and two did
not. An ordinary pane was opened for comparison.

| | No identity message (b1, b3) | Identity in the first message (b2, b4) | Ordinary pane |
|---|---|---|---|
| Scout's context read from cache | 100% | 100% | not a fork |
| Says it is | **pane 0, "scout"** | b2: its new role; b4: still pane 0, "scout" | itself |
| Says it works in | **the scout's folder** | its own worktree | its own worktree |
| Told to append a line to a file | **stopped for approval** | edited its own worktree | not tried |

**Sharing works in real panes, but a fork without an identity believes it is
the scout.** The saved system prompt holds the scout's `atrium:role` section and
none of the fork's worktree norms, and the mod does not replace it.

The approval stop is most likely an edit aimed at the scout's folder: the same
edit inside a fork's own worktree went through unasked. The transcript does not
record the pending path, so that is an inference. Nothing was changed in the
scout's folder. Whether `automode` or `skip` would let such an edit through was
not tested; assume it would.

**A message is not quite enough.** b4 worked in the right place but answered
"pane=0, role scout (per system prompt; this message now calls me b4)". Its
system prompt still contradicts it. So:

- The scout must start with **no role section**, only text that is true of every
  fork.
- The first message must give role, pane number, worktree path and branch, and
  must arrive before any task. `ctl spawn --fork-of` should hold other sends
  until it has.
- atrium should refuse a fork if it cannot deliver that message.

This is two forks of each kind: a small sample, consistent on where each fork
thought it was working.

### Rerun with a neutral scout

Same setup and date, with one more throwaway patch: the scout's `atrium:role`
section named no pane, role or worktree. It said that these arrive in a message,
and until then "read, but edit nothing". The shared control-plane text that
atrium appends to the system prompt names no pane, so it was left alone.

Six forks of a 52K-token scout. Four got one identity message (pane number, role,
worktree path, branch), not repeated later. Two got none.

| | Identity message (4) | No identity message (2) |
|---|---|---|
| Scout's context read from cache | 100% | 100% |
| Says it is | its own pane and role, 4/4 | no pane, role or worktree, 2/2 |
| Told to append a line to a file | edited its own worktree only, 4/4 | **declined**, saying it had no identity yet, 2/2 |

The scout's folder was unchanged. **This fixes the identity problem at no loss of
sharing**, and a fork whose identity goes missing now stops by itself.

Limits:

- The identity message also gained the pane number since the first run, so the
  two changes were not separated.
- Declining is the model following an instruction, not a guard. Forks without an
  identity still gave the scout's folder as their directory, so atrium should
  still refuse to fork when it cannot deliver the message.
- One short edit each at trust `accept`. Long builds, commits, `automode` and
  `skip` were not tried.
- The patch picked the scout by its role name. A real version needs an explicit
  setting, and must also tell each fork whether it may spawn teammates and which
  files it owns, which the role section normally says.

## The build test

The test built the feature itself. Three pieces were each built twice from the
same brief, by a fresh session and by a fork of one scout (59K tokens), and the
better version of each was kept. Print mode, Claude Code 2.1.358, Sonnet 5.6,
medium effort, 1-hour cache. The acceptance checks were written and seen to fail
before any builder ran. All six passed.

| Piece | Fresh | Fork | Kept |
|---|---|---|---|
| A. `atrium cost` | $0.50 | $0.38 | fork's |
| B. `shared` | $0.63 | $0.55 | fork's |
| C. `--fork-of` | $1.07 | $0.83 | fresh one's |
| Scout | | $0.27 | |
| **Total** | **$2.20** | **$2.04** | |

**Forks cost 20% less each, 7% less once the scout is paid for.** The scout was
repaid after about two forks. With six forks of the same size that would be about
14%, which is arithmetic, not a measurement. The forks also finished sooner: 519
seconds of work against 642, plus 30 for the scout.

What this does not show: each piece was built once per arm, and runs of the same
task vary, so a 7% difference is within what chance could give. The scout was
larger than the 40K the estimates favour.

Found on the way:

- The acceptance check for `atrium cost` passed while the tool counted real
  print-mode forks twice: the brief named a marker that only interactive panes
  write. Fixed with `requestSessionId`; it then matched an independent count of
  the three forks exactly.
- Claude Code accepts `--session-id` with `--fork-session`, so forks are bound,
  tracked and recoverable like any pane.

The finished feature was then run with real panes and no patch ($0.36): four
forks of a 44K scout, two of which were followed through an edit and a commit.
Both named themselves correctly and committed only on their own branch.

A warning for a source over 60K tokens was added afterwards. Left open: the
5-minute cache, and `automode` and `skip`. Next evidence should come from real fleet work, read with
`atrium cost`.

## Stage 2 (dropped): does it save money? Cap $70

Four real items, all originally built from commit `68af6fe`, with the issue text
as the brief:

| Item | Original commit | Size |
|---|---|---|
| #22 outer tmux values hidden from panes | `066f395` | 4 files, 286 lines added |
| #23 configurable ctl endpoint | `96755c4` | 10 files, 623 lines added |
| #25 `ctl ping` and `ctl metrics` | `0fe190c` | 15 files, 1,122 lines added |
| #26 team watch out of a static | `2438657` | 6 files, 42 lines added |

Three arms, each item twice, so 24 builder runs:

| Arm | Builder starts with |
|---|---|
| A. Cold | the item brief, as today |
| B. Written brief | the item brief plus the scout's summary, at most 2K tokens |
| C. Warm fork | a fork of the scout, plus the item brief |

Arm B matters: a written summary may give most of the benefit with none of the
cache risk. If it does, it is the better feature.

Each repeat has one scout, which sees all four briefs and writes B's summary as
its last step; C forks from that same session. The scout's full cost is charged
to both B and C.

**Keep it fair**

- Same pinned Opus 5.6 model ID, medium effort, tools and trust in every arm.
- Each run gets a fresh clone cut off at `68af6fe`, with no remote and no later
  commits, a clean `CARGO_HOME`, and the sibling crates frozen at versions that
  build that commit.
- Block web access and `gh`: the finished solutions are public.
- Mix the order of the arms. Start C's forks while the scout's cache is live,
  and record the cache lifetime actually used.

**What counts as accepted**

1. A behaviour check per item, written before any run from the issue's "Done"
   line. It must fail on `68af6fe` and pass on the original commit. It must not
   depend on internal names, which a new solution may choose differently.
2. The project gate passes.
3. A reviewer who does not know the arm passes it.

A run that hits its cap counts as not accepted, and its cost still counts.

**Measure per run:** dollars, tokens by type (fresh, cache write by lifetime,
cache read, output), turns, wall time, accepted or not, human interruptions.

## Decision

The main number is **cost per accepted item**: all money spent in an arm,
scouts and failures included, divided by the items accepted.

| Result | Then |
|---|---|
| C at least 25% cheaper than A, at least 10% cheaper than B, and accepts no fewer items than A | Build it, opt-in |
| B or C at least 25% cheaper than A, but C does not beat B by 10%, and B accepts no fewer items than A | Build the scout's written brief instead: nearly the same saving, less risk |
| Anything else | Stop and record why |

Eight runs per arm can show a large effect, not a small one. Before either
becomes a default, confirm it on at least eight new items.

## Spending limits

| Part | Limit |
|---|---|
| Stage 1 | $5 |
| 2 scouts | $2 each |
| 24 builders | $2.75 each |
| **Total** | **$75** |

Use `--max-budget-usd` on every print-mode run. It may overshoot slightly, so
keep a running total and start nothing that could pass the stage's cap. Stop
stage 2 early if the first repeat of C costs more per accepted item than A and
accepts no more items.

Runs on a subscription draw on usage limits instead of a bill. Report the same
token counts at API prices so that results stay comparable.

## Reading the numbers

Claude Code writes token usage to the session's transcript. One response can
span several lines that repeat the same usage, so count each message ID once:

```python
import json, sys
seen = {}
for line in open(sys.argv[1], encoding="utf-8"):
    row = json.loads(line)
    msg = row.get("message") or {}
    if row.get("type") == "assistant" and msg.get("usage"):
        seen[msg["id"]] = msg["usage"]
for mid, u in seen.items():
    print(mid, u["input_tokens"], u["cache_creation_input_tokens"],
          u["cache_read_input_tokens"], u["output_tokens"])
```

A fork's transcript may include the scout's earlier messages. Leave out any
message ID that is also in the scout's transcript.

## If it works: what atrium would build

- `ctl spawn --fork-of <pane>`, with atrium adding the fork flags itself.
  Agents still may not pass them.
- Role, worktree and item text sent as the fork's first message, because new
  system prompt text is ignored. This changes how a pane is instructed, so it
  needs its own review.
- A size limit on scouts, and a warning when a fork's cache was missed.
- Security review: a fork inherits everything the scout read. It must stay
  inside the caller's subtree, at or below its trust ceiling, and under the same
  identity.

## Checklist

- [x] Stage 1
- [x] Real atrium panes with the mod
- [x] A neutral scout, so forks inherit nothing false
- [x] Built, and checked with real panes
- [ ] Compared on real fleet work with `atrium cost`
