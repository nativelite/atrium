//! Running a check: a checkout of the commit, the command in it, and nothing
//! left behind. On a thread of its own, one at a time.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{Check, Job, Verdict};
use crate::reap;

/// The end of the output that is kept, and what of it is passed on.
const KEEP: usize = 16 * 1024;
const LAST_LINES: usize = 8;
const LAST_CHARS: usize = 440;
/// Under the worktree base; then one folder per session, named by its pid.
const DIR: &str = ".checks";

/// `git` in `dir`: no hooks, and no environment that points it elsewhere.
pub(crate) fn git(dir: &Path) -> Command {
    let mut c = crate::proc::helper("git");
    c.arg("-C").arg(dir);
    c.args(["-c", "core.hooksPath=/nonexistent", "-c", "core.fsmonitor="]);
    plain_env(&mut c);
    // The commit as it is, not as `git replace` would have it.
    c.env("GIT_NO_REPLACE_OBJECTS", "1");
    c.env("GIT_TERMINAL_PROMPT", "0");
    c
}

fn plain_env(c: &mut Command) {
    for k in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PREFIX"] {
        c.env_remove(k);
    }
    for k in ["ATRIUM_TOKEN", "ATRIUM_CTL", "ATRIUM_PANE", "ATRIUM_ROLE"] {
        c.env_remove(k);
    }
}

/// The full id of the commit `given` names in the repository at `repo`. Only an
/// id will do: a branch, or `HEAD`, is something else in another checkout.
pub fn resolve(repo: &Path, given: &str) -> Result<String, String> {
    let shown: String = given.chars().filter(|c| !c.is_control()).take(60).collect();
    if !(7..=64).contains(&given.len()) || !given.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "commit={shown:?} is not a commit id (7 or more hex digits, as `git rev-parse HEAD` \
             prints)"
        ));
    }
    let given = given.to_ascii_lowercase();
    let out = git(repo)
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["rev-parse", "--verify", "--end-of-options"])
        .arg(format!("{given}^{{commit}}"))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && sha.starts_with(&given) {
        return Ok(sha);
    }
    Err(
        if String::from_utf8_lossy(&out.stderr).contains("ambiguous") {
            format!("commit={shown} fits more than one commit: give more of it")
        } else {
            format!("there is no commit {shown} in the repository this session runs in")
        },
    )
}

/// What the loop and the thread share.
#[derive(Default)]
pub(super) struct Shared {
    stop: AtomicBool,
    /// The process group running now, or 0.
    pid: AtomicU32,
}

/// A check under way. Dropping it stops it.
pub struct Running {
    pub ticket: u64,
    shared: Arc<Shared>,
    rx: Receiver<Verdict>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Running {
    /// Check `job` for the session working in `cwd`.
    pub fn start(check: &Check, job: &Job, cwd: &Path) -> std::io::Result<Running> {
        let shared = Arc::new(Shared::default());
        let (tx, rx) = std::sync::mpsc::channel();
        let (check, job, cwd, with) = (
            check.clone(),
            job.clone(),
            cwd.to_path_buf(),
            shared.clone(),
        );
        let ticket = job.ticket;
        let thread = std::thread::Builder::new()
            .name("atrium-check".to_string())
            .spawn(move || {
                let _ = tx.send(run(&check, &job, &cwd, &with));
            })?;
        Ok(Running {
            ticket,
            shared,
            rx,
            thread: Some(thread),
        })
    }

    /// Its verdict, once there is one.
    pub fn poll(&self) -> Option<Verdict> {
        match self.rx.try_recv() {
            Ok(v) => Some(v),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(broken("atrium's check stopped".to_string())),
        }
    }

    /// The process group it runs in, for the crash registry.
    pub fn pid(&self) -> Option<u32> {
        Some(self.shared.pid.load(Ordering::SeqCst)).filter(|p| *p != 0)
    }

    /// Have it end; its verdict is not one.
    pub fn cancel(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel();
        // Long enough to kill it and remove its checkout. What is left then,
        // the next session with a check sweeps.
        let by = Instant::now() + Duration::from_secs(5);
        while self.thread.as_ref().is_some_and(|t| !t.is_finished()) && Instant::now() < by {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn broken(how: String) -> Verdict {
    Verdict {
        passed: false,
        how,
        last: String::new(),
        ready: None,
    }
}

fn session_dir(base: &Path) -> PathBuf {
    base.join(DIR).join(std::process::id().to_string())
}

fn run(check: &Check, job: &Job, cwd: &Path, shared: &Shared) -> Verdict {
    let home = session_dir(Path::new(&check.base));
    // The same place each time, so a build cache keyed by path stays good; and
    // the repository's own folder name, which some builds go by.
    let name = |p: String| Path::new(&p).file_name().map(|n| n.to_os_string());
    let ask = |what: &str| {
        let out = git(cwd).args(["rev-parse", what]).output().ok()?;
        let s = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
        out.status.success().then_some(s)
    };
    let dir = home.join(
        ask("--show-toplevel")
            .and_then(name)
            .unwrap_or_else(|| "tree".into()),
    );
    let prefix = ask("--show-prefix");
    // Again when the branch it merges into was moved by somebody else meanwhile.
    for _ in 0..3 {
        let verdict = checked(check, job, cwd, &dir, &prefix, shared);
        clear(cwd, &home);
        if let Some(v) = verdict {
            return v;
        }
    }
    let into = check.merge_into.as_deref().unwrap_or_default();
    broken(format!("{into} kept changing while this was checked"))
}

/// What a `git` command that has to succeed prints.
fn said(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.stdin(Stdio::null()).output();
    let out = out.map_err(|e| format!("could not run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(last_lines(&out.stderr))
    }
}

fn tip_of(repo: &Path, branch: &str) -> Result<String, String> {
    let name = format!("refs/heads/{branch}^{{commit}}");
    said(
        git(repo)
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(name),
    )
    .map_err(|_| format!("there is no branch {branch} to merge into"))
}

/// A branch somebody has checked out is not moved: their files would stay
/// behind, and their next commit would undo what landed.
fn free(repo: &Path, branch: &str) -> Result<(), String> {
    let list = said(git(repo).args(["worktree", "list", "--porcelain"]))?;
    let mut at = "";
    for line in list.lines() {
        if let Some(dir) = line.strip_prefix("worktree ") {
            at = dir;
        } else if line.strip_prefix("branch refs/heads/") == Some(branch) {
            return Err(format!(
                "{branch} is checked out in {}, and atrium does not change a branch somebody \
                 works on: switch that folder to another one",
                crate::fleet::sanitize(at)
            ));
        }
    }
    Ok(())
}

/// Have the branch of `merge_into` there before the fleet starts: made off `HEAD`
/// when there is none. What the human should know of one there was, or why it
/// will not do.
pub fn prepare(repo: &Path, branch: &str) -> Result<Option<String>, String> {
    said(
        git(repo)
            .arg("check-ref-format")
            .arg(format!("refs/heads/{branch}")),
    )
    .map_err(|_| format!("{branch:?} cannot be the name of a branch"))?;
    free(repo, branch)?;
    if tip_of(repo, branch).is_err() {
        said(git(repo).args(["branch", "--no-track", branch, "HEAD"]))?;
        return Ok(None);
    }
    let range = format!("HEAD..refs/heads/{branch}");
    let ahead = said(git(repo).args(["rev-list", "--count"]).arg(range))?;
    Ok((ahead != "0").then(|| {
        format!(
            "{branch} already has {ahead} commit(s) that are not in what you have checked out: the \
             agents start without them"
        )
    }))
}

/// Merge the job's commit into what is checked out at `dir`: the merge, or how it
/// went wrong.
pub(super) fn merge(
    dir: &Path,
    into: &str,
    job: &Job,
    until: Instant,
    with: &Shared,
) -> Result<String, Box<Verdict>> {
    // In that checkout or nowhere: were it gone, git would go up to the
    // repository it may be inside of, and merge there.
    let here = || {
        let mut c = git(dir);
        c.env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap_or(dir));
        c
    };
    let mut m = here();
    // Who has told git no name can still have a merge.
    let named = std::env::var_os("GIT_COMMITTER_EMAIL").is_some()
        || said(here().args(["config", "user.email"])).is_ok();
    if !named {
        m.args([
            "-c",
            "user.name=atrium",
            "-c",
            "user.email=atrium@localhost",
        ]);
    }
    let short: String = job.sha.chars().take(12).collect();
    let item = crate::fleet::sanitize(&job.key);
    m.args([
        "merge",
        "--no-ff",
        "--no-edit",
        "--no-gpg-sign",
        "--quiet",
        "-m",
    ]);
    m.arg(format!("Merge {item} ({short})")).arg(&job.sha);
    match exec(&mut m, until, with) {
        Ended::Exit(Some(0), _) => {
            said(here().args(["rev-parse", "HEAD"])).map_err(|e| Box::new(broken(e)))
        }
        Ended::Exit(_, last) => {
            let files = said(here().args(["diff", "--name-only", "--diff-filter=U"]));
            Err(Box::new(match files {
                Ok(files) if !files.is_empty() => Verdict {
                    last: last_lines(files.as_bytes()),
                    ..broken(format!("conflicts with {into}"))
                },
                _ => Verdict {
                    last,
                    ..broken(format!("could not be merged into {into}"))
                },
            }))
        }
        Ended::TimedOut(last) => Err(Box::new(Verdict {
            last,
            ..broken(format!("could not be merged into {into} in time"))
        })),
        Ended::Stopped => Err(Box::new(broken("stopped".to_string()))),
        Ended::Not(e) => Err(Box::new(broken(format!("could not run git: {e}")))),
    }
}

/// Move `branch` from `tip` to `merged`; `false` when it is not at `tip` any more.
fn land(repo: &Path, branch: &str, tip: &str, merged: &str) -> Result<bool, String> {
    free(repo, branch)?;
    let name = format!("refs/heads/{branch}");
    let moved = said(git(repo).args(["update-ref", "-m", "atrium: merged", &name, merged, tip]));
    match moved {
        Ok(_) => Ok(true),
        Err(_) if tip_of(repo, branch)? != tip => Ok(false),
        Err(why) => Err(format!("could not move {branch}: {why}")),
    }
}

/// Land what passed; `None` when the branch was moved meanwhile.
fn put(repo: &Path, branch: &str, r: &super::Ready, last: String) -> Option<Verdict> {
    match land(repo, branch, &r.tip, &r.merged) {
        Ok(true) => Some(Verdict {
            passed: true,
            how: format!("{}{}{}", r.how, super::landed_text(branch), &r.merged[..12]),
            last,
            ready: None,
        }),
        Ok(false) => None,
        Err(why) => Some(broken(why)),
    }
}

fn checked(
    check: &Check,
    job: &Job,
    cwd: &Path,
    dir: &Path,
    prefix: &Option<String>,
    shared: &Shared,
) -> Option<Verdict> {
    let started = Instant::now();
    let limit = Duration::from_secs(check.minutes * 60);
    let into = match &check.merge_into {
        Some(b) => match free(cwd, b).and_then(|()| tip_of(cwd, b)) {
            Ok(tip) => Some((b.as_str(), tip)),
            Err(why) => return Some(broken(why)),
        },
        None => None,
    };
    if let (Some((b, tip)), Some(r)) = (&into, &job.ready) {
        let there = || {
            said(
                git(cwd)
                    .args(["cat-file", "-e"])
                    .arg(format!("{}^{{commit}}", r.merged)),
            )
        };
        if r.tip == *tip && there().is_ok() {
            return put(cwd, b, r, String::new());
        }
    }
    if let Err(e) = std::fs::create_dir_all(dir.parent().unwrap_or(dir)) {
        return Some(broken(format!("could not make a checkout: {e}")));
    }
    let mut add = git(cwd);
    add.args(["worktree", "add", "--force", "--detach", "--quiet"]);
    add.arg(dir);
    add.arg(into.as_ref().map_or(&job.sha, |(_, tip)| tip));
    match exec(&mut add, started + limit, shared) {
        Ended::Exit(Some(0), _) => {}
        Ended::Exit(_, last) | Ended::TimedOut(last) => {
            return Some(Verdict {
                last,
                ..broken("could not check the commit out".to_string())
            })
        }
        Ended::Stopped => return Some(broken("stopped".to_string())),
        Ended::Not(e) => return Some(broken(format!("could not run git: {e}"))),
    }
    let landing = match into {
        Some((b, tip)) => match merge(dir, b, job, started + limit, shared) {
            Ok(merged) => Some((b, tip, merged)),
            Err(v) => return Some(*v),
        },
        None => None,
    };
    let at = dir.join(prefix.as_deref().unwrap_or(""));
    // A cargo path dependency on a repository beside this one is found beside
    // the checkout too, as for an agent's worktree.
    let _ = crate::worktree::junction_sibling_deps(
        cwd,
        &crate::worktree::WorktreePlan {
            name: String::new(),
            branch: String::new(),
            dir: at.clone(),
            agents: Vec::new(),
        },
    );
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("/bin/sh");
        c.arg("-c").arg(&check.command);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = crate::proc::helper("cmd");
        c.arg("/D").arg("/S").arg("/C");
        c.raw_arg(format!("\"{}\"", check.command));
        c
    };
    plain_env(&mut cmd);
    cmd.current_dir(&at)
        .env("ATRIUM_ITEM", &job.key)
        .env("ATRIUM_COMMIT", &job.sha);
    // Its builds draw on the session's one compile pool, like an agent's.
    if let Some((k, v)) = crate::buildpool::pane_env() {
        cmd.env(k, v);
    }
    let ended = exec(&mut cmd, started + limit, shared);
    let took = started.elapsed().as_secs();
    let how = format!("in {took}s");
    if let (Ended::Exit(Some(0), _), Some((b, tip, merged))) = (&ended, landing) {
        // Taken back, or given another commit, while it ran.
        if shared.stop.load(Ordering::SeqCst) {
            return Some(broken("stopped".to_string()));
        }
        let last = match ended {
            Ended::Exit(_, last) => last,
            _ => String::new(),
        };
        let ready = super::Ready { tip, merged, how };
        if check.wait_for_review && !job.approved {
            return Some(Verdict {
                passed: true,
                how: ready.how.clone(),
                last,
                ready: Some(ready),
            });
        }
        return put(cwd, b, &ready, last);
    }
    Some(match ended {
        Ended::Exit(Some(0), last) => Verdict {
            passed: true,
            how,
            last,
            ready: None,
        },
        Ended::Exit(code, last) => Verdict {
            passed: false,
            how: match code {
                Some(c) => format!("exit {c} after {took}s"),
                None => format!("killed by a signal after {took}s"),
            },
            last,
            ready: None,
        },
        Ended::TimedOut(last) => Verdict {
            passed: false,
            how: format!("took longer than {} min", check.minutes),
            last,
            ready: None,
        },
        Ended::Stopped => broken("stopped".to_string()),
        Ended::Not(e) => broken(format!("could not run it: {e}")),
    })
}

enum Ended {
    Exit(Option<i32>, String),
    TimedOut(String),
    Stopped,
    Not(std::io::Error),
}

/// Run `cmd` to its end, or to `until`, or until it is no longer wanted, and
/// leave nothing of its tree running.
fn exec(cmd: &mut Command, until: Instant, shared: &Shared) -> Ended {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A session of its own, as every pane is: one group to signal, and what the
    // memory guard and the crash watchdog find its processes by.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        extern "C" {
            fn setsid() -> i32;
        }
        // SAFETY: setsid is async-signal-safe and touches no Rust state.
        unsafe {
            cmd.pre_exec(|| {
                if setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Ended::Not(e),
    };
    let pid = child.id();
    // Windows has no group to signal: a job of its own, closed, ends the tree.
    let job = reap::SessionJob::create();
    reap::SessionJob::session().assign(pid);
    #[cfg(not(unix))]
    job.assign(pid);
    shared.pid.store(pid, Ordering::SeqCst);

    let kept = Arc::new(Mutex::new(Vec::new()));
    let (done, ends) = std::sync::mpsc::channel::<()>();
    let out = child
        .stdout
        .take()
        .map(|o| Box::new(o) as Box<dyn Read + Send>);
    let err = child
        .stderr
        .take()
        .map(|e| Box::new(e) as Box<dyn Read + Send>);
    for mut from in [out, err].into_iter().flatten() {
        let (kept, done) = (kept.clone(), done.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                if let Ok(mut k) = kept.lock() {
                    k.extend_from_slice(&buf[..n]);
                    let over = k.len().saturating_sub(KEEP);
                    k.drain(..over);
                }
            }
            drop(done);
        });
    }
    drop(done);

    let (mut code, mut late, mut stopped) = (None, false, false);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                code = status.code();
                break;
            }
            Ok(None) => {}
            Err(_) => break,
        }
        stopped = shared.stop.load(Ordering::SeqCst);
        late = Instant::now() >= until;
        if stopped || late {
            reap::term_tree(pid);
            let by = Instant::now() + reap::GRACE;
            while Instant::now() < by && matches!(child.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(20));
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // Whatever it left running goes with it.
    reap::kill_tree(pid);
    job.close();
    let _ = child.kill();
    let _ = child.wait();
    shared.pid.store(0, Ordering::SeqCst);
    // The readers end with the last holder of the pipes; one that got away is
    // not waited for.
    let _ = ends.recv_timeout(Duration::from_secs(1));
    let last = kept.lock().map(|k| last_lines(&k)).unwrap_or_default();
    if stopped {
        Ended::Stopped
    } else if late {
        Ended::TimedOut(last)
    } else {
        Ended::Exit(code, last)
    }
}

/// The last lines of an output, on one line and without what drives a terminal.
fn last_lines(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' if chars.peek() == Some(&'[') => {
                chars.next();
                while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
            }
            '\n' => plain.push('\n'),
            '\r' | '\t' => plain.push(' '),
            c if c.is_control() => {}
            c => plain.push(c),
        }
    }
    let lines: Vec<&str> = plain
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let joined = lines[lines.len().saturating_sub(LAST_LINES)..].join(" | ");
    let over = joined.chars().count().saturating_sub(LAST_CHARS);
    match over {
        0 => joined,
        _ => format!("…{}", joined.chars().skip(over + 1).collect::<String>()),
    }
}

/// Remove a session's folder of checkouts, and git's record of them.
fn clear(cwd: &Path, home: &Path) {
    let trees: Vec<PathBuf> = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        // Not the links to repositories beside this one.
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    let _ = std::fs::remove_dir_all(home);
    let _ = std::fs::remove_dir(home.parent().unwrap_or(home));
    // By name: a `prune` would also forget a worktree of the human's that is
    // only out of reach just now. Twice, for one git had not finished making.
    for tree in trees {
        let _ = git(cwd)
            .args(["worktree", "remove", "--force", "--force"])
            .arg(tree)
            .output();
    }
}

/// Remove what sessions that are gone left behind.
pub fn sweep(base: &Path, cwd: &Path) {
    let Ok(dirs) = std::fs::read_dir(base.join(DIR)) else {
        return;
    };
    for d in dirs.flatten() {
        let pid = d.file_name().to_str().and_then(|n| n.parse::<u32>().ok());
        if pid.is_some_and(|p| p != std::process::id() && !reap::pid_running(p)) {
            clear(cwd, &d.path());
        }
    }
}
