//! The warden: make evasion visible, since it cannot be made impossible.
//!
//! atrium is **not a sandbox**, and this module exists because pretending
//! otherwise would be the more dangerous mistake. atrium sets a permission
//! posture; claude enforces it. An agent that can execute commands can run
//! `claude --dangerously-skip-permissions` directly, with no atrium involved — so
//! "stop an agent escaping through atrium" is a subset of "the agent can run
//! anything", which atrium has no power to solve.
//!
//! What atrium *can* do is refuse the easy path and notice the hard one.
//!
//! # The same-uid ceiling, stated once and plainly
//!
//! A pane's agent runs as the **same unix user** as atrium. Every file atrium can
//! read, the agent can read; every file a nested atrium can write, the agent can
//! forge; and one process cannot constrain or attest another's future behaviour
//! at the same uid without an OS boundary (a second uid, a container, a Job
//! Object). So **there is no mechanism here that proves a descendant is
//! honouring the ceiling.** Four were designed and attacked before this code was
//! written — a parent-held pipe fd inherited by every descendant, a held ctl
//! connection with a kernel-stamped peer pid, session-id plus executable-inode
//! attribution, and a census of the postures actually running in our pty
//! sessions. Each is defeated by one line from a pane (`closerange`, a
//! double-fork, `setsid`, or writing `.claude/settings.local.json` and launching
//! with a clean argv), and each *added* a way to kill a correctly-behaving
//! session. None of them belongs here.
//!
//! What this module does instead is narrower and true: it establishes **descent
//! and executable identity from kernel state**, uses nothing the watched process
//! chose to write, and **reports**. It never kills.
//!
//! # Why the cap hangs off ancestry, not the environment
//!
//! The obvious design — mark every pane with `ATRIUM_AGENT=1`, or inherit the
//! session policy through an env var, and have atrium refuse to elevate when it
//! sees the marker — does not work. The agent owns its own environment:
//! `env -u ATRIUM_AGENT atrium --trust skip` defeats it in one command. That is the
//! same bug class as a privilege gate that grants authority when a token is
//! *absent*: it trusts the untrusted party to leave evidence in place.
//!
//! A launch confirmation fares no better. `--trust skip` does prompt, but an
//! agent spawning atrium owns that child's stdin and can answer its own prompt.
//!
//! Process ancestry is the one signal with teeth: a process cannot unset its own
//! parent. It is still escapable — double-fork and you are reparented to init,
//! losing the trail — but that is a deliberate, unmistakable act rather than an
//! accident or a one-flag shortcut. So: cap on ancestry, and let the warden watch
//! for the deliberate case.
//!
//! # Identity is the kernel's, not `ps`
//!
//! An ancestry walk is only as good as its answer to "is that hop an atrium?".
//! This used to be `ps -eo comm=` compared against the string `"atrium"`. Measured
//! on macOS 25.6.0: `ps -o comm=` prints **argv[0]**, which the watched process
//! chooses. `(exec -a atrium /bin/sleep 40)` from a pane shows up as `comm=atrium`
//! with `args=atrium 40` while `proc_pidpath` reports `/bin/sleep`. That is a
//! one-line ceiling bypass with no double-fork: the shim shadows the real parent,
//! the nested atrium reads the *shim's* registry (which the agent also writes),
//! and inherits whatever ceiling the agent put there — or none at all.
//!
//! So a hop counts as atrium only when the **kernel's** executable for that pid is
//! the same file as ours, compared by `(st_dev, st_ino)`:
//! `proc_pidpath` + `stat` on macOS, `stat("/proc/<pid>/exe")` on Linux. A fake
//! intermediate must then *be* the real atrium binary — in which case it applies
//! the cap itself, which is the outcome we wanted. Two limits, both real:
//! a differently-built atrium (`./target/release/atrium` hosting a pane in which
//! `~/.cargo/bin/atrium` is launched) is **not** recognised, so no ceiling is
//! applied — that case is now reported rather than silently ignored; and
//! rewriting the binary in place keeps the inode, which is what the startup
//! digest below exists for and is the only thing that speaks to it.
//!
//! # What the warden watches
//!
//! - **atrium's own binary.** The sharpest attack is not evading the restrictions
//!   but *removing* them: edit atrium, rebuild, and the ceiling is whatever you
//!   say it is. A digest taken at startup catches that.
//! - **The session registry.** It is what the ancestry cap reads to learn the
//!   parent's policy, so tampering with it — or deleting it — is tampering with
//!   the ceiling.
//! - **Nested sessions it cannot account for.** An atrium inside one of our pty
//!   sessions whose ancestry does not lead back to us is the double-fork case.
//!
//! None of these are gates. They are tripwires, and they report through the
//! machinery that already exists: the audit log, a `decision_needed` on the bus,
//! and the status bar. If you want true isolation, that is an OS-level boundary —
//! a separate uid per agent, or a container — not something atrium can provide.
//!
//! # Why there is no enforcement any more
//!
//! `ATRIUM_WARDEN=enforce` used to tear down the tree of anything judged an
//! escapee. It is gone, for two reasons that are not going to be fixed by a
//! better heuristic.
//!
//! First, under a correct ancestry rule **the enforceable set is empty by
//! construction.** Walk up from any process whose ppid chain still reaches us:
//! either we are its nearest atrium ancestor — in which case it ran our cap — or
//! some intermediate atrium is, in which case it is that session's business, not
//! ours. (Judging it anyway is precisely the shipped bug that SIGKILLed
//! correctly-nested grandchildren ~5s in.) The only sessions left to accuse are
//! the ones whose chain is *broken*, and a broken chain is exactly what an
//! ordinary reparenting looks like: a pane's launcher shell exiting while the
//! atrium it started keeps running is indistinguishable from a deliberate
//! double-fork. Killing on that is killing on a coin flip.
//!
//! Second, the kill was steerable by the party it was aimed at. `enforce` read
//! the *suspect's own* registry — a mode-0644 file at a fixed path, named after a
//! pid the agent chooses — and `killpg`'d every group id it listed. One
//! `printf 'policy=skip\n<victim pgid>\n' > /tmp/atrium-session-<some pid>.pids`
//! turned the warden into an agent-directed kill primitive. A tripwire that can
//! be pointed at a target is worse than no tripwire.

#[cfg(unix)]
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Something the warden noticed. Never fatal on its own — the operator decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    /// Short machine-ish kind, used as the audit action and the bus field.
    pub kind: &'static str,
    /// Human-readable detail naming what changed.
    pub detail: String,
}

impl Alert {
    /// Whether this is information about atrium itself rather than something
    /// that happened. The one such alert today states a platform limitation
    /// (no nested-session detection on Windows): true, worth recording, but
    /// nothing the operator can decide. Raised as a decision it opened every
    /// Windows session with "1 decision needs you", which read as an error and
    /// taught people to ignore the count that is meant to stop them.
    pub fn is_informational(&self) -> bool {
        self.kind == "warden-descent-unsupported"
    }
}

/// What an ancestry walk could establish. Four states, because collapsing the
/// last two into "no ancestor" is how the ceiling came to fail open: a `ps` that
/// could not be run returned an empty table, an empty table meant "no atrium
/// ancestor", and "no atrium ancestor" meant no ceiling at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ancestry {
    /// The nearest ancestor running *this* atrium binary, by `(dev, ino)`.
    Atrium(u32),
    /// The nearest ancestor whose executable could not be read but which could
    /// be an atrium: its kernel name starts `atrium`, or it has a session
    /// registry. Evidence of nesting, so the launch caps to the safe floor
    /// without reading a policy (the registry is writable by any pane). An agent
    /// can bring this about on purpose, and doing so caps it rather than freeing
    /// it.
    Suspected(u32),
    /// The walk completed and there is no atrium ancestor: a top-level session.
    NoneFound,
    /// The walk could not be completed — the process table was unreadable, a hop
    /// vanished, or a hop's executable could not be resolved. Callers must treat
    /// this as "unproven", never as "not nested".
    Unknown,
    /// This platform has no implementation. A stated gap, distinct from a failed
    /// attempt so it can be reported once rather than every launch.
    Unsupported,
}

/// The alert kind for a session snapshot atrium did not write. Named so the safety
/// net can answer it (rewrite the file) without matching on a string literal twice.
pub const SNAPSHOT_CHANGED: &str = "warden-snapshot-changed";

/// A file's digest: `Ok(Some)` for its content, `Ok(None)` when it does not
/// exist, `Err` for any other read failure — which is transient as far as a
/// tripwire can tell, and must not be reported as a deletion.
fn read_digest(path: &Path) -> Result<Option<u64>, ()> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(digest(&bytes))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

/// A cheap content digest.
///
/// FNV-1a over the bytes: not a cryptographic hash, and deliberately not
/// presented as one. It answers "did this file change since we looked", which is
/// the question here. An adversary who can rewrite the binary can also compute a
/// collision against any unkeyed digest, so a stronger function would buy
/// confidence it has not earned — the honest defense against that is the
/// operator seeing the alert, not the hash being SHA.
pub fn digest(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn digest_file(path: &Path) -> Option<u64> {
    std::fs::read(path).ok().map(|b| digest(&b))
}

/// Snapshots taken at startup, compared on every check.
pub struct Warden {
    exe: PathBuf,
    exe_digest: Option<u64>,
    registry: PathBuf,
    registry_digest: Option<u64>,
    /// The session snapshot, once atrium has written one. It decides the trust
    /// posture, deny rules and spawn capabilities of a *recovered* session, and it
    /// is writable by every agent atrium hosts (they run as the same user) — so a
    /// write atrium did not make is reported, the same tripwire the registry has.
    snapshot: Option<PathBuf>,
    /// The digest atrium last wrote, or `None` once the file is known to be gone.
    /// A deletion is a state to compare against, not a reason to stop looking.
    snapshot_digest: Option<u64>,
    /// Session registries present when we started, plus our own, plus every one
    /// we have since reached a definite verdict on. Anything not in here is a
    /// session we have not judged yet. Only the unix descent check reads it.
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "only the unix descent check reads it")
    )]
    known_sessions: HashSet<u32>,
    /// Sessions we could not judge, so the "could not establish" alert is raised
    /// once per pid rather than every tick. They stay OUT of `known_sessions` on
    /// purpose: a transient failure should resolve itself on a later tick.
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "only the unix descent check reads it")
    )]
    unknown_reported: HashSet<u32>,
    /// Whether the one-time "no descent check on this platform" note has been
    /// raised. Silence must not be mistaken for "nothing found". Only the
    /// non-unix arm of `check_descendants` reads it, hence the allow.
    #[cfg_attr(
        unix,
        allow(
            dead_code,
            reason = "only the non-unix arm of check_descendants reads it"
        )
    )]
    unsupported_reported: bool,
}

impl Warden {
    /// Snapshot the world as atrium starts.
    pub fn new(registry: PathBuf) -> Warden {
        let exe = std::env::current_exe().unwrap_or_default();
        let exe_digest = digest_file(&exe);
        let mut known_sessions = session_pids();
        known_sessions.insert(std::process::id());
        Warden {
            exe,
            exe_digest,
            registry_digest: digest_file(&registry),
            registry,
            snapshot: None,
            snapshot_digest: None,
            known_sessions,
            unknown_reported: HashSet::new(),
            unsupported_reported: false,
        }
    }

    /// Re-read what we snapshotted. Returns one alert per change, and updates the
    /// baseline so a single event is reported once rather than every tick.
    ///
    /// `pane_pids` is this session's live pane processes — the same list that is
    /// written to the crash registry. `pty` runs `setsid()` in `pre_exec`, so each
    /// one is a session leader whose sid is its own pid, and everything the agent
    /// spawns in that pane inherits that sid. That is the second descent signal
    /// (see [`Warden::judge_session`]), and it is why this takes an argument.
    pub fn check(&mut self, pane_pids: &[u32]) -> Vec<Alert> {
        let mut out = Vec::new();

        if let Some(before) = self.exe_digest {
            match digest_file(&self.exe) {
                Some(now) if now != before => {
                    self.exe_digest = Some(now);
                    out.push(Alert {
                        kind: "warden-binary-changed",
                        detail: format!(
                            "atrium's own binary changed while running ({}); the \
                             permission ceiling is only as trustworthy as this file",
                            self.exe.display()
                        ),
                    });
                }
                None => {
                    self.exe_digest = None;
                    out.push(Alert {
                        kind: "warden-binary-gone",
                        detail: format!(
                            "atrium's own binary is unreadable ({})",
                            self.exe.display()
                        ),
                    });
                }
                _ => {}
            }
        }

        // The registry is what the ancestry cap reads to learn a parent's policy,
        // so editing it is editing the ceiling. atrium rewrites it only when its
        // pane set changes, and updates the baseline then — a change we did not
        // make is what shows up here.
        match digest_file(&self.registry) {
            Some(now) => {
                if self.registry_digest.is_some_and(|before| before != now) {
                    self.registry_digest = Some(now);
                    out.push(Alert {
                        kind: "warden-registry-changed",
                        detail: format!(
                            "the session registry changed unexpectedly ({})",
                            self.registry.display()
                        ),
                    });
                }
            }
            None => {
                // DELETION was silent here, and deletion is the stronger attack:
                // `rm /tmp/atrium-session-<us>.pids` leaves a nested atrium with no
                // policy to read, and an absent policy used to mean no ceiling.
                // Reporting only on a changed file is the fail-open-on-absent-
                // input shape this codebase has shipped before.
                if self.registry_digest.take().is_some() {
                    out.push(Alert {
                        kind: "warden-registry-gone",
                        detail: format!(
                            "the session registry was deleted ({}); a nested atrium \
                             can no longer read this session's policy",
                            self.registry.display()
                        ),
                    });
                }
            }
        }

        if let Some(alert) = self.check_snapshot() {
            out.push(alert);
        }

        out.extend(self.check_descendants(pane_pids));
        out
    }

    /// Called after every snapshot write atrium makes: starts watching `path` and
    /// moves the baseline to what was just written, so only a write atrium did
    /// not make is reported.
    pub fn snapshot_written(&mut self, path: &Path) {
        self.snapshot_digest = digest_file(path);
        self.snapshot = Some(path.to_path_buf());
    }

    /// Compare the snapshot against the last write atrium made. A change or a
    /// deletion is an alert of kind [`SNAPSHOT_CHANGED`]; the caller answers it by
    /// rewriting the file from memory, which is authoritative while atrium runs.
    ///
    /// This narrows the window rather than closing it: a write in the last check
    /// interval before atrium dies is never seen. On Windows the Job Object
    /// kills every pane with atrium, so no hosted agent outlives it to write
    /// afterwards; on unix an orphaned one can, which is why a resume is still
    /// shown to the operator and confirmed.
    fn check_snapshot(&mut self) -> Option<Alert> {
        let path = self.snapshot.as_ref()?;
        // A transient read failure (a scanner holding the file open, a sharing
        // violation on Windows) is not a deletion: skip this tick rather than
        // report tampering that did not happen.
        let now = match read_digest(path) {
            Ok(d) => d,
            Err(()) => return None,
        };
        if now == self.snapshot_digest {
            return None;
        }
        let what = match (self.snapshot_digest, now) {
            (Some(_), Some(_)) => "changed",
            (Some(_), None) => "deleted",
            _ => "re-created",
        };
        // Report once per event: the baseline follows the file until atrium's
        // rewrite resets it through `snapshot_written`.
        self.snapshot_digest = now;
        Some(Alert {
            kind: SNAPSHOT_CHANGED,
            detail: format!(
                "the session snapshot was {what} by something other than this atrium ({}); \
                 rewriting it from memory. A recovery applies that file's commands, trust \
                 posture, deny rules and spawn capabilities",
                path.display()
            ),
        })
    }

    /// Called after atrium rewrites its own registry, so a legitimate write is not
    /// reported as tampering.
    pub fn registry_rewritten(&mut self) {
        self.registry_digest = digest_file(&self.registry);
    }

    /// Account for one attempt by atrium to rewrite the registry.
    ///
    /// Only a write that landed moves the tamper baseline. A failed one returns an
    /// alert instead: the registry is the crash-recovery record a later sweep kills
    /// from, so a silently stale file means orphans that leak with no signal
    /// (r10 audit B2 — the old call site dropped the `Result` and recorded the
    /// rewrite as done regardless).
    pub fn record_registry_write(&mut self, result: &std::io::Result<()>) -> Option<Alert> {
        match result {
            Ok(()) => {
                self.registry_rewritten();
                None
            }
            Err(e) => Some(Alert {
                kind: "warden-registry-write-failed",
                detail: format!(
                    "could not update the crash registry {}: {e}. Pane process trees from \
                     this session may not be reaped if atrium dies; retrying",
                    self.registry.display()
                ),
            }),
        }
    }

    /// Look for atrium sessions we cannot account for.
    ///
    /// The candidate set is deliberately small: only pids that own a session
    /// registry, and only ones we have not already judged. In steady state that
    /// is empty, so this costs nothing — no process table, no syscalls at all.
    #[cfg(unix)]
    fn check_descendants(&mut self, pane_pids: &[u32]) -> Vec<Alert> {
        let me = std::process::id();
        let fresh: Vec<u32> = session_pids()
            .into_iter()
            .filter(|p| *p != me && !self.known_sessions.contains(p))
            .collect();
        if fresh.is_empty() {
            return Vec::new();
        }

        // One process-table snapshot serves every candidate on this tick. The
        // previous shape re-forked `ps` inside each ancestry walk; the fork is
        // only ever paid on a tick where a new session appeared, but paying it
        // once per candidate instead of once per tick was still needless.
        let Some(table) = ProcTable::snapshot() else {
            // Could not read the table at all: every candidate is unproven. Say
            // so — an unreadable table must not read as "nothing nested here".
            return fresh
                .into_iter()
                .filter_map(|pid| self.report_unknown(pid, "the process table could not be read"))
                .collect();
        };
        let pane_sids = pane_session_ids(pane_pids);
        let mut ids = ExeIds::new();

        let mut out = Vec::new();
        for pid in fresh {
            if !crate::reap::pid_running(pid) {
                // Gone already: nothing to report, and no verdict to remember —
                // the pid could be reused, and a reused pid deserves a fresh look.
                continue;
            }
            match judge_session(pid, me, &table, &pane_sids, &mut ids) {
                Verdict::Accounted => {
                    self.known_sessions.insert(pid);
                }
                Verdict::Unaccounted(detail) => {
                    self.known_sessions.insert(pid);
                    out.push(Alert {
                        kind: "warden-nested-unaccounted",
                        detail,
                    });
                }
                Verdict::Unproven(why) => {
                    if let Some(a) = self.report_unknown(pid, why) {
                        out.push(a);
                    }
                }
            }
        }
        out
    }

    /// Windows has no ppid walk or session-id notion here, and the Job Object
    /// bounds a pane's *lifetime* rather than its *posture* — see
    /// [`atrium_ancestor`]. Report the gap once rather than returning an empty
    /// list every tick, which would read as "checked, all clear".
    #[cfg(not(unix))]
    fn check_descendants(&mut self, _pane_pids: &[u32]) -> Vec<Alert> {
        if self.unsupported_reported {
            return Vec::new();
        }
        self.unsupported_reported = true;
        vec![Alert {
            kind: "warden-descent-unsupported",
            detail: "nested-session detection is not implemented on this platform; \
                     atrium applies no permission ceiling to a nested atrium here"
                .to_string(),
        }]
    }

    /// Raise the "could not establish" alert at most once per pid. The pid stays
    /// unjudged so a later tick can resolve it.
    #[cfg(unix)]
    fn report_unknown(&mut self, pid: u32, why: &str) -> Option<Alert> {
        if !self.unknown_reported.insert(pid) {
            return None;
        }
        Some(Alert {
            kind: "warden-descent-unknown",
            detail: format!(
                "could not establish whether the atrium session at pid {pid} is nested \
                 under this one ({why}); treating it as unproven, not as safe"
            ),
        })
    }
}

/// Measure a candidate, then hand the measurements to [`verdict_for`].
///
/// The two halves are separate so the decision can be tested against every
/// combination of inputs without a real process tree: every false positive this
/// module has shipped was a decision made on an input that meant something else.
#[cfg(unix)]
fn judge_session(
    pid: u32,
    me: u32,
    table: &ProcTable,
    pane_sids: &HashSet<u32>,
    ids: &mut ExeIds,
) -> Verdict {
    let ancestry = table.nearest_atrium_ancestor(pid, ids);
    // Only measured when it can change the answer, since it is a syscall per
    // candidate and the ancestry alone settles most cases.
    let in_our_panes = match ancestry {
        Ancestry::NoneFound => session_id(pid).map(|sid| pane_sids.contains(&sid)),
        _ => None,
    };
    verdict_for(pid, me, ancestry, in_our_panes)
}

/// Decide a single candidate, using only kernel-derived measurements.
///
/// Nothing the candidate wrote is consulted. The predecessor of this rule read
/// `capped_by=<parent pid>` out of the candidate's own registry — a
/// self-declaration in a mode-0644 file at a fixed path, which any process at the
/// same uid can write, including one that never capped and one that is not atrium
/// at all.
///
/// The replacement is the parent applying **the same predicate the child
/// applies**: the nearest ancestor running this exact binary. If that is us, then
/// the child's own `cap_trust_to_ancestor` walked the same chain with the same
/// `(dev, ino)` test and reached the same answer, so it read our policy. What
/// that does NOT prove — say it in full — is that it *honoured* what it read: a
/// rebuilt binary is exactly that case, and the startup digest is the only thing
/// that speaks to it.
///
/// `in_our_panes` is "does this pid's session id belong to one of our live
/// panes", with `None` for "could not be read". It is only consulted when the
/// ancestry walk found no atrium ancestor at all.
#[cfg(unix)]
fn verdict_for(pid: u32, me: u32, ancestry: Ancestry, in_our_panes: Option<bool>) -> Verdict {
    match ancestry {
        Ancestry::Atrium(a) if a == me => Verdict::Accounted,
        // Nested under an atrium that is not us. If that one is under us, it capped
        // against our policy and this one capped against its — a chain of
        // ceilings, each link the business of its own parent. Judging it
        // ourselves is the bug that killed correct grandchildren: `capped_by`
        // recorded the NEAREST ancestor while descent was walked 64 hops, so a
        // perfectly-behaved depth-3 session looked uncapped and, under
        // enforcement, had its whole tree torn down about five seconds in.
        Ancestry::Atrium(_) => Verdict::Accounted,
        Ancestry::NoneFound => match in_our_panes {
            // No atrium ancestor, but our session id: `pty` gives each pane its own
            // session via `setsid()`, everything the agent spawns there inherits
            // it, and — measured on this host — a plain double-fork moves ppid to
            // 1 while leaving sid untouched. So this is the escape the ancestry
            // cap cannot see, and the one signal that still sees it.
            Some(true) => Verdict::Unaccounted(format!(
                "an atrium session (pid {pid}) is running inside one of this session's \
                 panes but its ancestry does not lead back here, so no ceiling was \
                 applied to it. That is what a double-fork looks like; it is also \
                 what an ordinary reparenting looks like, so this is a report, not \
                 an accusation"
            )),
            // Neither ancestry nor session id connects it to us: an atrium in
            // another terminal, which is normal use and none of our business.
            // Alerting on it was a shipped false positive, and a tripwire that
            // fires on legitimate behaviour is worse than none.
            Some(false) => Verdict::Accounted,
            None => Verdict::Unproven("its session id could not be read"),
        },
        Ancestry::Unknown => Verdict::Unproven("the ancestry walk did not complete"),
        // The same hops the walk reported as Unknown before `Suspected` existed;
        // the warden's answer for them is unchanged.
        Ancestry::Suspected(_) => {
            Verdict::Unproven("an ancestor that may be an atrium could not be identified")
        }
        // No implementation on this platform; the gap is reported once by
        // `check_descendants`, not once per candidate.
        Ancestry::Unsupported => Verdict::Accounted,
    }
}

/// The outcome of judging one candidate session.
#[cfg(unix)]
enum Verdict {
    /// Kernel state explains it. Remember it and stay quiet.
    Accounted,
    /// Kernel state says it is inside us and did not come through the cap.
    Unaccounted(String),
    /// Kernel state was not available. Report and re-judge later — never silently
    /// treat an absent signal as "fine".
    Unproven(&'static str),
}

/// Pids of every atrium session that has a registry file on this host.
///
/// This scanned `std::env::temp_dir()` while [`crate::reap::registry_path`]
/// writes to a FIXED directory (`/tmp` on unix, deliberately not `$TMPDIR`,
/// which the agent owns). On macOS `$TMPDIR` is a per-user
/// `/var/folders/…/T/`, so the two never met: this returned the empty set on
/// every tick and the whole nested-session check was dead code on the platform
/// atrium is developed on. Ask `reap` where registries live rather than guessing.
fn session_pids() -> HashSet<u32> {
    session_pids_in(&crate::reap::registry_dir())
}

fn session_pids_in(dir: &Path) -> HashSet<u32> {
    let mut out = HashSet::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        if let Some(pid) = e
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("atrium-session-"))
            .and_then(|n| n.strip_suffix(".pids"))
            .and_then(|n| n.parse::<u32>().ok())
        {
            out.insert(pid);
        }
    }
    out
}

/// The nearest ancestor process that is itself an atrium, if any.
///
/// This is the cap's foundation: a process cannot unset its own parent, so
/// unlike an environment marker it cannot be shrugged off with `env -u`. It is
/// not unbreakable — a double-fork orphans the child onto `init` and erases the
/// trail — but doing so is deliberate, and it leaves the session-id trail the
/// warden's nested-session check reads.
///
/// Returns four states on purpose. The previous version returned `Option`, and
/// mapped every failure — no `/bin/ps`, an unparseable table, a vanished hop —
/// onto `None`, which the caller read as "not nested" and therefore "no
/// ceiling". A ceiling that disappears when its input cannot be read is not a
/// ceiling.
#[cfg(unix)]
pub fn atrium_ancestor() -> Ancestry {
    let Some(table) = ProcTable::snapshot() else {
        return Ancestry::Unknown;
    };
    table.nearest_atrium_ancestor(std::process::id(), &mut ExeIds::new())
}

#[cfg(not(unix))]
pub fn atrium_ancestor() -> Ancestry {
    // A stated decision, not an oversight. `reap::SessionJob` puts every pane in
    // a Job Object with KILL_ON_JOB_CLOSE, and job membership is inherited and
    // cannot be left — so a nested atrium on Windows is already contained. But a
    // job bounds a tree's LIFETIME, not its POSTURE: a nested atrium inside the job
    // can still be launched at `--trust skip`, it simply cannot outlive us. So
    // Windows has no permission ceiling today. Doing it properly means
    // `QueryFullProcessImageNameW` for identity and `NtQueryInformationProcess`
    // (or a toolhelp snapshot) for ancestry; that is a real piece of work and it
    // has not been done, which is what `Unsupported` says.
    Ancestry::Unsupported
}

/// One snapshot of the process table: pid -> ppid.
///
/// Taken with a SINGLE `ps` call. The first version walked ancestry with one
/// `ps -p <pid>` per hop — up to 64 subprocesses per lookup, per new session,
/// every few seconds. That is a process storm, and it showed up immediately as
/// timing flakiness in the test suite, which runs many atrium instances at once. A
/// watchdog that loads the machine it is watching is a bad watchdog.
///
/// It no longer asks for `comm`, which removes a parsing hazard (macOS `comm`
/// is a path and may contain spaces) *and* the reason the hazard mattered: names
/// are no longer what identity is decided on. See the module docs — `comm` is
/// argv[0] on macOS and `PR_SET_NAME`-settable on Linux, i.e. attacker-chosen.
#[cfg(unix)]
struct ProcTable {
    parent: HashMap<u32, u32>,
}

#[cfg(unix)]
impl ProcTable {
    /// `None` when the table could not be read. Emphatically not "an empty
    /// table": an empty table is indistinguishable from a machine with no
    /// processes, and callers turned that into "no ancestor, so no ceiling".
    fn snapshot() -> Option<ProcTable> {
        // Absolute path, not `ps`. `Command::new("ps")` resolves through `$PATH`,
        // which the agent owns - so a pane could put its own `ps` first and have
        // the ancestry walk report whatever it liked, or simply make the lookup
        // fail. Both failed OPEN: an empty table means "no atrium ancestor", which
        // means no ceiling. The ceiling must not be reachable only through a tool
        // the constrained party can replace.
        let o = std::process::Command::new(crate::reap::PS_PATH)
            .args(["-eo", "pid=,ppid="])
            .output()
            .ok()?;
        if !o.status.success() {
            return None;
        }
        let mut parent = HashMap::new();
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let Some([pid, ppid]) = crate::reap::pid_columns(&mut line.split_whitespace()) else {
                continue;
            };
            parent.insert(pid, ppid);
        }
        // A table with nothing in it is a failed read wearing a disguise.
        if parent.is_empty() {
            return None;
        }
        Some(ProcTable { parent })
    }

    fn nearest_atrium_ancestor(&self, start: u32, ids: &mut ExeIds) -> Ancestry {
        let parent_of = |pid: u32| self.parent.get(&pid).copied();
        walk_to_atrium(&parent_of, &mut |pid| ids.is_atrium(pid), start)
    }
}

/// Walk `start`'s ancestry for the nearest process running this atrium binary.
///
/// Split out from the table and the identity check so both can be driven from a
/// synthetic fixture in the tests: the three ways this has been wrong (matching
/// the starting process itself, reporting "none" when a hop could not be read,
/// and answering for a grandchild that belongs to an intermediate) are all
/// properties of this walk, and all are now covered.
///
/// `is_atrium` answers [`Hop::Unknown`] for "cannot tell", which propagates to
/// [`Ancestry::Unknown`] rather than being read as "not an atrium". The difference
/// is the whole fail-closed story: "not an atrium" continues the walk and can end
/// in `NoneFound`, i.e. no ceiling. [`Hop::Suspect`] (unreadable, but it could
/// be the atrium) ends the walk as [`Ancestry::Suspected`], which caps.
#[cfg(unix)]
fn walk_to_atrium(
    parent_of: &dyn Fn(u32) -> Option<u32>,
    is_atrium: &mut dyn FnMut(u32) -> Hop,
    start: u32,
) -> Ancestry {
    // No hop limit: the walk ends at init, at an answer, or on a pid it has
    // already passed (a corrupt, cyclic table: Unproven, not "no ancestor").
    // Every step adds a new pid from a finite table, so it terminates. A fixed
    // limit (64) was an escape: a pane launched atrium under 65 nested shells,
    // the walk ran out of hops as Unknown, and Unknown applies no ceiling.
    let mut passed = HashSet::from([start]);
    let mut cur = start;
    loop {
        // Check each PARENT, never `start` itself — the first version compared
        // the current entry while carrying the parent's pid, so atrium matched
        // itself on the first hop and reported its own parent as the ancestor.
        let Some(ppid) = parent_of(cur) else {
            return Ancestry::Unknown;
        };
        if ppid <= 1 || ppid == cur {
            return Ancestry::NoneFound;
        }
        if !passed.insert(ppid) {
            return Ancestry::Unknown;
        }
        match is_atrium(ppid) {
            Hop::Atrium => return Ancestry::Atrium(ppid),
            Hop::NotAtrium => {}
            Hop::Suspect => return Ancestry::Suspected(ppid),
            Hop::Unknown => return Ancestry::Unknown,
        }
        cur = ppid;
    }
}

/// Memoised "is this pid running the same executable file as us?".
///
/// Identity is `(st_dev, st_ino)` of the KERNEL's executable for the pid, not a
/// name and not a path string. See the module docs for why a name is worthless
/// here (`exec -a atrium /bin/sleep`, verified on this host).
/// What one hop of the ancestry walk is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(unix),
    allow(
        dead_code,
        reason = "only the unix walk uses it; `unreadable_hop` is tested everywhere"
    )
)]
enum Hop {
    /// Running this atrium binary, by `(dev, ino)`.
    Atrium,
    /// Not an atrium: the walk goes on to its parent.
    NotAtrium,
    /// Unreadable, but it could be the atrium (see [`unreadable_hop`]).
    Suspect,
    /// Cannot tell, and no evidence either way.
    Unknown,
}

#[cfg(unix)]
struct ExeIds {
    mine: Option<Option<(u64, u64)>>,
    seen: HashMap<u32, Hop>,
    /// The pids with an atrium session registry, read once, when a hop first
    /// cannot be read (see [`unreadable_hop`]).
    registered: Option<HashSet<u32>>,
}

#[cfg(unix)]
impl ExeIds {
    fn new() -> ExeIds {
        ExeIds {
            mine: None,
            seen: HashMap::new(),
            registered: None,
        }
    }

    /// [`Hop::Unknown`] means "cannot tell", which the walk turns into `Unknown`.
    fn is_atrium(&mut self, pid: u32) -> Hop {
        let mine = *self
            .mine
            .get_or_insert_with(|| exe_identity(std::process::id()));
        // If we cannot identify our OWN executable there is nothing to compare
        // against, and every answer would be a guess.
        let Some(mine) = mine else {
            return Hop::Unknown;
        };
        if let Some(hit) = self.seen.get(&pid) {
            return *hit;
        }
        let ans = match exe_identity(pid) {
            Some(id) if id == mine => Hop::Atrium,
            Some(_) => Hop::NotAtrium,
            None => {
                let (foreign, comm) = owner_and_name(pid);
                let registered = self
                    .registered
                    .get_or_insert_with(session_pids)
                    .contains(&pid)
                    && registry_is_current(pid);
                unreadable_hop(foreign, registered, comm.as_deref())
            }
        };
        self.seen.insert(pid, ans);
        ans
    }
}

/// The verdict for a hop whose executable could not be read.
///
/// On Linux `/proc/<pid>/exe` is ptrace-gated. Another user's process
/// (`sshd-session` under ssh, `sudo`, `su`, WSL's root `Relay`) is unreadable
/// to us, and so, since Ubuntu 26.04, are two of our OWN: `systemd --user` and
/// the per-user `sshd-session` mark themselves non-dumpable, which makes
/// `/proc/<pid>` root-owned. Treating every such hop as "cannot tell" ended
/// every ancestry walk on that system in `Unknown`: a "could not determine
/// whether this session is nested" warning on every launch, and a spurious
/// warden decision for every session found inside a pane.
///
/// The rule: an unreadable hop is "not an atrium", and the walk carries on to
/// its parent, unless it could be the atrium itself:
/// - its kernel `comm` starts with `atrium` (for a foreign process, the name
///   of an atrium run as another user; for ours, the name `execve` gave it), or
/// - its pid has an atrium session registry (`atrium-session-<pid>.pids`).
///
/// Either of those is [`Hop::Suspect`]: evidence of nesting, which ends the walk
/// as [`Ancestry::Suspected`] and caps the launch to the safe floor. With no name
/// to go on (it vanished mid-walk) and no registry, there is no evidence either
/// way: [`Hop::Unknown`], reported and not capped.
///
/// Why this cannot be turned into "no ceiling" (reviewed adversarially):
/// - Skipping a hop never ends the walk. The parent chain comes from the
///   process table, which a non-dumpable process cannot hide, so the walk goes
///   on upward to whatever atrium is above. An agent that makes its own
///   processes non-dumpable (`prctl(PR_SET_DUMPABLE, 0)`) or forges their
///   `comm` only gets hops skipped that were never the atrium. Breaking the
///   chain itself (a double-fork) was always possible and is what the warden's
///   session-id check is for; this does not change it.
/// - The real enforcing atrium is resolved by the primary identity check, not
///   by this: `execve` resets the dumpable bit for a non-setuid binary, so its
///   `/proc/<pid>/exe` stays readable to its own uid, and nothing lets another
///   process make it non-dumpable.
/// - Were that check to fail for the real atrium anyway, it would be stopped
///   here twice over: its `comm` is set by `execve` and changeable only by its
///   own threads, and it wrote its registry at startup. An agent can delete
///   that file (same uid), but would also need the atrium unreadable and
///   started under another name, neither of which it controls.
///
/// An agent can bring a `Suspect` about on purpose (a non-dumpable intermediate
/// whose `comm` it set to `atrium…`, or a forged registry file under `/tmp`).
/// Until 0.49.0 that ended the walk in `Unknown`, which applies no ceiling, so it
/// was an escape. As `Suspected` it caps to the floor without reading any
/// registry policy, so forging one gains nothing and costs the agent its
/// posture. A false positive needs an unreadable process named `atrium…` above
/// an ordinary launch, which a top-level session has no reason to have; it is
/// capped to Plan and told why.
///
/// `foreign_owner` no longer changes the answer; it is kept so the decision
/// and its tests say which case they are about. Pure, tested everywhere.
#[cfg_attr(
    not(unix),
    allow(
        dead_code,
        reason = "only the unix descent check calls it; pure, so it is tested everywhere"
    )
)]
fn unreadable_hop(foreign_owner: bool, registered_session: bool, comm: Option<&str>) -> Hop {
    let _ = foreign_owner;
    if registered_session {
        return Hop::Suspect;
    }
    match comm {
        Some(name) if name.trim().starts_with("atrium") => Hop::Suspect,
        Some(_) => Hop::NotAtrium,
        None => Hop::Unknown,
    }
}

/// Whether `pid` belongs to a different uid than this process, and its kernel
/// `comm` name. Linux reads both from `/proc`. Elsewhere this adds nothing and
/// the hop stays "cannot tell" — on macOS that is untested: if `proc_pidpath`
/// can't resolve another user's process, macOS still ends such walks in
/// `Unknown` (fail-closed, but the Linux fix doesn't reach it yet).
#[cfg(target_os = "linux")]
fn owner_and_name(pid: u32) -> (bool, Option<String>) {
    use std::os::unix::fs::MetadataExt;
    let owner = std::fs::metadata(format!("/proc/{pid}")).map(|m| m.uid());
    let me = std::fs::metadata("/proc/self").map(|m| m.uid());
    let foreign = matches!((owner, me), (Ok(o), Ok(m)) if o != m);
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|s| s.trim_end().to_string());
    (foreign, comm)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn owner_and_name(_pid: u32) -> (bool, Option<String>) {
    (false, None)
}

/// Was `pid`'s session registry written after the process now holding that pid
/// started? A crashed atrium leaves its registry behind; once its pid is reused
/// by an unreadable process (`systemd --user`, `sshd-session`, `sudo`), the
/// stale file would make that process look like an atrium and cap an ordinary
/// launch. A registry an atrium is using is rewritten as its panes change, so it
/// is never older than the atrium itself. When either time cannot be read the
/// registry counts (a forged one only ever adds a cap). Linux only; elsewhere
/// there is no start time to compare, and every registry counts.
#[cfg(target_os = "linux")]
fn registry_is_current(pid: u32) -> bool {
    let written = std::fs::metadata(crate::reap::registry_path(pid)).and_then(|m| m.modified());
    match (written, process_started_at(pid)) {
        (Ok(written), Some(started)) => registry_is_current_at(written, started),
        _ => true,
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn registry_is_current(_pid: u32) -> bool {
    true
}

/// The comparison behind [`registry_is_current`], with two seconds of slack
/// for the start time's tick granularity and filesystem timestamps. Pure.
#[cfg_attr(
    not(target_os = "linux"),
    allow(
        dead_code,
        reason = "only Linux reads a start time; pure, so tested everywhere"
    )
)]
fn registry_is_current_at(written: std::time::SystemTime, started: std::time::SystemTime) -> bool {
    written + std::time::Duration::from_secs(2) >= started
}

/// When `pid` started, from `/proc/<pid>/stat` (readable for every process,
/// non-dumpable or another user's) and the boot time in `/proc/stat`.
#[cfg(target_os = "linux")]
fn process_started_at(pid: u32) -> Option<std::time::SystemTime> {
    let ticks = start_ticks_from_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)?;
    let btime: u64 = std::fs::read_to_string("/proc/stat")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()?;
    // USER_HZ, the unit of `starttime`, is 100 on every Linux target Rust ships
    // std for except alpha; the two seconds of slack absorb a coarser tick.
    Some(
        std::time::UNIX_EPOCH
            + std::time::Duration::from_secs(btime)
            + std::time::Duration::from_millis(ticks.saturating_mul(10)),
    )
}

/// Field 22 (`starttime`) of a `/proc/<pid>/stat` line. The name before it is
/// parenthesised and may contain anything, so the fields are counted from the
/// LAST `)`: field 3 (`state`) is the first after it, so `starttime` is the
/// 20th. Pure.
#[cfg_attr(
    not(target_os = "linux"),
    allow(
        dead_code,
        reason = "only Linux reads /proc; pure, so tested everywhere"
    )
)]
fn start_ticks_from_stat(stat: &str) -> Option<u64> {
    stat[stat.rfind(')')? + 1..]
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

/// Is the process at `pid` running the **same executable file** as this one?
///
/// `None` means "cannot tell" — a vanished process, a denied read — and callers
/// must treat it as exactly that, never as "not atrium". This is the module's
/// identity check, exported so the orphan sweep
/// ([`crate::orphan::classify_owner`]) asks the same question the ancestry walk
/// does rather than reinventing it as a name comparison: `ps -o comm=` is
/// `argv[0]` on macOS and `(exec -a atrium /bin/sleep 40)` forges it in one line,
/// verified on this host.
#[cfg(unix)]
pub fn same_binary(pid: u32) -> Option<bool> {
    // A suspect is "cannot tell" here, as it always was: the sweep acts only on
    // a proven answer.
    match ExeIds::new().is_atrium(pid) {
        Hop::Atrium => Some(true),
        Hop::NotAtrium => Some(false),
        Hop::Suspect | Hop::Unknown => None,
    }
}

/// Windows has no ancestry or identity plumbing here yet — see [`atrium_ancestor`]
/// — and the Job Object makes the sweep that asks this question unnecessary.
#[cfg(not(unix))]
pub fn same_binary(_pid: u32) -> Option<bool> {
    None
}

/// `(st_dev, st_ino)` of the executable the kernel says `pid` is running.
///
/// `None` on any failure — a vanished process, a denied read — which callers
/// must treat as "cannot tell", never as "not atrium".
#[cfg(unix)]
fn exe_identity(pid: u32) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::metadata(exe_path(pid)?).ok()?;
    Some((md.dev(), md.ino()))
}

/// macOS: `proc_pidpath` returns the kernel's vnode path for the process, which
/// argv rewriting and `exec -a` cannot touch. It lives in libSystem, so this
/// needs no dependency — the same raw `extern "C"` style as `reap`/`signals`.
#[cfg(all(unix, target_os = "macos"))]
fn exe_path(pid: u32) -> Option<PathBuf> {
    /// `PROC_PIDPATHINFO_MAXSIZE` from `<sys/proc_info.h>`.
    const PATH_MAX_BYTES: usize = 4 * 1024;
    extern "C" {
        fn proc_pidpath(pid: i32, buffer: *mut core::ffi::c_void, buffersize: u32) -> i32;
    }
    let mut buf = vec![0u8; PATH_MAX_BYTES];
    // SAFETY: `buf` is a live allocation of exactly `buffersize` bytes, which is
    // the whole contract; the call only writes into it and returns a length.
    let n = unsafe {
        proc_pidpath(
            pid as i32,
            buf.as_mut_ptr() as *mut core::ffi::c_void,
            buf.len() as u32,
        )
    };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    Some(PathBuf::from(String::from_utf8(buf).ok()?))
}

/// Linux: `/proc/<pid>/exe` is a magic link to the running image, so `stat`ting
/// it (following the link) gives the same `(dev, ino)` without a readlink.
///
/// UNTESTED — written from documentation, not run on a Linux host. Two things to
/// re-check before relying on it: the link is `PTRACE_MODE_READ_FSCREDS`-gated,
/// so a hardened `ptrace_scope` or a `hidepid` mount can deny it even at the same
/// uid, and that denial arrives here as `None` → `Unknown` → a report, which is
/// the fail-closed direction but is also noise if it happens routinely.
/// Non-Linux, non-macOS unix has no `/proc/<pid>/exe` at all and lands on the
/// same `None`.
#[cfg(all(unix, not(target_os = "macos")))]
fn exe_path(pid: u32) -> Option<PathBuf> {
    let p = PathBuf::from(format!("/proc/{pid}/exe"));
    if p.exists() {
        Some(p)
    } else {
        None
    }
}

/// The session id of `pid`, or `None` if it could not be read (the process is
/// gone, or the platform does not answer).
///
/// Session id is the second descent signal and the only one that survives a
/// double-fork. There is no syscall to JOIN an existing session — a process's sid
/// is inherited through fork or becomes its own pid after `setsid()` — so unlike
/// `capped_by` it cannot be asserted, only inherited. Measured on this host:
/// after a plain double-fork, ppid became 1 while sid was unchanged.
///
/// It is not containment. One `setsid()` sheds it, and that is the same act that
/// already defeats `reap`'s process-group teardown, so the residual is one this
/// codebase has already written down.
#[cfg(unix)]
fn session_id(pid: u32) -> Option<u32> {
    extern "C" {
        /// `pid_t getsid(pid_t pid)` — -1/ESRCH for a process that is gone.
        fn getsid(pid: i32) -> i32;
    }
    // SAFETY: a read-only query on a pid; no pointers, no state.
    let sid = unsafe { getsid(pid as i32) };
    if sid < 0 {
        None
    } else {
        Some(sid as u32)
    }
}

/// The session ids of our live panes.
///
/// Only panes that verify as session leaders (`getsid(p) == p`) count. A pane in
/// the middle of exiting answers ESRCH — measured here, 30 such processes on the
/// review host at once, all `?Es` — and treating that as a signal would alert on
/// ordinary teardown. Dropping it instead means the sid check simply does not see
/// that pane, which loses a report rather than inventing one; the module's whole
/// stance is that a missing signal is not evidence of safety.
///
/// Recomputed from the CURRENT pane list every time, never accumulated: a pane
/// pid can be reused after the pane exits, and a stale sid would then match an
/// unrelated process.
#[cfg(unix)]
fn pane_session_ids(pane_pids: &[u32]) -> HashSet<u32> {
    pane_pids
        .iter()
        .filter(|p| **p != 0)
        .filter(|p| session_id(**p) == Some(**p))
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the platform-limitation note is informational; every alert about
    /// something that happened stays a decision.
    #[test]
    fn only_a_platform_limitation_is_informational() {
        let alert = |kind| Alert {
            kind,
            detail: String::new(),
        };
        assert!(alert("warden-descent-unsupported").is_informational());
        for kind in [
            "warden-binary-changed",
            "warden-registry-tampered",
            "warden-nested-unaccounted",
            "warden-nested-atrium",
            "warden-descent-unknown",
        ] {
            assert!(!alert(kind).is_informational(), "{kind}");
        }
    }

    #[test]
    fn digest_notices_any_change() {
        assert_eq!(digest(b"abc"), digest(b"abc"));
        assert_ne!(digest(b"abc"), digest(b"abd"));
        assert_ne!(digest(b""), digest(b"a"));
    }

    /// The binary check is the one that matters most: the sharpest attack is not
    /// evading the ceiling but editing atrium so there is no ceiling to evade.
    #[test]
    fn a_changed_file_is_reported_once_not_every_tick() {
        let dir = std::env::temp_dir().join(format!("atrium-warden-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let reg = dir.join("registry");
        std::fs::write(&reg, "1234\n").unwrap();

        let mut w = Warden::new(reg.clone());
        assert!(
            w.check(&[])
                .iter()
                .all(|a| a.kind != "warden-registry-changed"),
            "an untouched registry must not alert"
        );

        std::fs::write(&reg, "1234\n5678\n").unwrap();
        let alerts = w.check(&[]);
        assert!(
            alerts.iter().any(|a| a.kind == "warden-registry-changed"),
            "a tampered registry must alert: {alerts:?}"
        );
        // Baseline moves, so the same change is not re-reported forever — an
        // alert that repeats every tick trains the operator to ignore it.
        assert!(
            w.check(&[])
                .iter()
                .all(|a| a.kind != "warden-registry-changed"),
            "the same change was reported twice"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A session snapshot decides a recovered session's authority and every hosted
    /// agent can write it. atrium's own writes must stay silent; anyone else's —
    /// an edit or a deletion — is reported, once.
    #[test]
    fn a_snapshot_atrium_did_not_write_is_reported_once() {
        let dir = std::env::temp_dir().join(format!("atrium-warden-snap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let reg = dir.join("registry");
        std::fs::write(
            &reg, "1
",
        )
        .unwrap();
        let snap = dir.join("1.json");
        let mut w = Warden::new(reg);
        let changed = |alerts: &[Alert]| alerts.iter().any(|a| a.kind == SNAPSHOT_CHANGED);

        // Nothing watched until atrium writes one.
        std::fs::write(&snap, "{\"trust\":\"accept\"}").unwrap();
        assert!(
            !changed(&w.check(&[])),
            "an unwatched file is not ours to judge"
        );

        w.snapshot_written(&snap);
        assert!(!changed(&w.check(&[])), "atrium's own write must not alert");

        std::fs::write(&snap, "{\"trust\":\"skip\"}").unwrap();
        assert!(
            changed(&w.check(&[])),
            "a write atrium did not make must alert"
        );
        assert!(
            !changed(&w.check(&[])),
            "the same change was reported twice"
        );

        // atrium answers by rewriting; that write resets the baseline.
        std::fs::write(&snap, "{\"trust\":\"accept\"}").unwrap();
        w.snapshot_written(&snap);
        assert!(!changed(&w.check(&[])));

        std::fs::remove_file(&snap).unwrap();
        assert!(
            changed(&w.check(&[])),
            "deleting the snapshot must alert too"
        );
        // A deletion must not end the watch: re-creating the file is the next
        // step of the same attack.
        std::fs::write(&snap, "{\"trust\":\"skip\"}").unwrap();
        assert!(
            changed(&w.check(&[])),
            "a file re-created after a deletion must alert"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// r10 B2: a registry write that FAILED must neither move the tamper baseline
    /// (the file on disk did not change) nor pass silently — it is an alert.
    /// Revert `record_registry_write` to "always call registry_rewritten, return
    /// None" and both halves fail.
    #[test]
    fn a_failed_registry_write_alerts_and_keeps_the_baseline() {
        let dir = std::env::temp_dir().join(format!("atrium-warden-fail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let reg = dir.join("registry");
        std::fs::write(&reg, "1\n").unwrap();
        let mut w = Warden::new(reg.clone());

        let failed: std::io::Result<()> = Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "disk says no",
        ));
        let alert = w
            .record_registry_write(&failed)
            .expect("a failed write alerts");
        assert_eq!(alert.kind, "warden-registry-write-failed");
        assert!(alert.detail.contains("disk says no"), "{alert:?}");

        // The baseline did not move: a later change on disk is still caught.
        std::fs::write(&reg, "1\n2\n").unwrap();
        assert!(
            w.check(&[])
                .iter()
                .any(|a| a.kind == "warden-registry-changed"),
            "a failed write must not be recorded as atrium's own rewrite"
        );

        // A write that landed moves the baseline and is silent.
        std::fs::write(&reg, "1\n2\n3\n").unwrap();
        assert!(w.record_registry_write(&Ok(())).is_none());
        assert!(w
            .check(&[])
            .iter()
            .all(|a| a.kind != "warden-registry-changed"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A legitimate rewrite by atrium itself is not tampering.
    #[test]
    fn our_own_registry_rewrite_is_not_an_alert() {
        let dir = std::env::temp_dir().join(format!("atrium-warden-own-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let reg = dir.join("registry");
        std::fs::write(&reg, "1\n").unwrap();
        let mut w = Warden::new(reg.clone());
        std::fs::write(&reg, "1\n2\n").unwrap();
        w.registry_rewritten();
        assert!(
            w.check(&[])
                .iter()
                .all(|a| a.kind != "warden-registry-changed"),
            "atrium's own write was reported as tampering"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Deleting the registry is the stronger tamper — it is how you make a nested
    /// atrium find no policy to obey — and it used to be reported as nothing at all,
    /// because only `Some(digest)` was ever compared.
    #[test]
    fn a_deleted_registry_is_reported() {
        let dir = std::env::temp_dir().join(format!("atrium-warden-rm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let reg = dir.join("registry");
        std::fs::write(&reg, "1\n").unwrap();
        let mut w = Warden::new(reg.clone());
        std::fs::remove_file(&reg).unwrap();
        let alerts = w.check(&[]);
        assert!(
            alerts.iter().any(|a| a.kind == "warden-registry-gone"),
            "a deleted registry must alert: {alerts:?}"
        );
        // ...and only once.
        assert!(
            w.check(&[])
                .iter()
                .all(|a| a.kind != "warden-registry-gone"),
            "the same deletion was reported twice"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The escapee scan reads the directory `reap` actually writes to. It read
    /// `$TMPDIR` while registries went to `/tmp`; on macOS those differ, so the
    /// scan enumerated nothing and the whole check was dead code.
    #[test]
    fn session_pids_reads_the_registry_directory() {
        let fake = std::process::id() + 1_000_000; // never a live pid
        let path = crate::reap::registry_path(fake);
        std::fs::write(&path, "policy=plan\n").unwrap();
        let found = session_pids();
        let _ = std::fs::remove_file(&path);
        assert!(
            found.contains(&fake),
            "a registry written by reap::registry_path must be found by session_pids"
        );
    }

    // --- the ancestry walk, on a synthetic table ----------------------------
    //
    // Every way this has been wrong is a property of the walk, so the walk is
    // tested directly rather than through a live process tree.

    #[cfg(unix)]
    fn walk(edges: &[(u32, u32)], atrium: &[u32], unknown: &[u32], start: u32) -> Ancestry {
        let map: HashMap<u32, u32> = edges.iter().copied().collect();
        let atrium: HashSet<u32> = atrium.iter().copied().collect();
        let unknown: HashSet<u32> = unknown.iter().copied().collect();
        walk_to_atrium(
            &|pid| map.get(&pid).copied(),
            &mut |pid| {
                if unknown.contains(&pid) {
                    Hop::Unknown
                } else if atrium.contains(&pid) {
                    Hop::Atrium
                } else {
                    Hop::NotAtrium
                }
            },
            start,
        )
    }

    /// atrium matching ITSELF on the first hop, and so reporting its own parent as
    /// its ancestor, is a bug this walk shipped once.
    #[cfg(unix)]
    #[test]
    fn the_walk_never_matches_the_starting_process() {
        // 50 is atrium and its parent 40 is an ordinary shell under init.
        assert_eq!(
            walk(&[(50, 40), (40, 1)], &[50], &[], 50),
            Ancestry::NoneFound
        );
    }

    /// A -> pane -> B -> shell -> C, all correctly nested. C's ceiling is B's
    /// business. Judging C against A is exactly the mismatch that SIGKILLed
    /// correctly-behaving grandchildren: `capped_by` recorded the nearest ancestor
    /// while descent was walked 64 hops.
    #[cfg(unix)]
    #[test]
    fn depth_three_delegates_to_the_nearest_atrium() {
        let edges = [(50, 40), (40, 30), (30, 20), (20, 10), (10, 1)];
        assert_eq!(walk(&edges, &[10, 30, 50], &[], 50), Ancestry::Atrium(30));
        assert_eq!(walk(&edges, &[10, 30, 50], &[], 30), Ancestry::Atrium(10));
    }

    /// A hop we cannot identify must not be silently read as "not an atrium",
    /// because that lets the walk run off the top and answer "no ancestor" —
    /// which the cap turns into "no ceiling".
    #[cfg(unix)]
    #[test]
    fn an_unresolvable_hop_is_unknown_not_none() {
        let edges = [(50, 40), (40, 30), (30, 1)];
        assert_eq!(walk(&edges, &[30], &[40], 50), Ancestry::Unknown);
        // The same shape with the hop resolvable finds the real ancestor, so the
        // Unknown above is about the missing answer and nothing else.
        assert_eq!(walk(&edges, &[30], &[], 50), Ancestry::Atrium(30));
    }

    /// A pid missing from the snapshot ends the walk as unproven. Returning
    /// "no ancestor" here is how an unreadable `ps` became "no ceiling".
    #[cfg(unix)]
    #[test]
    fn a_hop_missing_from_the_table_is_unknown() {
        assert_eq!(walk(&[(50, 40)], &[], &[], 50), Ancestry::Unknown);
    }

    /// A corrupt table must terminate, and must do so on the unproven side.
    #[cfg(unix)]
    #[test]
    fn a_cycle_terminates_as_unknown() {
        assert_eq!(walk(&[(50, 40), (40, 50)], &[], &[], 50), Ancestry::Unknown);
    }

    // --- the verdict, on measurements that cannot be forged ----------------
    //
    // These are the false-positive cases. Every one of them has a real-world
    // shape, and two of them have already shipped as bugs.

    #[cfg(unix)]
    fn verdict(a: Ancestry, panes: Option<bool>) -> Verdict {
        verdict_for(4242, 7, a, panes)
    }

    /// The ordinary nested session: we are its nearest atrium ancestor, so it ran
    /// our cap. Nothing it wrote is consulted to reach this.
    #[cfg(unix)]
    #[test]
    fn a_session_nested_directly_under_us_is_accounted_for() {
        assert!(matches!(
            verdict(Ancestry::Atrium(7), None),
            Verdict::Accounted
        ));
    }

    /// A -> B -> C. C's ceiling is B's business, and A must not judge it. This is
    /// the bug that shipped: it SIGKILLed correctly-nested grandchildren.
    #[cfg(unix)]
    #[test]
    fn a_grandchild_belongs_to_the_intermediate_not_to_us() {
        assert!(matches!(
            verdict(Ancestry::Atrium(99), None),
            Verdict::Accounted
        ));
    }

    /// An atrium in a second terminal has neither our ancestry nor our session id.
    /// Alerting on that also shipped once: normal use reported as an intrusion.
    #[cfg(unix)]
    #[test]
    fn an_unrelated_atrium_elsewhere_is_silent() {
        assert!(matches!(
            verdict(Ancestry::NoneFound, Some(false)),
            Verdict::Accounted
        ));
    }

    /// The escape the ancestry cap cannot see: the parent link is gone but the
    /// session id still places it inside one of our panes.
    #[cfg(unix)]
    #[test]
    fn a_detached_session_inside_our_panes_is_reported() {
        let v = verdict(Ancestry::NoneFound, Some(true));
        match v {
            Verdict::Unaccounted(d) => {
                assert!(d.contains("4242"), "the alert must name the pid: {d}");
                // The wording must not overclaim: an ordinary reparenting looks
                // identical, and this is why nothing kills on it.
                assert!(d.contains("report, not"), "the alert must not accuse: {d}");
            }
            _ => panic!("a detached nested session must be reported"),
        }
    }

    /// Absent input is the shape this codebase keeps failing open on: an
    /// unreadable table, a hop whose executable cannot be resolved, a session id
    /// that will not read. None of them may mean "fine".
    #[cfg(unix)]
    #[test]
    fn an_unestablished_signal_is_unproven_not_fine() {
        assert!(matches!(
            verdict(Ancestry::Unknown, None),
            Verdict::Unproven(_)
        ));
        assert!(matches!(
            verdict(Ancestry::NoneFound, None),
            Verdict::Unproven(_)
        ));
    }

    // --- the kernel-derived primitives --------------------------------------

    /// Identity is the executable FILE, not the name a process chose. Verified on
    /// this host: `(exec -a atrium /bin/sleep 40)` reports `comm=atrium` to `ps` while
    /// `proc_pidpath` reports `/bin/sleep`, so a name test hands an agent the
    /// ancestry walk for one line.
    #[cfg(unix)]
    #[test]
    fn exe_identity_is_the_file_not_the_name() {
        let me = exe_identity(std::process::id()).expect("our own executable must resolve");
        // The impostor is `sleep` run through a symlink NAMED `atrium`, so its
        // `comm` (and macOS `ps` argv[0]) says atrium while the kernel's image is
        // sleep. A symlink rather than `exec -a`: Ubuntu's `/bin/sh` is dash, which
        // has no `exec -a`, so that version exited at once and resolved nothing.
        let dir = std::env::temp_dir().join(format!("atrium-impostor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("atrium");
        // The impostor runs /bin/sh (dash), not /bin/sleep: on a multicall coreutils
        // (uutils on Ubuntu 26.04) /bin/sleep picks its applet from argv[0], so a
        // symlink named after something else exits at once as an unknown utility.
        // `; :` keeps dash from exec-ing the sleep, so the impostor stays the process.
        std::os::unix::fs::symlink("/bin/sh", &fake).unwrap();
        let mut child = std::process::Command::new(&fake)
            .args(["-c", "sleep 5; :"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn the impostor");
        let pid = child.id();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let theirs = exe_identity(pid);
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            theirs.is_some(),
            "a live same-uid child's executable must be resolvable"
        );
        assert_ne!(
            theirs,
            Some(me),
            "a process calling itself atrium must not be identified as atrium"
        );
    }

    /// The property the second descent signal rests on: a session id is inherited
    /// through fork and cannot be joined, so a child is in our session even when
    /// its parent link is gone.
    #[cfg(unix)]
    #[test]
    fn a_child_inherits_our_session_id() {
        let mine = session_id(std::process::id()).expect("our own session id must be readable");
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 5"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("spawn a child");
        let pid = child.id();
        let theirs = session_id(pid);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(theirs, Some(mine), "a forked child shares our session");
    }

    /// A pid that does not exist answers "cannot tell", not a session id — the
    /// distinction the fail-closed path depends on.
    #[cfg(unix)]
    #[test]
    fn a_dead_pid_has_no_session_id() {
        assert_eq!(session_id(std::process::id() + 1_000_000), None);
    }

    /// A pane only contributes a session id when the kernel confirms it leads
    /// that session. Our own process is (usually) not a session leader, and a
    /// pid that does not exist never is — neither may widen the descent test.
    #[cfg(unix)]
    #[test]
    fn only_verified_session_leaders_become_pane_sids() {
        let dead = std::process::id() + 1_000_000;
        assert!(!pane_session_ids(&[dead]).contains(&dead));
        assert!(pane_session_ids(&[0]).is_empty());
    }

    /// On this host atrium is not launched from inside another atrium, so the cap
    /// must not fire. It must also not report "unknown": that would mean the
    /// process table or our own executable could not be read, which is a real
    /// problem worth failing this test over. (The positive case needs a real
    /// nested launch and is covered by the integration test.)
    #[cfg(unix)]
    #[test]
    fn a_normal_launch_has_no_atrium_ancestor() {
        assert_eq!(atrium_ancestor(), Ancestry::NoneFound);
    }

    /// Linux: a hop whose image can't be read is "not atrium" (the walk goes
    /// on to its parent) unless it could be the atrium: a name starting
    /// `atrium`, a registered session pid, or no name at all.
    #[test]
    fn an_unreadable_hop_is_skipped_unless_it_could_be_the_atrium() {
        // Ubuntu 26.04: our own `systemd --user` and `sshd-session` are
        // non-dumpable. Not an atrium; keep walking.
        let not = Hop::NotAtrium;
        assert_eq!(unreadable_hop(false, false, Some("systemd")), not);
        assert_eq!(unreadable_hop(false, false, Some("sshd-session")), not);
        // Another user's sshd / sudo / WSL relay: the same.
        assert_eq!(unreadable_hop(true, false, Some("sshd-session")), not);
        assert_eq!(unreadable_hop(true, false, Some("Relay(282)")), not);
        assert_eq!(unreadable_hop(true, false, Some("sudo")), not);
        // Named atrium, ours or another user's: it may really be one.
        assert_eq!(unreadable_hop(false, false, Some("atrium")), Hop::Suspect);
        assert_eq!(unreadable_hop(true, false, Some("atrium")), Hop::Suspect);
        // A registered atrium session, whatever its name says.
        assert_eq!(unreadable_hop(false, true, Some("bash")), Hop::Suspect);
        assert_eq!(unreadable_hop(true, true, Some("sshd")), Hop::Suspect);
        // No name to go on (it vanished mid-walk), and no registry.
        assert_eq!(unreadable_hop(false, false, None), Hop::Unknown);
    }

    /// An unreadable hop that could be the atrium is evidence of nesting, not a
    /// gap in the walk: it comes back `Suspected`, which the launch caps. The
    /// attack this closes: an agent names a non-dumpable intermediate `atrium…`
    /// (`prctl(PR_SET_NAME)`), or writes a registry file for its pid, so the walk
    /// stops there. That used to end in `Unknown`, which applied no ceiling; now
    /// it caps the agent instead of freeing it.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_hop_that_could_be_the_atrium_is_suspected() {
        // 50 (the new atrium) -> 40 (unreadable) -> 30 (the real atrium) -> 1.
        let parent_of = |p: u32| match p {
            50 => Some(40),
            40 => Some(30),
            30 => Some(1),
            _ => None,
        };
        for (registered, comm) in [
            (false, Some("atrium")),
            (false, Some("atrium-decoy")),
            (true, Some("bash")),
            (true, None),
        ] {
            let mut is_atrium = |p: u32| match p {
                40 => unreadable_hop(false, registered, comm),
                30 => Hop::Atrium,
                _ => Hop::NotAtrium,
            };
            assert_eq!(
                walk_to_atrium(&parent_of, &mut is_atrium, 50),
                Ancestry::Suspected(40),
                "registered={registered} comm={comm:?}"
            );
        }
        // A hop that vanished mid-walk, with no registry, is no evidence either
        // way: it stays Unknown (reported, not capped).
        let mut vanished = |p: u32| match p {
            40 => unreadable_hop(false, false, None),
            _ => Hop::NotAtrium,
        };
        assert_eq!(
            walk_to_atrium(&parent_of, &mut vanished, 50),
            Ancestry::Unknown
        );
    }

    /// A deep chain is walked to its end. A fixed hop limit (64) used to end it
    /// as Unknown, which applies no ceiling: a pane escaped its cap by launching
    /// atrium under 65 nested `sh -c`, no decoy needed (adversarial review).
    #[cfg(unix)]
    #[test]
    fn a_deep_chain_still_reaches_the_atrium_above_it() {
        // 1000 -> 999 -> ... -> 11 -> 10 (atrium) -> 1.
        let mut edges: Vec<(u32, u32)> = (11..=1000).map(|p| (p, p - 1)).collect();
        edges.push((10, 1));
        assert_eq!(walk(&edges, &[10], &[], 1000), Ancestry::Atrium(10));
        // And with no atrium at the top, a deep chain is a top-level session.
        assert_eq!(walk(&edges, &[], &[], 1000), Ancestry::NoneFound);
    }

    /// A registry is evidence only if it was written after the process now
    /// holding that pid started: a crashed atrium's leftover file, its pid since
    /// reused by an unreadable `systemd --user`, must not cap a top-level launch.
    #[test]
    fn a_registry_older_than_the_process_is_not_evidence() {
        use std::time::{Duration, UNIX_EPOCH};
        let t = |s: u64| UNIX_EPOCH + Duration::from_secs(s);
        assert!(registry_is_current_at(t(1000), t(1000)));
        assert!(
            registry_is_current_at(t(2000), t(1000)),
            "written after start"
        );
        assert!(registry_is_current_at(t(999), t(1000)), "within the slack");
        assert!(!registry_is_current_at(t(500), t(1000)), "a leftover");
    }

    /// Live: this test process started in the past, and not long ago.
    #[cfg(target_os = "linux")]
    #[test]
    fn this_process_has_a_plausible_start_time() {
        let started = process_started_at(std::process::id()).expect("readable start time");
        let now = std::time::SystemTime::now();
        let age = now.duration_since(started).expect("started in the past");
        assert!(age < std::time::Duration::from_secs(24 * 3600), "{age:?}");
    }

    /// `/proc/<pid>/stat`'s start time sits after the parenthesised name, which
    /// may itself contain spaces and parentheses.
    #[test]
    fn the_start_time_is_read_past_a_hostile_name() {
        let stat = "42 (a) b (c) S 1 42 42 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 12345 0 0";
        assert_eq!(start_ticks_from_stat(stat), Some(12345));
        assert_eq!(start_ticks_from_stat("42 (x"), None);
    }

    /// The warden's verdict on a suspected ancestor is unchanged from what the
    /// same walk gave before (`Unknown`): unproven, so it is reported.
    #[cfg(unix)]
    #[test]
    fn a_suspected_ancestor_is_unproven_to_the_warden() {
        assert!(matches!(
            verdict_for(100, 1, Ancestry::Suspected(40), None),
            Verdict::Unproven(_)
        ));
    }

    /// Skipping an unreadable hop never ends the walk short of an atrium above
    /// it: the walk takes the parent from the table and goes on.
    #[cfg(unix)]
    #[test]
    fn a_skipped_hop_does_not_hide_the_atrium_above_it() {
        // 50 -> 40 (unreadable, "not atrium") -> 30 (atrium) -> 1.
        let parent_of = |p: u32| match p {
            50 => Some(40),
            40 => Some(30),
            30 => Some(1),
            _ => None,
        };
        let mut is_atrium = |p: u32| match p {
            40 => unreadable_hop(false, false, Some("systemd")),
            30 => Hop::Atrium,
            _ => Hop::NotAtrium,
        };
        assert_eq!(
            walk_to_atrium(&parent_of, &mut is_atrium, 50),
            Ancestry::Atrium(30)
        );
    }

    /// The live version of the above: pid 1 belongs to root, so on Linux an
    /// unprivileged test can't read its image, and it must still come back as
    /// "not atrium" rather than stalling every ancestry walk at the top.
    #[cfg(target_os = "linux")]
    #[test]
    fn init_is_not_an_atrium_even_when_its_image_is_unreadable() {
        assert_eq!(same_binary(1), Some(false));
    }
}
