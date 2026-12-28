//! `atrium records`: the lines joined to one row per attempt, and the table.

use std::collections::BTreeMap;

use json::Value;

use super::read::dollars;
use super::{int, s};

/// What an attempt is until something is said of it.
const UNPROVEN: &str = "unproven";

const COST: &str = "cost_micro_cents";
/// What reviews of an attempt cost, its building not in it.
const REVIEW: &str = "review_micro_cents";

/// One attempt with the last thing said of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row(Vec<(String, Value)>);

impl Row {
    fn get(&self, k: &str) -> &Value {
        let found = self.0.iter().find(|(f, _)| f == k);
        found.map_or(&Value::Null, |(_, v)| v)
    }

    fn text(&self, k: &str) -> &str {
        self.get(k).as_str().unwrap_or("")
    }

    fn set(&mut self, k: &str, v: Value) {
        match self.0.iter_mut().find(|(f, _)| f == k) {
            Some((_, old)) => *old = v,
            None => self.0.push((k.to_string(), v)),
        }
    }

    fn verdict(&mut self, verdict: &str, how: Value) {
        let accepted = verdict == "accept";
        self.set("verdict", s(verdict));
        let kind = match accepted || verdict == UNPROVEN {
            true => Value::Null,
            false => s(verdict),
        };
        self.set("rejection_kind", kind);
        self.set("how", how);
    }

    /// What kind of work: the board's word, else its commit's.
    fn kind(&self) -> String {
        let named = self.get("facets").get("task_kind").and_then(Value::as_str);
        let told = self.get("change").get("kind").and_then(Value::as_str);
        named.or(told).unwrap_or("-").to_string()
    }
}

/// What a records file says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Records {
    /// One for each attempt, in the order they were written.
    pub rows: Vec<Row>,
    /// What each agent spent on no item; `None` when some of it is not known.
    pub rest: BTreeMap<String, Option<f64>>,
    /// Lines that could not be read.
    pub bad: usize,
}

/// Known only when both are.
fn plus(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    a.zip(b).map(|(a, b)| a + b)
}

pub fn read(text: &str) -> Records {
    let mut out: Vec<Row> = Vec::new();
    let mut at = BTreeMap::new();
    let mut bad = 0;
    let mut said: Vec<((String, String, i64), String, Value)> = Vec::new();
    let mut reviews = Vec::new();
    let mut rest: BTreeMap<String, Option<f64>> = BTreeMap::new();
    let mut on_no_item = |by: &str, usd| {
        let sum = rest.entry(by.to_string()).or_insert(Some(0.0));
        *sum = plus(*sum, usd);
    };
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let Some(row) = json::parse(line)
            .ok()
            .and_then(|v| Some(Row(v.as_object()?.to_vec())))
        else {
            bad += 1;
            continue;
        };
        let id = (
            row.text("run_id").to_string(),
            row.text("task_id").to_string(),
            row.get("attempt").as_i64().unwrap_or(0),
        );
        match row.text("event") {
            "attempt" => {
                let mut row = row;
                row.0.retain(|(k, _)| k != "event");
                row.verdict(UNPROVEN, Value::Null);
                row.set("reviews", int(0));
                row.set(REVIEW, int(0));
                at.insert(id, out.len());
                out.push(row);
            }
            "verdict" => said.push((id, row.text("verdict").to_string(), row.get("how").clone())),
            "review" => reviews.push((id, row)),
            "rest" => on_no_item(row.text("node_id"), dollars(row.get(COST))),
            _ => bad += 1,
        }
    }
    // After all of them: a verdict can be written before its attempt.
    for (id, verdict, how) in said {
        if let Some(row) = at.get(&id).and_then(|i| out.get_mut(*i)) {
            row.verdict(&verdict, how);
        }
    }
    for (id, review) in reviews {
        let cost = review.get(COST);
        let Some(row) = at.get(&id).and_then(|i| out.get_mut(*i)) else {
            on_no_item(review.text("node_id"), dollars(cost));
            continue;
        };
        let count = |k: &str| row.get(k).as_i64();
        let n = count("reviews").unwrap_or(0) + 1;
        let sum = count(REVIEW).zip(cost.as_i64()).map(|(a, b)| a + b);
        row.set("reviews", Value::Number(json::Number::Int(n)));
        row.set(
            REVIEW,
            sum.map_or(Value::Null, |n| Value::Number(json::Number::Int(n))),
        );
    }
    Records {
        rows: out,
        rest,
        bad,
    }
}

/// One JSON object a line.
pub fn to_jsonl(rows: &[Row]) -> String {
    rows.iter()
        .map(|r| Value::Object(r.0.clone()).to_string() + "\n")
        .collect()
}

#[derive(Default)]
struct Sum {
    items: u64,
    passed: u64,
    first: u64,
    failed: u64,
    unproven: u64,
    /// `None` once any attempt has no known cost.
    usd: Option<f64>,
    /// Likewise of its reviews.
    review: Option<f64>,
    reviews: i64,
    minutes: Vec<f64>,
}

/// A row for each kind of work and model: how many items, how they ended, what
/// one that passed cost to build with its failures in it, what reviewing it added,
/// and how long an item took. Under them, what went to no item, and the sum.
pub fn table(records: &Records) -> String {
    let rows = &records.rows;
    let mut items: BTreeMap<(&str, &str), Vec<&Row>> = BTreeMap::new();
    for r in rows {
        let id = (r.text("run_id"), r.text("task_id"));
        items.entry(id).or_default().push(r);
    }
    let mut sums: BTreeMap<(String, String), Sum> = BTreeMap::new();
    let mut untold = 0;
    for tries in items.values_mut() {
        tries.sort_by_key(|r| r.get("attempt").as_i64());
        let (Some(first), Some(last)) = (tries.first(), tries.last()) else {
            continue;
        };
        let model = Some(first.text("model")).filter(|m| !m.is_empty());
        let model = model.unwrap_or("unknown").to_string();
        let kind = last.kind();
        untold += u64::from(kind == "-");
        let sum = sums.entry((kind, model)).or_insert_with(|| Sum {
            usd: Some(0.0),
            review: Some(0.0),
            ..Sum::default()
        });
        sum.items += 1;
        match last.text("verdict") {
            "accept" => {
                sum.passed += 1;
                sum.first += u64::from(tries.len() == 1);
            }
            UNPROVEN | "CheckNotRun" => sum.unproven += 1,
            _ => sum.failed += 1,
        }
        for r in tries.iter() {
            sum.usd = plus(sum.usd, dollars(r.get(COST)));
            sum.review = plus(sum.review, dollars(r.get(REVIEW)));
            sum.reviews += r.get("reviews").as_i64().unwrap_or(0);
        }
        let ms = tries.iter().filter_map(|r| r.get("latency_ms").as_i64());
        sum.minutes.push(ms.sum::<i64>() as f64 / 60_000.0);
    }
    let header = [
        "kind", "model", "items", "passed", "1st try", "failed", "unproven", "$/passed", "+review",
        "minutes",
    ];
    let mut cells = vec![header.map(str::to_string)];
    let each = |usd: Option<f64>, passed: u64| match (usd, passed) {
        (_, 0) => "-".to_string(),
        (None, _) => "unknown".to_string(),
        (Some(usd), n) => format!("${:.2}", usd / n as f64),
    };
    for ((kind, model), sum) in &mut sums {
        sum.minutes.sort_by(f64::total_cmp);
        let middle = sum.minutes.get(sum.minutes.len() / 2).copied();
        cells.push([
            crate::fleet::sanitize(kind),
            crate::fleet::sanitize(model),
            sum.items.to_string(),
            sum.passed.to_string(),
            sum.first.to_string(),
            sum.failed.to_string(),
            sum.unproven.to_string(),
            each(sum.usd, sum.passed),
            match sum.reviews {
                0 => "-".to_string(),
                _ => each(sum.review, sum.passed),
            },
            middle.map_or("-".to_string(), |m| format!("{m:.0}")),
        ]);
    }
    let widths: Vec<usize> = (0..header.len())
        .map(|i| {
            cells
                .iter()
                .map(|r| r[i].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut out = String::new();
    for r in &cells {
        for (i, (cell, &w)) in r.iter().zip(&widths).enumerate() {
            // Names read from the left, figures from the right.
            match i {
                0 => out.push_str(&format!("{cell:<w$}")),
                1 => out.push_str(&format!("  {cell:<w$}")),
                _ => out.push_str(&format!("  {cell:>w$}")),
            }
        }
        out.push('\n');
    }
    if !records.rest.is_empty() {
        let who: Vec<String> = records
            .rest
            .iter()
            .map(|(by, usd)| format!("{} {}", crate::fleet::sanitize(by), each(*usd, 1)))
            .collect();
        let rest = records.rest.values().try_fold(0.0, |a, b| b.map(|b| a + b));
        let items = sums.values().map(|x| plus(x.usd, x.review));
        out.push_str(&format!(
            "\non no item, such as leading: {} ({})\nin all: {}\n",
            each(rest, 1),
            who.join(", "),
            each(items.fold(rest, plus), 1),
        ));
    }
    if untold > 0 {
        out.push_str(&format!(
            "\n{untold} item(s) do not say what kind of work they are. Have the lead set it: \
             atrium ctl board set <item> kind=fix size=S\n"
        ));
    }
    out
}
