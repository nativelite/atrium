//! Proven done ([`atrium::proof`]): run the checks the board waits for, one at a
//! time, write what came of each on its item, and tell who it concerns. A
//! session with no `done_check` does none of it.

use super::stuck::{lead_of, pane_named_lead};
use super::RunState;
use crate::ctl_server::pane_label;
use crate::*;
use atrium::proof::run::{self, Running};
use atrium::proof::{Job, Returned, Verdict};

/// The loop's side of it.
#[derive(Default)]
pub(super) struct Watch {
    running: Option<Running>,
    restored: bool,
}

impl Watch {
    /// The process group a check runs in.
    pub(super) fn pid(&self) -> Option<u32> {
        self.running.as_ref()?.pid()
    }
}

impl RunState<'_> {
    pub(super) fn proof_tick(&mut self) {
        let Some(check) = self.mods.proof.check().cloned() else {
            return;
        };
        let Ok(cwd) = std::env::current_dir() else {
            return;
        };
        let now = atrium::session_store::now_ms();
        if !self.proof.restored {
            self.proof.restored = true;
            let base = std::path::PathBuf::from(&check.base);
            let here = cwd.clone();
            let _ = std::thread::Builder::new()
                .name("atrium-sweep".to_string())
                .spawn(move || run::sweep(&base, &here));
            let resolve = |commit: &str| run::resolve(&cwd, commit);
            for (key, fields) in self.mods.proof.restore(&self.board.list(), &resolve) {
                // Whose it is stays: they are told how it went.
                let by = self.board.get(&key).and_then(|e| e.updated_by.clone());
                self.board.set(&key, &fields, by.as_deref(), now);
            }
        }
        for back in self.mods.proof.returned() {
            self.review_say(&back);
        }
        if let Some(running) = &self.proof.running {
            if !self.mods.proof.wants(running.ticket) {
                running.cancel();
            }
            let Some(verdict) = running.poll() else {
                return;
            };
            let ticket = running.ticket;
            self.proof.running = None;
            if let Some((job, fields)) = self.mods.proof.settle(ticket, &verdict) {
                self.board.set(&job.key, &fields, Some("atrium"), now);
                let records = &mut self.mods.records;
                // Not the branch: records hold no names of the project's.
                let how = match verdict.kind() {
                    "MergeConflict" => "",
                    _ => verdict.how.split(';').next().unwrap_or_default(),
                };
                records.verdict(&job.key, verdict.kind(), how, "atrium", now);
                self.proof_say(&job, &verdict);
            }
        }
        if let Some(job) = self.mods.proof.next() {
            match Running::start(&check, job, &cwd) {
                Ok(running) => self.proof.running = Some(running),
                Err(e) => {
                    self.flash = Some((format!("the check could not start: {e}"), Instant::now()))
                }
            }
        }
    }

    /// Whose work it is, while they are here, and who leads them.
    fn concerned(&self, job: &Job) -> (Option<String>, Option<String>) {
        // The board names a pane by its role, or `pane <n>`, counted from 1.
        let who = self.windows.iter().flat_map(|w| &w.panes).find(|p| {
            !p.exited
                && match &p.role {
                    Some(role) => *role == job.by,
                    None => job.by == format!("pane {}", p.agent_id.0 + 1),
                }
        });
        let owner = who.map(|p| pane_label(p.agent_id, p.role.as_deref()));
        let lead = match who {
            Some(p) => lead_of(&self.windows, p.agent_id),
            // Reaped before its check was over: the work is the lead's to place.
            None => {
                pane_named_lead(&self.windows).map(|p| pane_label(p.agent_id, p.role.as_deref()))
            }
        };
        (owner, lead)
    }

    /// A reviewer sent it back.
    fn review_say(&mut self, back: &Returned) {
        let job = &back.job;
        let (owner, lead) = self.concerned(job);
        let sha: String = job.sha.chars().take(12).collect();
        let to: Vec<String> = owner.into_iter().chain(lead).collect();
        let msg = format!(
            "{} is not done: {} reviewed {sha} and sent it back. Fix it, commit, and set \
             status=DONE with the new commit",
            job.key, back.by
        );
        let kind = match to.is_empty() {
            true => atrium::bus::Kind::DecisionNeeded,
            false => atrium::bus::Kind::Fyi,
        };
        let mut fields = vec![
            ("item".to_string(), job.key.clone()),
            ("commit".to_string(), job.sha.clone()),
            ("msg".to_string(), msg),
        ];
        if !back.findings.is_empty() {
            let what = format!("what is wrong: {}", back.findings);
            fields.push(("detail".to_string(), what));
        }
        if !to.is_empty() {
            fields.push(("to".to_string(), to.join(",")));
        }
        self.flash = Some((
            format!("{} was sent back by {}", job.key, back.by),
            Instant::now(),
        ));
        self.post(kind, "review-failed", &fields, &format!("sha={sha}"));
    }

    fn proof_say(&mut self, job: &Job, v: &Verdict) {
        let (owner, lead) = self.concerned(job);
        let sha: String = job.sha.chars().take(12).collect();
        let into = self.mods.proof.check().and_then(|c| c.merge_into.clone());
        // Nothing the agent did, and nothing it can put right.
        let not_run = v.kind() == "CheckNotRun";
        let waits = v.ready.is_some();
        let (msg, to) = if let (true, Some(b)) = (waits, &into) {
            let (key, by) = (&job.key, &job.by);
            let msg = format!(
                "{key} waits for a review: the check passed on {sha} merged into {b}. Have \
                 somebody other than {by} read git diff {b}...{sha}, then: atrium ctl board set \
                 {key} review=pass commit={sha} (that merges it), or review=fail commit={sha} \
                 findings=\"<what is wrong>\""
            );
            (msg, lead.or(owner))
        } else if v.passed {
            // The owner has nothing to do about it; whoever waits for it has.
            let msg = format!("{} is DONE: the check passed on {sha} {}", job.key, v.how);
            (msg, lead.or(owner))
        } else {
            let (key, how) = (&job.key, &v.how);
            let again = "commit, and set status=DONE with the new commit";
            let msg = match (&into, v.kind()) {
                (_, "CheckNotRun") => format!(
                    "{key} is not done: its check could not be made ({how}). Once that is put \
                     right, set status=DONE again"
                ),
                (Some(b), "MergeConflict") => format!(
                    "{key} is not done: {sha} {how}. Merge {b} into your branch (git merge {b}), \
                     settle the conflicts, {again}"
                ),
                (Some(b), _) => format!(
                    "{key} is not done: the check failed on {sha} merged into {b} ({how}). Merge \
                     {b} into your branch (git merge {b}), fix it there, {again}"
                ),
                (None, _) => {
                    format!("{key} is not done: the check failed on {sha} ({how}). Fix it, {again}")
                }
            };
            let to: Vec<String> = owner.into_iter().chain(lead).collect();
            (msg, (!to.is_empty()).then(|| to.join(",")))
        };
        let short = match v.passed {
            true if waits => format!("{} passed its check and waits for a review", job.key),
            true => format!("{} is DONE: its check passed", job.key),
            false if not_run => format!("{} is not done: {}", job.key, v.how),
            false => format!("{} is not done: its check failed ({})", job.key, v.how),
        };
        self.flash = Some((short, Instant::now()));
        let kind = match (v.passed, &to) {
            // Nobody here to act on it: the human's.
            (_, None) if waits => atrium::bus::Kind::DecisionNeeded,
            (false, None) => atrium::bus::Kind::DecisionNeeded,
            _ if not_run => atrium::bus::Kind::DecisionNeeded,
            _ => atrium::bus::Kind::Fyi,
        };
        let mut fields = vec![
            ("item".to_string(), job.key.clone()),
            ("commit".to_string(), job.sha.clone()),
            ("msg".to_string(), msg),
        ];
        if !v.passed && !v.last.is_empty() {
            let what = match v.kind() {
                "MergeConflict" => "in",
                _ => "last lines",
            };
            fields.push(("detail".to_string(), format!("{what}: {}", v.last)));
        }
        fields.extend(to.map(|to| ("to".to_string(), to)));
        let detail = format!("sha={sha} {}", v.how);
        let verb = if waits {
            "review-needed"
        } else if v.passed {
            "check-passed"
        } else {
            "check-failed"
        };
        self.post(kind, verb, &fields, &detail);
    }
}
