//! What claude sessions spent, read from their transcripts (`atrium cost`).
//! Pure: text in, figures and text out; reading the files is the caller's.

use json::{Number, Value};

/// Dollars per million tokens. A cache write is priced off `input`.
struct Price {
    input: f64,
    output: f64,
    cache_read: f64,
}

/// A 5-minute and a 1-hour cache write, as multiples of the input price.
const WRITE_5M: f64 = 1.25;
const WRITE_1H: f64 = 2.0;

/// The price of `model`, by its exact name; `None` is never guessed at.
fn price(model: &str) -> Option<Price> {
    let (input, output, cache_read) = match model {
        "claude-opus-5-6" => (4.0, 20.0, 0.20),
        "claude-sonnet-5-6" => (2.0, 10.0, 0.10),
        "claude-haiku-5-5" => (0.10, 0.50, 0.01),
        _ => return None,
    };
    Some(Price {
        input,
        output,
        cache_read,
    })
}

/// Token counts, of one response or summed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub cache_write_5m: u64,
    pub cache_write_1h: u64,
    pub cache_read: u64,
    pub output: u64,
}

impl Tokens {
    fn add(&mut self, t: &Tokens) {
        self.input = self.input.saturating_add(t.input);
        self.cache_write_5m = self.cache_write_5m.saturating_add(t.cache_write_5m);
        self.cache_write_1h = self.cache_write_1h.saturating_add(t.cache_write_1h);
        self.cache_read = self.cache_read.saturating_add(t.cache_read);
        self.output = self.output.saturating_add(t.output);
    }

    /// The share of the prompt tokens read from the cache; 0 of nothing.
    pub fn cached_share(&self) -> f64 {
        let prompt = self.input as f64
            + self.cache_write_5m as f64
            + self.cache_write_1h as f64
            + self.cache_read as f64;
        if prompt == 0.0 {
            0.0
        } else {
            self.cache_read as f64 / prompt
        }
    }

    fn usd(&self, p: &Price) -> f64 {
        (self.input as f64 * p.input
            + self.cache_write_5m as f64 * p.input * WRITE_5M
            + self.cache_write_1h as f64 * p.input * WRITE_1H
            + self.cache_read as f64 * p.cache_read
            + self.output as f64 * p.output)
            / 1_000_000.0
    }
}

/// One transcript's own spend.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub file: String,
    /// The models of its own responses, in the order they first appear.
    pub models: Vec<String>,
    pub requests: u64,
    /// Responses copied from the session it was forked from: in no total.
    pub inherited_requests: u64,
    pub tokens: Tokens,
    /// `None` when any response's model has no price.
    pub usd: Option<f64>,
}

struct Response {
    model: String,
    inherited: bool,
    tokens: Tokens,
}

/// The id (if it has one) and the figures of a line that counts.
fn response_of(line: &str) -> Option<(Option<String>, Response)> {
    let v = json::parse(line).ok()?;
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    if text(&v, "type").as_deref() != Some("assistant") {
        return None;
    }
    let message = v.get("message")?;
    let usage = message.get("usage")?;
    usage.as_object()?;
    let count = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_i64)
            .and_then(|n| u64::try_from(n).ok())
            .unwrap_or(0)
    };
    let (cache_write_5m, cache_write_1h) = match usage.get("cache_creation") {
        Some(c) if c.as_object().is_some() => (
            count(c, "ephemeral_5m_input_tokens"),
            count(c, "ephemeral_1h_input_tokens"),
        ),
        _ => (count(usage, "cache_creation_input_tokens"), 0),
    };
    // A fork's transcript opens with copies of its source's responses, each
    // still naming the session that made it: `requestSessionId` in every mode,
    // `session_id` too in an interactive one (Claude Code 2.1.357, 2.1.358).
    let own = text(&v, "sessionId");
    let inherited = own.is_some()
        && ["requestSessionId", "session_id"]
            .iter()
            .filter_map(|k| text(&v, k))
            .any(|from| Some(from) != own);
    Some((
        text(message, "id"),
        Response {
            model: text(message, "model").unwrap_or_default(),
            inherited,
            tokens: Tokens {
                input: count(usage, "input_tokens"),
                cache_write_5m,
                cache_write_1h,
                cache_read: count(usage, "cache_read_input_tokens"),
                output: count(usage, "output_tokens"),
            },
        },
    ))
}

/// A transcript's responses (JSONL). One spans several lines repeating its
/// `message.id`: each id counts once, by its last line.
fn responses(text: &str) -> Vec<Response> {
    let mut responses: Vec<Response> = Vec::new();
    let mut by_id = std::collections::HashMap::new();
    for (id, response) in text.lines().filter_map(response_of) {
        match id.as_ref().and_then(|id| by_id.get(id)) {
            Some(&at) => responses[at] = response,
            None => {
                if let Some(id) = id {
                    by_id.insert(id, responses.len());
                }
                responses.push(response);
            }
        }
    }
    responses
}

/// Part of what a session spent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Part {
    /// By model, and what each wrote and read.
    pub models: std::collections::BTreeMap<String, Tokens>,
}

impl Part {
    pub fn add(&mut self, other: &Part) {
        for (m, t) in &other.models {
            self.models.entry(m.clone()).or_default().add(t);
        }
    }

    pub fn tokens(&self) -> Tokens {
        let mut sum = Tokens::default();
        self.models.values().for_each(|t| sum.add(t));
        sum
    }

    /// The model that wrote the most.
    pub fn main_model(&self) -> Option<&str> {
        let most = self.models.iter().max_by_key(|(_, t)| t.output);
        most.map(|(m, _)| m.as_str())
    }

    /// `None` when any of its models has no price.
    pub fn usd(&self) -> Option<f64> {
        self.models
            .iter()
            .try_fold(0.0, |sum, (m, t)| Some(sum + t.usd(&price(m)?)))
    }
}

/// What a transcript's own responses after its first `skip` spent, how many it
/// has (the `skip` for the next reading), and the model of its last.
pub fn after(text: &str, skip: u64) -> (Part, u64, Option<String>) {
    let mut part = Part::default();
    let (mut count, mut last) = (0, None);
    for r in responses(text).into_iter().filter(|r| !r.inherited) {
        count += 1;
        if r.tokens == Tokens::default() {
            continue;
        }
        last = Some(r.model.clone());
        if count > skip {
            part.models.entry(r.model).or_default().add(&r.tokens);
        }
    }
    (part, count, last)
}

/// One transcript line priced as [`read_transcript`] prices it: the response's
/// message id and what it cost (`None` when its model has no price). `None` for
/// a line that is not one of the session's own responses. A response spans
/// several lines repeating its id, and the last one counts: a reader that
/// follows a growing transcript keeps the last price per id.
pub fn priced_line(line: &str) -> Option<(Option<String>, Option<f64>)> {
    let (id, r) = response_of(line)?;
    if r.inherited {
        return None;
    }
    if r.tokens == Tokens::default() {
        return Some((id, Some(0.0)));
    }
    Some((id, price(&r.model).map(|p| r.tokens.usd(&p))))
}

/// Read one transcript.
pub fn read_transcript(file: &str, text: &str) -> Session {
    let mut s = Session {
        file: file.to_string(),
        models: Vec::new(),
        requests: 0,
        inherited_requests: 0,
        tokens: Tokens::default(),
        usd: Some(0.0),
    };
    for r in responses(text) {
        if r.inherited {
            s.inherited_requests += 1;
            continue;
        }
        s.requests += 1;
        s.tokens.add(&r.tokens);
        // Claude Code writes its own notices (an API error, an interrupted turn)
        // as responses of no model and no tokens: they cost nothing.
        if r.tokens == Tokens::default() {
            continue;
        }
        s.usd = s
            .usd
            .zip(price(&r.model))
            .map(|(sum, p)| sum + r.tokens.usd(&p));
        if !s.models.contains(&r.model) {
            s.models.push(r.model);
        }
    }
    s
}

/// How many tokens the conversation holds after the last response in `text`
/// (a transcript, or the end of one): what that response read, and what it
/// wrote. This is what a fork's every turn reads again. A subagent's response
/// is not part of it.
pub fn context_tokens(text: &str) -> Option<u64> {
    text.lines().rev().find_map(|line| {
        let (_, r) = response_of(line)?;
        let side = json::parse(line).ok()?.get("isSidechain") == Some(&Value::Bool(true));
        let t = r.tokens;
        let held = [t.cache_write_5m, t.cache_write_1h, t.cache_read, t.output]
            .iter()
            .fold(t.input, |sum, n| sum.saturating_add(*n));
        (!side && held > 0).then_some(held)
    })
}

/// A source this large is worth a word before it is forked. Every turn of
/// every fork reads the source again: a 59K source was measured to save, and
/// the estimate has forks costing more than fresh workers from about 75K.
pub const LARGE_SOURCE: u64 = 60_000;

/// What to say of a source holding `tokens`, or `None` while it is small
/// enough. Advice: nothing is refused for it.
pub fn large_source(tokens: u64) -> Option<String> {
    let k = tokens / 1000;
    (tokens > LARGE_SOURCE).then(|| {
        format!(
            "holds about {k}K tokens, which every turn of every fork reads again: over 60K \
             forks save little, and from about 75K they can cost more than fresh workers. A \
             new scout that reads only what the workers share (about 40K) saves more"
        )
    })
}

/// The sum over `sessions`; `None` when any of them has no price.
fn total_usd(sessions: &[Session]) -> Option<f64> {
    sessions.iter().try_fold(0.0, |sum, s| Some(sum + s.usd?))
}

/// The `--json` object, on one line.
pub fn to_json(sessions: &[Session]) -> String {
    let s = |v: &str| Value::String(v.to_string());
    let int = |n: u64| Value::Number(Number::Int(i64::try_from(n).unwrap_or(i64::MAX)));
    let float = |f: f64| Value::Number(Number::Float(f));
    let usd = |u: Option<f64>| u.map(float).unwrap_or(Value::Null);
    let object = |fields: Vec<(&str, Value)>| {
        Value::Object(
            fields
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        )
    };
    let rows = sessions
        .iter()
        .map(|x| {
            object(vec![
                ("file", s(&x.file)),
                (
                    "models",
                    Value::Array(x.models.iter().map(|m| s(m)).collect()),
                ),
                ("requests", int(x.requests)),
                ("inherited_requests", int(x.inherited_requests)),
                ("input", int(x.tokens.input)),
                ("cache_write_5m", int(x.tokens.cache_write_5m)),
                ("cache_write_1h", int(x.tokens.cache_write_1h)),
                ("cache_read", int(x.tokens.cache_read)),
                ("output", int(x.tokens.output)),
                ("cached_share", float(x.tokens.cached_share())),
                ("usd", usd(x.usd)),
            ])
        })
        .collect();
    object(vec![
        ("sessions", Value::Array(rows)),
        ("total_usd", usd(total_usd(sessions))),
    ])
    .to_string()
}

/// The aligned table: a row per file, and a total row for more than one.
/// A price that is not known reads `unknown`.
pub fn table(sessions: &[Session]) -> String {
    let row = |name: &str, requests: u64, inherited: u64, t: &Tokens, usd: Option<f64>| {
        vec![
            name.to_string(),
            requests.to_string(),
            inherited.to_string(),
            t.input.to_string(),
            t.cache_write_5m.to_string(),
            t.cache_write_1h.to_string(),
            t.cache_read.to_string(),
            t.output.to_string(),
            format!("{:.1}%", t.cached_share() * 100.0),
            usd.map_or_else(|| "unknown".to_string(), |u| format!("${u:.4}")),
        ]
    };
    let header = [
        "file",
        "requests",
        "inherited",
        "input",
        "write 5m",
        "write 1h",
        "cache read",
        "output",
        "cached",
        "usd",
    ];
    let mut rows = vec![header.map(str::to_string).to_vec()];
    let (mut requests, mut inherited, mut tokens) = (0, 0, Tokens::default());
    for s in sessions {
        rows.push(row(
            &s.file,
            s.requests,
            s.inherited_requests,
            &s.tokens,
            s.usd,
        ));
        requests += s.requests;
        inherited += s.inherited_requests;
        tokens.add(&s.tokens);
    }
    if sessions.len() > 1 {
        let usd = total_usd(sessions);
        rows.push(row("total", requests, inherited, &tokens, usd));
    }
    let widths: Vec<usize> = (0..header.len())
        .map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0))
        .collect();
    let mut out = String::new();
    for r in &rows {
        for (i, (cell, &w)) in r.iter().zip(&widths).enumerate() {
            // The file name reads from the left, the figures from the right.
            if i == 0 {
                out.push_str(&format!("{cell:<w$}"));
            } else {
                out.push_str(&format!("  {cell:>w$}"));
            }
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: &str, model: &str, usage: &str, extra: &str) -> String {
        format!(
            r#"{{"type":"assistant"{extra},"message":{{"id":"{id}","model":"{model}","usage":{usage}}}}}"#
        )
    }

    const OPUS: &str = "claude-opus-5-6";

    #[test]
    fn a_line_with_no_tokens_costs_nothing_whatever_its_model() {
        let text = line(
            "n",
            "<synthetic>",
            r#"{"input_tokens":0,"output_tokens":0}"#,
            "",
        );
        let s = read_transcript("t", &text);
        assert_eq!((s.requests, s.usd), (1, Some(0.0)));
        assert!(s.models.is_empty());
    }

    #[test]
    fn the_context_is_what_the_last_response_read_and_wrote() {
        let small = r#"{"input_tokens":1,"output_tokens":1}"#;
        let last = concat!(
            r#"{"input_tokens":2,"cache_read_input_tokens":50000,"output_tokens":300,"#,
            r#""cache_creation":{"ephemeral_5m_input_tokens":10,"ephemeral_1h_input_tokens":4000}}"#
        );
        let text = [
            line("a", OPUS, small, ""),
            line("b", OPUS, last, ""),
            line("s", OPUS, small, r#","isSidechain":true"#),
            r#"{"type":"user","message":{}}"#.to_string(),
        ]
        .join("\n");
        assert_eq!(context_tokens(&text), Some(54_312));
        // The end of a transcript can open in the middle of a line.
        assert_eq!(context_tokens(&text[40..]), Some(54_312));
        assert_eq!(context_tokens("cut off\n{}"), None);
    }

    #[test]
    fn only_a_large_source_is_remarked_on() {
        assert_eq!(large_source(LARGE_SOURCE), None);
        let said = large_source(82_400).unwrap();
        assert!(said.contains("about 82K tokens"), "{said}");
    }

    /// What Claude Code writes for a response a fork copied: print mode names
    /// the source in `requestSessionId` alone, an interactive pane in both.
    #[test]
    fn a_response_copied_from_the_source_is_counted_apart_in_both_modes() {
        let usage = r#"{"input_tokens":5,"output_tokens":1}"#;
        for from in [
            r#","sessionId":"fork","requestSessionId":"scout""#,
            r#","sessionId":"fork","session_id":"scout","requestSessionId":"scout""#,
            r#","sessionId":"fork","session_id":"scout""#,
        ] {
            let own = r#","sessionId":"fork","session_id":"fork""#;
            let text = [line("a", OPUS, usage, from), line("b", OPUS, usage, own)].join("\n");
            let s = read_transcript("t", &text);
            assert_eq!((s.requests, s.inherited_requests), (1, 1), "{from}");
        }
    }

    #[test]
    fn an_id_counts_once_by_its_last_usage_and_other_lines_are_skipped() {
        let text = [
            line("a", OPUS, r#"{"input_tokens":5,"output_tokens":1}"#, ""),
            "not json".to_string(),
            r#"{"type":"user","message":{"usage":{"input_tokens":99}}}"#.to_string(),
            r#"{"type":"assistant","message":{"id":"n"}}"#.to_string(),
            line("a", OPUS, r#"{"input_tokens":5,"output_tokens":7}"#, ""),
        ]
        .join("\n");
        let s = read_transcript("t", &text);
        assert_eq!((s.requests, s.tokens.input, s.tokens.output), (1, 5, 7));
        assert_eq!(s.models, [OPUS]);
    }

    #[test]
    fn every_token_kind_is_priced_by_its_responses_model() {
        let all = concat!(
            r#"{"input_tokens":1000000,"cache_read_input_tokens":1000000,"#,
            r#""output_tokens":1000000,"cache_creation_input_tokens":9,"#,
            r#""cache_creation":{"ephemeral_5m_input_tokens":1000000,"#,
            r#""ephemeral_1h_input_tokens":1000000}}"#
        );
        let flat = r#"{"cache_creation_input_tokens":1000000}"#;
        let text = [
            line("a", OPUS, all, ""),
            line("b", "claude-sonnet-5-6", flat, ""),
        ]
        .join("\n");
        let s = read_transcript("t", &text);
        assert_eq!(s.tokens.cache_write_5m, 2_000_000);
        assert_eq!(s.tokens.cache_write_1h, 1_000_000);
        // opus 4 + 5 + 8 + 0.20 + 20, then sonnet 2.50.
        assert!((s.usd.unwrap() - 39.7).abs() < 1e-9, "{:?}", s.usd);
        assert!((s.tokens.cached_share() - 0.2).abs() < 1e-9);
    }

    #[test]
    fn copied_responses_are_inherited_and_in_no_total() {
        let usage = r#"{"input_tokens":10}"#;
        let copied = r#","session_id":"p","sessionId":"c""#;
        let own = r#","session_id":"c","sessionId":"c""#;
        let text = [
            line("a", "some-other", usage, copied),
            line("b", OPUS, usage, own),
            line("c", OPUS, usage, r#","sessionId":"c""#),
        ]
        .join("\n");
        let s = read_transcript("t", &text);
        assert_eq!((s.requests, s.inherited_requests), (2, 1));
        assert_eq!(s.tokens.input, 20);
        assert_eq!(s.models, [OPUS]);
        assert!(s.usd.is_some(), "an inherited model needs no price");
    }

    #[test]
    fn an_unpriced_model_makes_the_session_and_the_total_null() {
        let usage = r#"{"input_tokens":10}"#;
        let known = read_transcript("k", &line("a", OPUS, usage, ""));
        let mixed = [line("a", "x", usage, ""), line("b", OPUS, usage, "")];
        let unknown = read_transcript("u", &mixed.join("\n"));
        assert_eq!(unknown.usd, None);
        let both = [known, unknown];
        let v = json::parse(&to_json(&both)).expect("valid json");
        assert_eq!(v.get("total_usd"), Some(&Value::Null));
        let rows = v.get("sessions").and_then(Value::as_array).expect("rows");
        assert_eq!(rows[0].get("file").and_then(Value::as_str), Some("k"));
        assert_eq!(rows[1].get("usd"), Some(&Value::Null));
        let t = table(&both);
        assert_eq!(t.lines().count(), 4, "{t}");
        assert!(t.lines().last().unwrap().ends_with("unknown"), "{t}");
    }

    #[test]
    fn a_part_is_what_came_after_the_last_reading() {
        let usage = r#"{"input_tokens":1000000}"#;
        let copied = r#","session_id":"p","sessionId":"c""#;
        let mut text = [
            line("a", OPUS, usage, copied),
            line("b", OPUS, usage, ""),
            line("b", OPUS, usage, ""),
        ]
        .join("\n");
        let (first, seen, _) = after(&text, 0);
        assert_eq!((first.usd(), seen), (Some(4.0), 1));
        text.push_str(&format!(
            "\n{}\n{}",
            line("c", "claude-sonnet-5-6", r#"{"output_tokens":7}"#, ""),
            line("d", OPUS, usage, "")
        ));
        let (second, seen, _) = after(&text, seen);
        assert_eq!((second.tokens().input, seen), (1_000_000, 3));
        assert_eq!(second.main_model(), Some("claude-sonnet-5-6"));
        let last = Some(OPUS.to_string());
        assert_eq!(after(&text, seen), (Part::default(), 3, last));
    }

    #[test]
    fn nothing_spent_is_zero_and_one_file_has_no_total_row() {
        let s = read_transcript("t", "");
        assert_eq!((s.usd, s.tokens.cached_share()), (Some(0.0), 0.0));
        assert_eq!(table(&[s]).lines().count(), 2);
    }
}
