//! A fleet's spending limits. Off unless the fleet file sets one
//! (`budget_usd`) or the human types one (`Ctrl+A : budget 40`).
//!
//! What was spent comes from each claude pane's mod, which reports Claude
//! Code's own figure for its session; a pane without a working mod is priced
//! from its transcript ([`crate::cost`]). The [`Book`] is what lasts: it keeps
//! what panes that are gone spent, and is saved with the session, so neither a
//! respawn nor a recovery starts the count again.
//!
//! Nothing here reads a clock, a file or a pane.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use json::{Number, Value};

/// The share of a limit at which it is first remarked on.
const NEAR: f64 = 0.8;

/// How many unpriced readings in a row make a pane one that is not counted.
const GAP: u32 = 2;

/// What one session has been charged for.
#[derive(Debug, Clone, Default, PartialEq)]
struct Seen {
    /// The last total its mod reported.
    reported: f64,
    /// The last total read from its transcript.
    read: Option<f64>,
    /// Charged from the transcript since the mod last reported.
    ahead: f64,
    /// When the engine's count behind `reported` began, as its mod said
    /// (`report since=`). `None`: never said.
    since: Option<u64>,
}

/// What an agent spent: itself, and the agents it started.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Spent {
    own: f64,
    under: f64,
}

/// The limits and what was spent, saved in the session snapshot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Book {
    /// The whole fleet's limit, in dollars.
    pub fleet: Option<f64>,
    /// Limits by agent name; each covers the agents it starts too.
    pub agents: BTreeMap<String, f64>,
    /// Pause agents this many minutes after a limit is reached. `None`: never.
    pub stop_after_min: Option<u64>,
    total: f64,
    spent: BTreeMap<String, Spent>,
    sessions: BTreeMap<String, Seen>,
}

/// How far along a limit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Near,
    Reached,
}

/// A limit that has just been neared or reached. `who` is `None` for the fleet's.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub who: Option<String>,
    pub level: Level,
    pub spent: f64,
    pub limit: f64,
}

/// The book, and what this process knows of its panes.
#[derive(Debug, Default)]
pub struct Budget {
    pub book: Book,
    /// The last total each pane's present process reported.
    panes: HashMap<usize, f64>,
    said: HashMap<Option<String>, Level>,
    /// How many readings in a row could not be priced.
    unpriced: HashMap<usize, u32>,
    /// Since when each pane has been over a limit that pauses.
    over: HashMap<usize, u64>,
    held: HashSet<usize>,
}

fn level(spent: f64, limit: f64) -> Option<Level> {
    if spent >= limit {
        Some(Level::Reached)
    } else if spent >= limit * NEAR {
        Some(Level::Near)
    } else {
        None
    }
}

/// `$40`, `$12.40`.
pub fn dollars(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("${v:.0}")
    } else {
        format!("${v:.2}")
    }
}

/// Is `v` a limit: a positive, finite number of dollars?
pub fn is_limit(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

impl Book {
    /// Is any limit set?
    pub fn on(&self) -> bool {
        self.fleet.is_some() || !self.agents.is_empty()
    }

    /// The terms, for the launch banner and the recovery notice.
    pub fn describe(&self) -> Option<String> {
        if !self.on() {
            return None;
        }
        let mut limits: Vec<String> = Vec::new();
        limits.extend(self.fleet.map(|l| format!("{} for the fleet", dollars(l))));
        for (name, l) in &self.agents {
            limits.push(format!(
                "{} for {}",
                dollars(*l),
                crate::fleet::sanitize(name)
            ));
        }
        let then = match self.stop_after_min {
            Some(m) => format!("no new agents, and running ones are paused {m} min later"),
            None => "no new agents; running ones go on".to_string(),
        };
        let so_far = if self.total > 0.0 {
            format!(", {} spent so far", dollars(self.total))
        } else {
            String::new()
        };
        Some(format!(
            "budget {}{so_far} (told at 80%; at the limit: {then})",
            limits.join(", ")
        ))
    }

    fn charge(&mut self, chain: &[String], usd: f64) {
        self.total += usd;
        for (i, name) in chain.iter().enumerate() {
            let s = self.spent.entry(name.clone()).or_default();
            if i == 0 {
                s.own += usd;
            } else {
                s.under += usd;
            }
        }
    }

    fn spent_by(&self, name: &str) -> f64 {
        self.spent.get(name).map_or(0.0, |s| s.own + s.under)
    }

    /// Every limit with what counts against it, the fleet's first.
    fn limits(&self) -> Vec<(Option<String>, f64, f64)> {
        self.fleet
            .map(|l| (None, self.total, l))
            .into_iter()
            .chain(
                self.agents
                    .iter()
                    .map(|(n, l)| (Some(n.clone()), self.spent_by(n), *l)),
            )
            .collect()
    }

    pub fn to_json(&self) -> Value {
        let num = |v: f64| Value::Number(Number::Float(v));
        let opt = |v: Option<f64>| v.map_or(Value::Null, num);
        let list = |v: Vec<Value>| Value::Array(v);
        let field = |k: &str, v: Value| (k.to_string(), v);
        Value::Object(vec![
            field("fleet", opt(self.fleet)),
            field(
                "agents",
                list(
                    self.agents
                        .iter()
                        .map(|(n, l)| list(vec![Value::String(n.clone()), num(*l)]))
                        .collect(),
                ),
            ),
            field("stop_after_min", opt(self.stop_after_min.map(|m| m as f64))),
            field("total", num(self.total)),
            field(
                "spent",
                list(
                    self.spent
                        .iter()
                        .map(|(n, s)| {
                            list(vec![Value::String(n.clone()), num(s.own), num(s.under)])
                        })
                        .collect(),
                ),
            ),
            field(
                "sessions",
                list(
                    self.sessions
                        .iter()
                        .map(|(id, s)| {
                            list(vec![
                                Value::String(id.clone()),
                                num(s.reported),
                                opt(s.read),
                                num(s.ahead),
                                s.since
                                    .and_then(|t| i64::try_from(t).ok())
                                    .map_or(Value::Null, |t| Value::Number(Number::Int(t))),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }

    /// Strict: `None` for anything that is not a book, so a damaged limit fails
    /// the recovery rather than reading as no limit.
    pub fn from_json(v: &Value) -> Option<Book> {
        fn amount(v: &Value) -> Option<f64> {
            v.as_f64().filter(|n| n.is_finite() && *n >= 0.0)
        }
        fn opt(v: &Value) -> Option<Option<f64>> {
            match v {
                Value::Null => Some(None),
                v => amount(v).map(Some),
            }
        }
        // Each row is a name and then its figures.
        fn rows(v: &Value) -> Option<Vec<(String, &[Value])>> {
            v.as_array()?
                .iter()
                .map(|r| {
                    let (name, rest) = r.as_array()?.split_first()?;
                    Some((name.as_str()?.to_string(), rest))
                })
                .collect()
        }
        let limit = |v: f64| is_limit(v).then_some(v);
        let fleet = match opt(v.get("fleet")?)? {
            Some(l) => Some(limit(l)?),
            None => None,
        };
        let mut book = Book {
            fleet,
            stop_after_min: opt(v.get("stop_after_min")?)?.map(|m| m as u64),
            total: amount(v.get("total")?)?,
            ..Book::default()
        };
        for (name, r) in rows(v.get("agents")?)? {
            let [l] = r else { return None };
            book.agents.insert(name, limit(amount(l)?)?);
        }
        for (name, r) in rows(v.get("spent")?)? {
            let [own, under] = r else { return None };
            let (own, under) = (amount(own)?, amount(under)?);
            book.spent.insert(name, Spent { own, under });
        }
        for (id, r) in rows(v.get("sessions")?)? {
            // A row without `since` is from before it was kept.
            let (reported, read, ahead, since) = match r {
                [reported, read, ahead] => (reported, read, ahead, None),
                [reported, read, ahead, Value::Null] => (reported, read, ahead, None),
                [reported, read, ahead, since] => {
                    let t = since.as_i64().and_then(|t| u64::try_from(t).ok())?;
                    (reported, read, ahead, Some(t))
                }
                _ => return None,
            };
            let seen = Seen {
                reported: amount(reported)?,
                read: opt(read)?,
                ahead: amount(ahead)?,
                since,
            };
            book.sessions.insert(id, seen);
        }
        Some(book)
    }
}

impl Budget {
    pub fn new(book: Book) -> Budget {
        Budget {
            book,
            ..Budget::default()
        }
    }

    /// The pane's mod reported its session's total. `chain` is the pane's name
    /// and then its parent's, up to the root.
    ///
    /// The total grows within one process: a total below the last one is a new
    /// count, charged whole. A new process under the same pane or session may
    /// carry it on or start from nothing, and its first total settles which by
    /// `since`, when the engine's count began (`report since=`): the same as
    /// the session's last for a count carried on, another for one that started
    /// over, charged whole. Without it, a first total above the last is taken
    /// as carried on, and a resumed session that started over and already
    /// spent past its old total is charged too little.
    pub fn reported(
        &mut self,
        pane: usize,
        session: Option<&str>,
        chain: &[String],
        total: f64,
        since: Option<u64>,
    ) {
        if !self.book.on() || !total.is_finite() || total < 0.0 {
            return;
        }
        let key = session.map_or_else(|| format!("pane {pane}"), str::to_string);
        let seen = self.book.sessions.entry(key).or_default();
        let this_process = self.panes.get(&pane).copied();
        let last = this_process.unwrap_or(seen.reported);
        // Only a new process's first total is in doubt: within one, the total
        // grows and a drop is a new count.
        let started_over = this_process.is_none()
            && matches!((since, seen.since), (Some(now), Some(was)) if now != was);
        if since.is_some() {
            seen.since = since;
        }
        let mut usd = total - last;
        if usd < 0.0 || started_over {
            usd = total;
            seen.ahead = 0.0;
        }
        // What the transcript already had is not charged again.
        let already = usd.min(seen.ahead);
        seen.ahead -= already;
        seen.reported = total;
        // It covers all the transcript holds by now, read or not: the next
        // reading is where counting from the transcript goes on.
        if total != last {
            seen.read = None;
        }
        self.panes.insert(pane, total);
        self.unpriced.remove(&pane);
        self.book.charge(chain, usd - already);
    }

    /// Has the pane's present process reported a total?
    pub fn heard(&self, pane: usize) -> bool {
        self.panes.contains_key(&pane)
    }

    /// The session's transcript prices at `total`; `None` when it cannot be
    /// priced. True once, when the pane is found not to be counted: at the second
    /// such reading, since a new pane's mod may be about to report.
    pub fn read(
        &mut self,
        pane: usize,
        session: &str,
        chain: &[String],
        total: Option<f64>,
    ) -> bool {
        if !self.book.on() {
            return false;
        }
        let Some(total) = total else {
            let n = self.unpriced.entry(pane).or_insert(0);
            *n = n.saturating_add(1);
            return *n == GAP;
        };
        self.unpriced.remove(&pane);
        let seen = self.book.sessions.entry(session.to_string()).or_default();
        // The mod counted this session until now: its transcript starts here.
        let last = match seen.read {
            Some(last) => last,
            None if seen.reported > 0.0 || self.panes.contains_key(&pane) => total,
            None => 0.0,
        };
        let usd = (total - last).max(0.0);
        seen.read = Some(total);
        seen.ahead += usd;
        self.book.charge(chain, usd);
        false
    }

    /// The pane's process ended or was replaced.
    pub fn forget(&mut self, pane: usize) {
        self.panes.remove(&pane);
        self.unpriced.remove(&pane);
        self.over.remove(&pane);
        self.held.remove(&pane);
    }

    /// Limits neared or reached since this was last asked, each said once until
    /// it is raised.
    pub fn notices(&mut self) -> Vec<Notice> {
        let limits = self.book.limits();
        self.said
            .retain(|who, _| limits.iter().any(|(w, _, _)| w == who));
        let mut out = Vec::new();
        for (who, spent, limit) in limits {
            let Some(level) = level(spent, limit) else {
                self.said.remove(&who);
                continue;
            };
            if self.said.insert(who.clone(), level) < Some(level) {
                out.push(Notice {
                    who,
                    level,
                    spent,
                    limit,
                });
            }
        }
        out
    }

    /// The reached limit that covers a pane, in words; `None` below them all.
    pub fn reached(&self, chain: &[String]) -> Option<String> {
        self.book
            .limits()
            .into_iter()
            .filter(|(who, _, _)| who.as_ref().map_or(true, |w| chain.contains(w)))
            .find(|(_, spent, limit)| level(*spent, *limit) == Some(Level::Reached))
            .map(|(who, spent, limit)| {
                format!(
                    "{} has spent {} of its {} budget",
                    who.as_deref().unwrap_or("the fleet"),
                    dollars(spent),
                    dollars(limit)
                )
            })
    }

    /// Track whether the pane is to be paused. True on the first look at which
    /// it is over a limit that pauses.
    pub fn watch(&mut self, pane: usize, chain: &[String], now_ms: u64) -> bool {
        let Some(after) = self
            .book
            .stop_after_min
            .filter(|_| self.reached(chain).is_some())
        else {
            self.over.remove(&pane);
            self.held.remove(&pane);
            return false;
        };
        let first = !self.over.contains_key(&pane);
        let since = *self.over.entry(pane).or_insert(now_ms);
        if now_ms.saturating_sub(since) >= after.saturating_mul(60_000) {
            self.held.insert(pane);
        }
        first
    }

    /// Is the pane paused: nothing is delivered to it, and a turn it starts is
    /// interrupted?
    pub fn held(&self, pane: usize) -> bool {
        self.held.contains(&pane)
    }

    /// The bar's figure, and whether it wants attention.
    pub fn bar(&self) -> Option<(String, bool)> {
        if !self.book.on() {
            return None;
        }
        let over = self
            .book
            .limits()
            .iter()
            .any(|(_, spent, limit)| level(*spent, *limit).is_some());
        let limit = self
            .book
            .fleet
            .map_or(String::new(), |l| format!("/{}", dollars(l)));
        let gaps = if self.unpriced.values().any(|n| *n >= GAP) {
            "+"
        } else {
            ""
        };
        Some((format!("${:.2}{gaps}{limit}", self.book.total), over))
    }

    /// Who spent what, most first.
    pub fn breakdown(&self, most: usize) -> String {
        let mut by: Vec<(&String, f64)> = self
            .book
            .spent
            .iter()
            .map(|(n, s)| (n, s.own))
            .filter(|(_, own)| *own > 0.0)
            .collect();
        by.sort_by(|a, b| b.1.total_cmp(&a.1));
        by.iter()
            .take(most)
            .map(|(n, own)| format!("{n} ${own:.2}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// `budget`, `budget 60`, `budget off`, `budget <agent> 10|off`: the human's
    /// words at the prompt, answered with a line for the bar.
    pub fn command(&mut self, args: &[String]) -> Result<String, String> {
        const USAGE: &str = "budget [<agent>] <dollars>|off";
        let (who, what) = match args {
            [] => {
                let (figure, _) = self.bar().ok_or(format!("no budget is set ({USAGE})"))?;
                return Ok(format!("spent {figure}: {}", self.breakdown(6)));
            }
            [what] => (None, what),
            [who, what] => (Some(who), what),
            _ => return Err(USAGE.to_string()),
        };
        let limit = if what == "off" {
            None
        } else {
            let v: f64 = what
                .trim_start_matches('$')
                .parse()
                .ok()
                .filter(|v| is_limit(*v))
                .ok_or(USAGE)?;
            Some(v)
        };
        match (who, limit) {
            (None, l) => self.book.fleet = l,
            (Some(w), Some(l)) => {
                self.book.agents.insert(w.clone(), l);
            }
            (Some(w), None) => {
                self.book.agents.remove(w);
            }
        }
        let whose = who.map_or("the fleet's budget", String::as_str);
        Ok(match limit {
            Some(l) => format!("{whose}: {}", dollars(l)),
            None => format!("{whose}: off"),
        })
    }
}

/// The book as last published: set by the launch, kept current by the run loop,
/// read by the snapshot writer.
static SESSION: Mutex<Option<Book>> = Mutex::new(None);

/// Publish the session's book.
pub fn set_session_book(book: Book) {
    *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = Some(book);
}

/// The session's book, when a budget was ever set.
pub fn session_book() -> Option<Book> {
    SESSION.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    fn of(fleet: f64) -> Budget {
        Budget::new(Book {
            fleet: Some(fleet),
            ..Book::default()
        })
    }

    #[test]
    fn with_no_limit_nothing_is_counted_said_or_refused() {
        let mut b = Budget::default();
        b.reported(1, Some("s"), &chain(&["a"]), 900.0, None);
        assert!(!b.read(1, "s", &chain(&["a"]), None));
        assert!(b.notices().is_empty());
        assert_eq!(b.reached(&chain(&["a"])), None);
        assert!(!b.watch(1, &chain(&["a"]), u64::MAX) && !b.held(1));
        assert_eq!(b.bar(), None);
        assert_eq!(b.book, Book::default());
    }

    #[test]
    fn a_respawn_or_a_resume_never_starts_the_count_again() {
        let mut b = of(100.0);
        let c = chain(&["a"]);
        b.reported(1, Some("s"), &c, 2.0, None);
        b.reported(1, Some("s"), &c, 5.0, None);
        assert_eq!(b.book.total, 5.0);
        // A fresh session in the same pane.
        b.forget(1);
        b.reported(1, Some("t"), &c, 1.0, None);
        assert_eq!(b.book.total, 6.0);
        // The first session again, its total carried on, then from nothing.
        b.forget(1);
        b.reported(1, Some("s"), &c, 5.5, None);
        assert_eq!(b.book.total, 6.5);
        b.forget(1);
        b.reported(1, Some("s"), &c, 0.25, None);
        assert_eq!(b.book.total, 6.75);
        // `/clear` changes the session, not the process: its total carries on.
        b.reported(1, Some("u"), &c, 0.5, None);
        assert_eq!(b.book.total, 7.0);
        for bad in [f64::NAN, f64::INFINITY, -1.0] {
            b.reported(1, Some("u"), &c, bad, None);
        }
        assert_eq!(b.book.total, 7.0);
    }

    #[test]
    fn a_transcript_fills_in_for_the_mod_and_neither_counts_twice() {
        let mut b = of(100.0);
        let c = chain(&["a"]);
        // No mod at all.
        b.read(1, "s", &c, Some(3.0));
        b.read(1, "s", &c, Some(4.0));
        assert_eq!(b.book.total, 4.0);
        // Its mod says hello late: the same dollars.
        b.reported(1, Some("s"), &c, 4.5, None);
        assert_eq!(b.book.total, 4.5);
        // A mod that counted first and was then set aside.
        b.reported(2, Some("t"), &c, 10.0, None);
        b.read(2, "t", &c, Some(10.2));
        b.read(2, "t", &c, Some(11.2));
        assert_eq!(b.book.total, 15.5);
        // And came back.
        b.reported(2, Some("t"), &c, 12.0, None);
        assert_eq!(b.book.total, 16.5);
        // A turn of many hours counts as it goes, and what the mod says at its
        // end is what stays, however the two differ.
        let mut long = of(100.0);
        long.reported(1, Some("s"), &c, 0.0, None);
        long.read(1, "s", &c, Some(1.0));
        long.reported(1, Some("s"), &c, 0.0, None);
        long.read(1, "s", &c, Some(6.0));
        assert_eq!(long.book.total, 5.0);
        long.reported(1, Some("s"), &c, 6.5, None);
        assert_eq!(long.book.total, 6.5);
        long.read(1, "s", &c, Some(6.2));
        assert_eq!(long.book.total, 6.5);
        long.read(1, "s", &c, Some(8.2));
        assert_eq!(long.book.total, 8.5);
        long.reported(1, Some("s"), &c, 9.0, None);
        assert_eq!(long.book.total, 9.0);
        // One that cannot be priced is said once, and marked on the bar.
        assert!(!b.read(3, "x", &c, None));
        assert_eq!(b.bar().unwrap().0, "$16.50/$100", "its mod may yet report");
        assert!(b.read(3, "x", &c, None));
        assert!(!b.read(3, "x", &c, None));
        assert_eq!(b.bar().unwrap().0, "$16.50+/$100");
    }

    #[test]
    fn an_agents_limit_covers_the_agents_it_starts() {
        let mut b = Budget::new(Book {
            agents: [("lead".to_string(), 10.0)].into(),
            ..Book::default()
        });
        b.reported(1, None, &chain(&["lead"]), 4.0, None);
        b.reported(2, None, &chain(&["w", "lead"]), 6.0, None);
        b.reported(3, None, &chain(&["other"]), 99.0, None);
        let why = b.reached(&chain(&["w", "lead"])).unwrap();
        assert_eq!(why, "lead has spent $10 of its $10 budget");
        assert_eq!(b.reached(&chain(&["other"])), None);
        assert_eq!(b.breakdown(2), "other $99.00, w $6.00");
    }

    #[test]
    fn each_limit_is_said_once_per_level_and_again_after_a_raise() {
        let mut b = of(10.0);
        let c = chain(&["a"]);
        let at = |b: &mut Budget, usd: f64| {
            b.reported(1, None, &c, usd, None);
            b.notices().iter().map(|n| n.level).collect::<Vec<_>>()
        };
        assert_eq!(at(&mut b, 7.9), []);
        assert_eq!(at(&mut b, 8.0), [Level::Near]);
        assert_eq!(at(&mut b, 9.0), []);
        assert_eq!(at(&mut b, 10.0), [Level::Reached]);
        assert_eq!(at(&mut b, 11.0), []);
        assert_eq!(
            b.command(&chain(&["20"])).unwrap(),
            "the fleet's budget: $20"
        );
        assert_eq!(b.reached(&chain(&["a"])), None);
        assert_eq!(at(&mut b, 12.0), []);
        // Past both levels at once is one notice.
        assert_eq!(at(&mut b, 25.0), [Level::Reached]);
    }

    #[test]
    fn a_pause_comes_after_its_grace_and_ends_with_a_raise() {
        let mut b = of(1.0);
        let c = chain(&["a"]);
        b.reported(1, None, &c, 2.0, None);
        assert!(!b.watch(1, &c, 0), "not asked to pause");
        b.book.stop_after_min = Some(5);
        assert!(b.watch(1, &c, 1_000));
        assert!(!b.watch(1, &c, 300_999) && !b.held(1));
        assert!(!b.watch(1, &c, 301_000) && b.held(1));
        b.command(&chain(&["50"])).unwrap();
        assert!(!b.watch(1, &c, 302_000) && !b.held(1));
    }

    #[test]
    fn the_prompt_takes_dollars_or_off_and_nothing_else() {
        let mut b = Budget::default();
        assert!(b.command(&[]).is_err());
        for bad in [
            &["x"][..],
            &["0"],
            &["-1"],
            &["nan"],
            &["inf"],
            &["a", "b", "1"],
        ] {
            assert!(b.command(&chain(bad)).is_err(), "{bad:?}");
        }
        assert!(!b.book.on());
        b.command(&chain(&["$12.5"])).unwrap();
        b.command(&chain(&["dev", "3"])).unwrap();
        assert_eq!((b.book.fleet, b.book.agents["dev"]), (Some(12.5), 3.0));
        b.command(&chain(&["off"])).unwrap();
        b.command(&chain(&["dev", "off"])).unwrap();
        assert!(!b.book.on());
    }

    #[test]
    fn a_book_survives_the_snapshot_and_a_damaged_one_is_refused() {
        let mut b = of(10.0);
        b.book.agents.insert("a".to_string(), 2.5);
        b.book.stop_after_min = Some(5);
        b.reported(
            1,
            Some("s"),
            &chain(&["a", "lead"]),
            1.25,
            Some(1_700_000_000_123),
        );
        b.read(2, "t", &chain(&["b"]), Some(0.1));
        let text = b.book.to_json().to_string();
        let back = |t: &str| Book::from_json(&json::parse(t).unwrap());
        assert_eq!(back(&text), Some(b.book.clone()));
        assert_eq!(
            back(&text).unwrap().sessions["s"].since,
            Some(1_700_000_000_123)
        );
        for (from, to) in [
            ("2.5", "\"x\""),
            ("1.25", "-1"),
            ("\"total\"", "\"t\""),
            ("1700000000123", "-5"),
        ] {
            assert!(text.contains(from), "{text}");
            assert_eq!(back(&text.replacen(from, to, 1)), None, "{from}");
        }
        // A snapshot from before `since` was kept: three figures a session.
        let old = text.replacen(",1700000000123]", "]", 1);
        assert_ne!(old, text);
        assert_eq!(back(&old).unwrap().sessions["s"].since, None);
    }

    #[test]
    fn the_mod_says_whether_a_resumed_count_carried_on_or_started_over() {
        let mut b = of(100.0);
        let c = chain(&["a"]);
        b.reported(1, Some("s"), &c, 2.0, Some(1_000));
        b.reported(1, Some("s"), &c, 5.0, Some(1_000));
        assert_eq!(b.book.total, 5.0);
        // Resumed in a new process, its count carried on: only what is new.
        b.forget(1);
        b.reported(1, Some("s"), &c, 7.0, Some(1_000));
        assert_eq!(b.book.total, 7.0);
        // Resumed, its count started over and already past the old total:
        // charged whole, where the guess would have charged 8 - 7.
        b.forget(1);
        b.reported(1, Some("s"), &c, 8.0, Some(2_000));
        assert_eq!(b.book.total, 15.0);
        b.reported(1, Some("s"), &c, 9.0, Some(2_000));
        assert_eq!(b.book.total, 16.0);
        // Within one process the total alone is trusted: a `since` that moves
        // (`/clear`) under a total that grows is the same count.
        b.reported(1, Some("s"), &c, 9.5, Some(3_000));
        assert_eq!(b.book.total, 16.5);
        // A mod that cannot say is judged as before.
        b.forget(1);
        b.reported(1, Some("s"), &c, 1.0, None);
        assert_eq!(b.book.total, 17.5);
        // A session first heard with `since` has nothing to compare it to.
        b.reported(2, Some("t"), &c, 3.0, Some(5_000));
        assert_eq!(b.book.total, 20.5);
    }
}
