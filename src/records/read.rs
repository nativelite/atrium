//! What a claim's transcripts and commit say, and the lines written of it.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use json::{Number, Value};

use super::{int, object, s, strings, Book, Claim, Pending, Said, Share};
use crate::cost::{self, Part};

/// Prices are built in; a record says which.
const PRICES: &str = concat!("atrium-", env!("CARGO_PKG_VERSION"));

/// Micro-cents in a dollar.
const MICRO_CENTS: f64 = 100_000_000.0;

/// What an agent spent since its last record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spend {
    own: Part,
    subagents: Part,
    /// What the agent ran last, for an item with no spend of its own.
    last_model: Option<String>,
}

impl Spend {
    fn model(&self) -> Option<&str> {
        self.own.main_model().or(self.last_model.as_deref())
    }
}

/// A session's transcript, looked for when it is wanted: the loop's own list
/// learns of a new one only after a while. The longest, if a session has two.
fn transcript(session: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let name = format!("{session}.jsonl");
    let dirs = roots
        .iter()
        .filter_map(|r| std::fs::read_dir(r).ok())
        .flatten();
    dirs.flatten()
        .map(|d| d.path().join(&name))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.len(), p)))
        .max()
        .map(|(_, p)| p)
}

/// What the sessions and their subagents spent since the last record; `marks`
/// moves on. `None` when there was no transcript to read.
fn spend(
    sessions: &[String],
    roots: &[PathBuf],
    marks: &mut BTreeMap<String, u64>,
) -> Option<Spend> {
    let mut read = |file: &Path, name: String| {
        let bytes = std::fs::read(file).ok()?;
        let mark = marks.entry(name).or_default();
        let (part, seen, last) = cost::after(&String::from_utf8_lossy(&bytes), *mark);
        *mark = seen.max(*mark);
        Some((part, last))
    };
    let mut out: Option<Spend> = None;
    for id in sessions {
        let Some(file) = transcript(id, roots) else {
            continue;
        };
        let Some((own, last)) = read(&file, id.clone()) else {
            continue;
        };
        let to = out.get_or_insert_with(Spend::default);
        to.own.add(&own);
        to.last_model = last.or(to.last_model.take());
        let dir = std::fs::read_dir(file.with_extension("").join("subagents"));
        for path in dir.into_iter().flatten().flatten().map(|e| e.path()) {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            if path.extension().is_some_and(|e| e == "jsonl") {
                if let Some((part, _)) = read(&path, format!("{id}/{stem}")) {
                    to.subagents.add(&part);
                }
            }
        }
    }
    out
}

/// How big a commit is and what it says it is; not what is in it.
fn change(repo: &Path, commit: &str) -> Option<Value> {
    let sha = crate::proof::run::resolve(repo, commit).ok()?;
    let out = crate::proof::run::git(repo)
        .args(["show", "--no-ext-diff", "--no-textconv", "--no-renames"])
        .args(["-m", "--first-parent", "--numstat", "--format=%s"])
        .arg(sha)
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(change_of(&String::from_utf8_lossy(&out.stdout)))
}

/// `feat(ctl)!: …` is a `feature`. Only the usual words: anything else could say
/// what the work is about.
fn prefix(subject: &str) -> Option<&'static str> {
    let (head, _) = subject.split_once(':')?;
    let word = head.split('(').next()?.trim_end_matches('!');
    Some(match word.to_ascii_lowercase().as_str() {
        "feat" | "feature" => "feature",
        "fix" | "bugfix" | "hotfix" => "fix",
        "doc" | "docs" => "docs",
        "test" | "tests" => "test",
        "refactor" => "refactor",
        "perf" => "perf",
        "chore" => "chore",
        "build" => "build",
        "ci" => "ci",
        "style" => "style",
        "revert" => "revert",
        _ => return None,
    })
}

pub(super) fn change_of(show: &str) -> Value {
    let mut lines = show.lines();
    let kind = lines.next().and_then(prefix);
    let (mut files, mut added, mut removed) = (0, 0, 0);
    let mut by_ext: BTreeMap<String, u64> = BTreeMap::new();
    for line in lines {
        let mut cols = line.splitn(3, '\t');
        let (Some(a), Some(r), Some(path)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        // `-` of a binary file.
        let n = |c: &str| c.parse::<u64>().unwrap_or(0);
        files += 1;
        added += n(a);
        removed += n(r);
        let ext = Path::new(path.trim_end_matches('"')).extension();
        if let Some(ext) = ext.and_then(|e| e.to_str()) {
            let known = ext.len() <= 12 && ext.bytes().all(|b| b.is_ascii_alphanumeric());
            if known {
                *by_ext.entry(ext.to_ascii_lowercase()).or_default() += n(a) + n(r) + 1;
            }
        }
    }
    let ext = by_ext.iter().max_by_key(|(_, n)| **n).map(|(e, _)| s(e));
    object(vec![
        ("kind", kind.map_or(Value::Null, s)),
        ("files", int(files)),
        ("lines_added", int(added)),
        ("lines_removed", int(removed)),
        ("main_extension", ext.unwrap_or(Value::Null)),
    ])
}

/// An agent's own spend and its subagents'.
fn whole(spend: Option<&Spend>) -> Option<Part> {
    spend.map(|x| {
        let mut all = x.own.clone();
        all.add(&x.subagents);
        all
    })
}

fn micro_cents(usd: Option<f64>) -> Value {
    usd.map_or(Value::Null, |u| int((u * MICRO_CENTS).round() as u64))
}

/// What a review cost, or work on no item; `None` when nothing was spent. An agent
/// whose spend cannot be read has a line that says so.
fn share_line(run: &str, x: &Share, spend: Option<&Spend>) -> Option<Value> {
    let all = whole(spend);
    let spent = match &all {
        Some(part) => !part.models.is_empty(),
        None => x.vendor != "claude" && crate::bind::is_agent_stem(&x.vendor),
    };
    if !spent {
        return None;
    }
    let mut line = vec![
        (
            "event",
            s(if x.reviewed.is_some() {
                "review"
            } else {
                "rest"
            }),
        ),
        ("ts_ms", int(x.at_ms)),
        ("run_id", s(run)),
    ];
    if let Some((item, attempt)) = &x.reviewed {
        line.push(("task_id", s(item)));
        line.push(("attempt", int(*attempt)));
    }
    line.extend([
        ("node_id", s(&x.agent)),
        ("vendor", s(&x.vendor)),
        ("model", spend.and_then(Spend::model).map_or(Value::Null, s)),
        (
            "cost_micro_cents",
            micro_cents(all.as_ref().and_then(Part::usd)),
        ),
        ("price_table_version", s(PRICES)),
    ]);
    Some(object(line))
}

fn attempt_line(run: &str, c: &Claim, spend: Option<&Spend>, change: Option<Value>) -> Value {
    let all = whole(spend);
    let tokens = all.as_ref().map(Part::tokens);
    let count = |f: fn(&cost::Tokens) -> u64| tokens.as_ref().map_or(Value::Null, |t| int(f(t)));
    let usd = all.as_ref().and_then(Part::usd);
    let opt = |v: Option<&str>| v.map_or(Value::Null, s);
    let models = all.iter().flat_map(|p| p.models.keys());
    object(vec![
        ("event", s("attempt")),
        ("ts_ms", int(c.at_ms)),
        ("run_id", s(run)),
        ("task_id", s(&c.item)),
        ("attempt", int(c.attempt)),
        ("node_id", s(&c.agent)),
        ("vendor", s(&c.vendor)),
        ("model", opt(spend.and_then(Spend::model))),
        ("models", Value::Array(models.map(|m| s(m)).collect())),
        (
            "prompt_tokens",
            count(|t| t.input + t.cache_write_5m + t.cache_write_1h + t.cache_read),
        ),
        ("cached_tokens", count(|t| t.cache_read)),
        ("completion_tokens", count(|t| t.output)),
        ("cost_micro_cents", micro_cents(usd)),
        ("price_table_version", s(PRICES)),
        ("latency_ms", c.took_ms.map_or(Value::Null, int)),
        ("facets", strings(&c.facets)),
        ("also_open", int(c.also_open as u64)),
        ("will_check", Value::Bool(c.checked)),
        ("commit", opt(c.commit.as_deref())),
        ("change", change.unwrap_or(Value::Null)),
    ])
}

fn verdict_line(run: &str, v: &Said) -> Value {
    object(vec![
        ("event", s("verdict")),
        ("ts_ms", int(v.at_ms)),
        ("run_id", s(run)),
        ("task_id", s(&v.item)),
        ("attempt", int(v.attempt)),
        ("verdict", s(&v.verdict)),
        ("how", s(&v.how)),
        ("by", s(&v.by)),
    ])
}

/// Read what `pending` needs and append it all to `file`; the new marks. `roots`
/// hold claude's project folders.
pub fn write(
    file: &Path,
    repo: &Path,
    roots: &[PathBuf],
    book: &Book,
    pending: &Pending,
) -> std::io::Result<BTreeMap<String, u64>> {
    let mut marks = book.marks.clone();
    let run = &book.run;
    let mut text = String::new();
    for c in &pending.claims {
        let spend = spend(&c.sessions, roots, &mut marks);
        let change = c.commit.as_deref().and_then(|c| change(repo, c));
        text.push_str(&attempt_line(run, c, spend.as_ref(), change).to_string());
        text.push('\n');
    }
    for v in &pending.said {
        text.push_str(&verdict_line(run, v).to_string());
        text.push('\n');
    }
    // After the claims: what an agent spent on an item it finished is that item's.
    for x in &pending.shares {
        let spend = spend(&x.sessions, roots, &mut marks);
        if let Some(line) = share_line(run, x, spend.as_ref()) {
            text.push_str(&line.to_string());
            text.push('\n');
        }
    }
    if !text.is_empty() {
        append(file, &text)?;
    }
    Ok(marks)
}

/// In one write, so two sessions' lines do not mix; for this user alone.
fn append(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        crate::session_store::ensure_private_dir(dir)?;
    }
    let mut open = std::fs::OpenOptions::new();
    open.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    open.open(file)?.write_all(text.as_bytes())
}

/// Dollars, of a record's micro-cents.
pub(super) fn dollars(v: &Value) -> Option<f64> {
    match v {
        Value::Number(Number::Int(n)) => Some(*n as f64 / MICRO_CENTS),
        _ => None,
    }
}
