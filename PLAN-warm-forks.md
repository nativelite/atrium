# R&D: warm forks

Status: proposed, nothing run. Total spending cap: **$75**.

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
  Either one should break sharing.
- A teammate may not pass `--fork-session` today (`worker_allowed_flags` in
  `src/ctl/policy.rs`).

Not known, and settled by stage 1:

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
That needs a throwaway patch that moves the role and worktree text.

## Stage 2: does it save money? Cap $70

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
- Role, worktree and item text sent after the shared prefix, not in the system
  prompt. This changes how a pane is instructed, so it needs its own review.
- A size limit on scouts, and a warning when a fork's cache was missed.
- Security review: a fork inherits everything the scout read. It must stay
  inside the caller's subtree, at or below its trust ceiling, and under the same
  identity.

## Needed before starting

- [ ] Approval of the $75 cap, and which account it runs on
- [ ] The sibling crates at versions that build `68af6fe`
- [ ] The four behaviour checks, tested against both commits
