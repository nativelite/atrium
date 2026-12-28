//! Task records ([`atrium::records`]): once a second, note which panes there
//! are, and have a thread read and write what the board's items left to be
//! recorded. A session without `"record": true` does none of it.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, TryRecvError};

use super::RunState;
use crate::ctl_server::{is_claude_pane, pane_label};
use crate::*;
use atrium::records::{Claim, Said};

const TICK_MS: u64 = 1_000;

type Written = std::io::Result<BTreeMap<String, u64>>;

/// The loop's side of it.
#[derive(Default)]
pub(super) struct Watch {
    tick_at: u64,
    writing: Option<Receiver<Written>>,
    failed: bool,
}

/// Where this project's records are.
pub(crate) fn file() -> Option<std::path::PathBuf> {
    let root = atrium::session_store::state_root()?;
    let project = atrium::session_store::project_id(&std::env::current_dir().ok()?);
    Some(atrium::session_store::project_dir(&root, &project).join(atrium::records::FILE))
}

impl RunState<'_> {
    pub(super) fn records_tick(&mut self) {
        if !self.mods.records.on() {
            return;
        }
        let now = atrium::session_store::now_ms();
        if now.saturating_sub(self.records.tick_at) < TICK_MS {
            return;
        }
        self.records.tick_at = now;
        for p in self.windows.iter().flat_map(|w| &w.panes) {
            if p.exited || p.placeholder {
                continue;
            }
            let vendor = if is_claude_pane(p) {
                "claude".to_string()
            } else {
                let program = p.argv.first().map(String::as_str).unwrap_or(&p.title);
                atrium::bind::command_stem(program)
            };
            // Only claude's transcripts say what was spent.
            let session = p.session_id.as_deref().filter(|_| vendor == "claude");
            let name = pane_label(p.agent_id, p.role.as_deref());
            self.mods.records.seen(&name, &vendor, session, now);
        }
        if let Some(rx) = &self.records.writing {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(Ok(marks)) => {
                    if let Some(book) = &mut self.mods.records.book {
                        book.marks = marks;
                    }
                }
                Ok(Err(e)) => self.records_failed(&e.to_string()),
                Err(TryRecvError::Disconnected) => self.records_failed("the writer stopped"),
            }
            self.records.writing = None;
            atrium::records::set_session(self.mods.records.book.clone());
        }
        let (claims, said) = self.mods.records.take();
        if claims.is_empty() && said.is_empty() {
            return;
        }
        atrium::records::set_session(self.mods.records.book.clone());
        self.records.writing = start(&self.mods.records, claims, said);
        if self.records.writing.is_none() {
            self.records_failed("no folder to keep them in");
        }
    }

    /// Said once: the work goes on without its records.
    fn records_failed(&mut self, why: &str) {
        if !std::mem::replace(&mut self.records.failed, true) {
            self.flash = Some((
                format!("task records are not being written: {why}"),
                Instant::now(),
            ));
        }
    }

    /// The session ends: wait a little for what is being written, and write what
    /// is left, so the last items are in.
    pub(super) fn records_flush(&mut self) {
        for _ in 0..2 {
            if let Some(rx) = self.records.writing.take() {
                if let Ok(Ok(marks)) = rx.recv_timeout(Duration::from_secs(3)) {
                    if let Some(book) = &mut self.mods.records.book {
                        book.marks = marks;
                    }
                }
            }
            let (claims, said) = self.mods.records.take();
            if claims.is_empty() && said.is_empty() {
                break;
            }
            self.records.writing = start(&self.mods.records, claims, said);
        }
        if self.mods.records.on() {
            atrium::records::set_session(self.mods.records.book.clone());
        }
    }
}

/// Transcripts can be large and git slow: not on the loop's thread.
fn start(
    recorder: &atrium::records::Recorder,
    claims: Vec<Claim>,
    said: Vec<Said>,
) -> Option<Receiver<Written>> {
    let book = recorder.book.clone()?;
    let file = file()?;
    let repo = std::env::current_dir().ok()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("atrium-records".to_string())
        .spawn(move || {
            let mut roots: Vec<_> = atrium::vendors::vendor_root(agsess::Vendor::ClaudeCode)
                .into_iter()
                .collect();
            roots.extend(atrium::config::get().alias_transcript_roots());
            let done = atrium::records::read::write(&file, &repo, &roots, &book, &claims, &said);
            let _ = tx.send(done);
        })
        .ok()?;
    Some(rx)
}
