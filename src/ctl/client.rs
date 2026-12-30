//! The `atrium ctl` client: argv to a request, send it, print the reply.

use super::render::render_metrics;
use super::render::{render_board, render_bus, render_screen};
use super::reply::{obj, s};
use super::{
    parse_spawn_size, zero_sub_warning, TrustMode, ENV_ADDRESS, ENV_PANE, ENV_TOKEN, MAX_TTL_MS,
};
use json::{Number, Value};
use std::process::ExitCode;

// ---- client --------------------------------------------------------------

/// `atrium ctl <cmd> …`: build a request from argv, send it to `ATRIUM_CTL`, print
/// the reply. Exit code reflects the reply's `ok`.
pub fn ctl_cmd(args: &[String]) -> ExitCode {
    // Help needs no session: `atrium ctl --help` answers from anywhere, and a
    // bare `atrium ctl` shows the same text as a usage error.
    if args.iter().any(|a| crate::help::wants(a)) {
        print!("{}", crate::help::CTL);
        return ExitCode::SUCCESS;
    }
    if args.is_empty() {
        eprintln!("atrium ctl: needs a command");
        eprint!("{}", crate::help::CTL);
        return ExitCode::FAILURE;
    }
    // `ping` is a liveness probe: it answers for itself, in one line and
    // within its own timeout, before anything below can speak or wait.
    let verb = args
        .iter()
        .find(|a| !matches!(a.as_str(), "--json" | "--no-color" | "--quiet"));
    if verb.map(String::as_str) == Some("ping") {
        return ping_cmd(args);
    }
    // Outside a pane there is no `ATRIUM_CTL`: fall back to the discovery file
    // when it names exactly one running session (token-free reads only, since
    // no pane token comes with it).
    let from_env = std::env::var(ENV_ADDRESS).ok().filter(|a| !a.is_empty());
    let address = match from_env.map_or_else(crate::ipc::discover_one, Ok) {
        Ok(address) => address,
        Err(why) => {
            eprintln!(
                "atrium ctl: not inside a ctl-enabled atrium session ({ENV_ADDRESS} unset), \
                 and {why}.\n\
                 Start atrium with `--allow-ctl` and run `atrium ctl` from one of its panes."
            );
            return ExitCode::FAILURE;
        }
    };
    let caller = std::env::var(ENV_PANE)
        .ok()
        .and_then(|p| p.parse::<usize>().ok());

    // `--json` prints the raw reply (for scripting); `--no-color` forces plain
    // text even on a TTY. Otherwise board/bus views render with SGR colors.
    let raw_json = args.iter().any(|a| a == "--json");
    let no_color = args.iter().any(|a| a == "--no-color");
    // `--quiet` prints no reply at all: for a hook whose stdout Claude Code
    // would otherwise read as the hook's own JSON output. The exit code still
    // says whether the request was taken.
    let quiet = args.iter().any(|a| a == "--quiet");
    let filtered: Vec<String> = args
        .iter()
        .filter(|a| !matches!(a.as_str(), "--json" | "--no-color" | "--quiet"))
        .cloned()
        .collect();
    let args = &filtered[..];
    let color = !no_color && should_color();

    // `--operator-token-file <path> [--operator <name>]`, before the verb: the
    // request is an operator's, not this pane's (if it runs in one at all).
    // The token is read from the file here and goes nowhere but the request.
    let (operator, args) = match take_operator_flags(args) {
        Ok(found) => found,
        Err(msg) => {
            eprintln!("atrium ctl: {msg}");
            return ExitCode::FAILURE;
        }
    };
    let operator_token = match operator {
        Some(file) => match crate::operator::client_token(
            std::path::Path::new(&file.path),
            file.name.as_deref(),
        ) {
            Ok(token) => Some(token),
            Err(msg) => {
                eprintln!("atrium ctl: {msg}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    let cred = match &operator_token {
        Some(token) => Cred::Operator(token),
        None => Cred::Pane(caller),
    };

    // `wait` is a client-side loop over `answer`/`status`: the server stays
    // one request, one reply, and a waiter that dies takes nothing with it.
    if args.first().map(String::as_str) == Some("wait") {
        return match parse_wait(args) {
            Ok(spec) => wait_cmd(&address, cred, &spec),
            Err(msg) => {
                eprintln!("atrium ctl: {msg}");
                eprint!("{}", crate::help::CTL);
                ExitCode::FAILURE
            }
        };
    }
    // `ask` queues the question, then polls `asked` for the reply the same way.
    if args.first().map(String::as_str) == Some("ask") {
        return match parse_ask(args) {
            Ok(spec) => ask_cmd(&address, cred, &spec),
            Err(msg) => {
                eprintln!("atrium ctl: {msg}");
                eprint!("{}", crate::help::CTL);
                ExitCode::FAILURE
            }
        };
    }

    let request = match build_pairs(args, cred) {
        Ok(r) => r,
        Err(msg) => {
            eprintln!("atrium ctl: {msg}");
            eprint!("{}", crate::help::CTL);
            return ExitCode::FAILURE;
        }
    };

    // `inbox --wait` is the one verb the server may hold (up to
    // `HOLD_DEADLINE`) before answering; its client budgets for that. Every
    // other verb keeps the short budgets, so a wedged endpoint still fails fast.
    let held =
        args.first().map(String::as_str) == Some("inbox") && args.iter().any(|a| a == "--wait");
    let outcome = if held {
        crate::ipc::request_held(&address, &request, crate::ipc::HOLD_DEADLINE)
    } else {
        crate::ipc::request(&address, &request)
    };
    match outcome {
        Ok(reply) => {
            // A `board` result renders as a table (unless --json); everything else
            // prints its JSON reply verbatim.
            if !quiet {
                match (args.first().map(String::as_str), raw_json) {
                    (Some("board"), false) => match render_board(&reply, color) {
                        Some(view) => println!("{view}"),
                        None => println!("{reply}"),
                    },
                    (Some("bus"), false) => match render_bus(&reply, color) {
                        Some(view) => println!("{view}"),
                        None => println!("{reply}"),
                    },
                    (Some("screen"), false) => match render_screen(&reply) {
                        Some(view) => println!("{view}"),
                        None => println!("{reply}"),
                    },
                    // Prometheus text, which ends in its own newline.
                    (Some("metrics"), false) => match render_metrics(&reply) {
                        Some(text) => print!("{text}"),
                        None => println!("{reply}"),
                    },
                    _ => println!("{reply}"),
                }
            }
            // A non-fatal advisory to STDERR (never stdout, which carries the JSON
            // reply): a `bus pub` that reached zero subscribers. Fires in both the
            // human and `--json` paths — stdout stays clean for `json::parse`.
            if let Some(warning) = zero_sub_warning(&reply) {
                eprintln!("atrium ctl: {warning}");
            }
            let ok = json::parse(&reply)
                .ok()
                .and_then(|v| v.get("ok").and_then(json::Value::as_bool))
                .unwrap_or(false);
            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("atrium ctl: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The default `ping --timeout`, in milliseconds: a run loop that is alive
/// answers within a tick, so a second is already generous.
pub const PING_DEFAULT_TIMEOUT_MS: u64 = 1_000;
/// The longest `ping --timeout` accepted, in milliseconds.
pub const PING_MAX_TIMEOUT_MS: u64 = 30_000;

/// Parse `ping [--timeout <ms>]` (the argv after the global flags) into the
/// probe's bound.
pub fn parse_ping(args: &[String]) -> Result<std::time::Duration, String> {
    let mut timeout_ms = PING_DEFAULT_TIMEOUT_MS;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--timeout" => {
                let t = value_at(args, i + 1, "--timeout needs a number of milliseconds")?;
                timeout_ms = parse_whole(t)
                    .map_err(|()| "--timeout must be a whole number of milliseconds".to_string())?
                    .filter(|ms| (1..=PING_MAX_TIMEOUT_MS).contains(ms))
                    .ok_or_else(|| {
                        format!("--timeout {t} must be 1..{PING_MAX_TIMEOUT_MS} milliseconds")
                    })?;
                i += 2;
            }
            other => return Err(format!("unexpected argument {other:?}")),
        }
    }
    Ok(std::time::Duration::from_millis(timeout_ms))
}

/// How a `ping` ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ping {
    /// The session's run loop answered; the reply line, as it came.
    Alive(String),
    /// Nothing is bound at the address (or no address was given).
    NoEndpoint(String),
    /// Something is at the address and refused the connection: on unix, the
    /// socket file of an atrium that is gone.
    Refused,
    /// No answer within the bound: nobody took the connection, or the run
    /// loop behind it is not turning.
    TimedOut(std::time::Duration),
    /// The exchange failed some other way, or what came back was not a ping
    /// reply.
    Failed(String),
}

impl Ping {
    /// The process exit code: `0` only for [`Ping::Alive`], `1` otherwise.
    pub fn exit_code(&self) -> u8 {
        match self {
            Ping::Alive(_) => 0,
            _ => 1,
        }
    }

    /// The one line that says why the probe failed (the reply itself when it
    /// did not).
    pub fn line(&self) -> String {
        match self {
            Ping::Alive(reply) => reply.clone(),
            Ping::NoEndpoint(why) => format!("no endpoint: {why}"),
            Ping::Refused => "connection refused: nothing is listening at the endpoint".to_string(),
            Ping::TimedOut(bound) => format!(
                "timeout: the run loop did not answer within {} ms",
                bound.as_millis()
            ),
            // One line, whatever the text was.
            Ping::Failed(why) => why.replace(['\r', '\n'], " "),
        }
    }
}

/// Probe the session at `address`: is its run loop answering, within
/// `timeout`? Never waits longer than `timeout`, whatever the endpoint does.
pub fn ping(address: &str, request: &str, timeout: std::time::Duration) -> Ping {
    let (address, request) = (address.to_string(), request.to_string());
    ping_with(timeout, move || {
        // On Windows the transport retries a missing pipe name for its whole
        // deadline (right for a client started before its atrium); a probe
        // asks once.
        if !nlipc::endpoint_exists(&address) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("nothing is bound at {address}"),
            ));
        }
        crate::ipc::request(&address, &request)
    })
}

/// [`ping`] over any exchange. The exchange runs on a thread of its own and
/// this waits for it at most `timeout`. The transport's write and read have
/// budgets, but they are its own (a 5 s stall, 30 s in total), on Windows the
/// connect retries a missing or busy pipe inside that total, and on unix the
/// connect is one blocking call with no deadline at all (nativelite-ipc
/// 0.2). Bounding the wait from outside holds for all of it at once. A
/// timed-out exchange is abandoned where it stands; the process is a probe and
/// exits on the caller's return.
fn ping_with(
    timeout: std::time::Duration,
    exchange: impl FnOnce() -> std::io::Result<String> + Send + 'static,
) -> Ping {
    use std::io::ErrorKind;
    use std::sync::mpsc::{channel, RecvTimeoutError};
    let (tx, rx) = channel();
    let spawned = std::thread::Builder::new()
        .name("atrium-ctl-ping".to_string())
        .spawn(move || {
            let _ = tx.send(exchange());
        });
    if let Err(e) = spawned {
        return Ping::Failed(format!("could not start the probe: {e}"));
    }
    match rx.recv_timeout(timeout) {
        Ok(Ok(reply)) => ping_reply(reply),
        Ok(Err(e)) => match e.kind() {
            ErrorKind::NotFound => Ping::NoEndpoint(e.to_string()),
            ErrorKind::ConnectionRefused => Ping::Refused,
            _ => Ping::Failed(e.to_string()),
        },
        Err(RecvTimeoutError::Timeout) => Ping::TimedOut(timeout),
        Err(RecvTimeoutError::Disconnected) => Ping::Failed("the probe died".to_string()),
    }
}

/// Is this reply line a run loop's answer to `ping`: `ok` true with an
/// `uptime_ms`? A refusal carries its `err`; anything else is not an answer.
fn ping_reply(reply: String) -> Ping {
    let Ok(v) = json::parse(&reply) else {
        return Ping::Failed("the endpoint answered, but not with a ping reply".to_string());
    };
    match v.get("ok").and_then(Value::as_bool) {
        Some(true) if v.get("uptime_ms").and_then(Value::as_i64).is_some() => Ping::Alive(reply),
        Some(false) => Ping::Failed(format!(
            "refused: {}",
            v.get("err").and_then(Value::as_str).unwrap_or("no reason")
        )),
        _ => Ping::Failed("the endpoint answered, but not with a ping reply".to_string()),
    }
}

/// `atrium ctl ping [--timeout <ms>]`: exit `0` and print the reply when the
/// session's run loop answered; otherwise exit `1` with one line on stderr
/// (no endpoint, connection refused, timeout). `--quiet` prints no reply.
fn ping_cmd(args: &[String]) -> ExitCode {
    let quiet = args.iter().any(|a| a == "--quiet");
    let own: Vec<String> = args
        .iter()
        .filter(|a| !matches!(a.as_str(), "--json" | "--no-color" | "--quiet"))
        .cloned()
        .collect();
    let outcome = match parse_ping(&own) {
        Err(msg) => {
            eprintln!("atrium ctl ping: {msg} (usage: atrium ctl ping [--timeout <ms>])");
            return ExitCode::FAILURE;
        }
        // A probe runs outside a pane: with no `ATRIUM_CTL` it reads the
        // session's discovery file, as every other token-free read does.
        Ok(timeout) => match std::env::var(ENV_ADDRESS)
            .ok()
            .filter(|a| !a.is_empty())
            .map_or_else(crate::ipc::discover_one, Ok)
        {
            Err(why) => Ping::NoEndpoint(format!("{ENV_ADDRESS} is unset, and {why}")),
            Ok(address) => {
                let caller = std::env::var(ENV_PANE)
                    .ok()
                    .and_then(|p| p.parse::<usize>().ok());
                match build_request(&own[..1], caller) {
                    Ok(request) => ping(&address, &request, timeout),
                    Err(e) => Ping::Failed(e.to_string()),
                }
            }
        },
    };
    match &outcome {
        Ping::Alive(reply) => {
            if !quiet {
                println!("{reply}");
            }
        }
        failed => eprintln!("atrium ctl ping: {}", failed.line()),
    }
    ExitCode::from(outcome.exit_code())
}

/// What `wait` waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitFor {
    /// A reported answer with a seq past `after`.
    Answer,
    /// The pane at its prompt, idle, ended or errored: nothing running.
    Idle,
    /// The pane gone (its `status` refused: no such pane).
    Exit,
}

/// A parsed `wait <target> [--for answer|idle|exit] [--timeout <secs>] [--after <seq>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitSpec {
    pub target: String,
    pub what: WaitFor,
    pub timeout_s: u64,
    /// For `answer`: the seq already read; the wait ends on a newer one.
    pub after: u64,
}

/// The default `--timeout`, in seconds.
pub const WAIT_DEFAULT_TIMEOUT_S: u64 = 300;
/// The longest `--timeout` accepted, in seconds: one hour.
pub const WAIT_MAX_TIMEOUT_S: u64 = 3600;
/// How often `wait` asks again.
const WAIT_POLL_MS: u64 = 500;

/// Parse a `wait` argv. Pure and unit-tested.
pub fn parse_wait(args: &[String]) -> Result<WaitSpec, String> {
    let target = value_at(args, 1, "wait needs a target (pane id or role)")?.clone();
    let mut spec = WaitSpec {
        target,
        what: WaitFor::Answer,
        timeout_s: WAIT_DEFAULT_TIMEOUT_S,
        after: 0,
    };
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--for" => {
                let w = value_at(args, i + 1, "--for needs answer, idle or exit")?;
                spec.what = match w.as_str() {
                    "answer" => WaitFor::Answer,
                    "idle" => WaitFor::Idle,
                    "exit" => WaitFor::Exit,
                    other => {
                        return Err(format!(
                            "--for: unknown {other:?} (use answer, idle or exit)"
                        ))
                    }
                };
                i += 2;
            }
            "--timeout" => {
                let t = value_at(args, i + 1, "--timeout needs a number of seconds")?;
                spec.timeout_s = parse_whole(t)
                    .map_err(|()| "--timeout must be a whole number of seconds".to_string())?
                    .filter(|n| *n >= 1 && *n <= WAIT_MAX_TIMEOUT_S)
                    .ok_or_else(|| {
                        format!("--timeout {t} must be 1..{WAIT_MAX_TIMEOUT_S} seconds")
                    })?;
                i += 2;
            }
            "--after" => {
                let a = value_at(args, i + 1, "--after needs a seq")?;
                spec.after = parse_whole(a)
                    .map_err(|()| "--after must be a whole number".to_string())?
                    .ok_or_else(|| format!("--after {a} is too large"))?;
                i += 2;
            }
            other => return Err(format!("wait: unexpected argument {other:?}")),
        }
    }
    Ok(spec)
}

/// Does `reply` (one `answer` or `status` reply, as JSON text) end the wait?
/// Pure: the loop is tested through this.
pub fn wait_done(spec: &WaitSpec, reply: &str) -> bool {
    let Ok(v) = json::parse(reply) else {
        return false;
    };
    let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(false);
    match spec.what {
        WaitFor::Answer => {
            ok && v
                .get("seq")
                .and_then(Value::as_i64)
                .is_some_and(|s| s >= 0 && (s as u64) > spec.after)
        }
        WaitFor::Idle => {
            ok && matches!(
                v.get("status").and_then(Value::as_str),
                Some("waiting-prompt") | Some("idle") | Some("ended") | Some("errored")
            )
        }
        // A refused status for a pane that was there is the exit: the reply
        // names no such pane.
        WaitFor::Exit => !ok,
    }
}

/// The `wait` loop: ask every [`WAIT_POLL_MS`] until [`wait_done`] or the
/// timeout, printing the last reply (or a timeout error) as the result.
fn wait_cmd(address: &str, cred: Cred<'_>, spec: &WaitSpec) -> ExitCode {
    let verb = match spec.what {
        WaitFor::Answer => "answer",
        WaitFor::Idle | WaitFor::Exit => "status",
    };
    let request = match build_pairs(&[verb.to_string(), spec.target.clone()], cred) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("atrium ctl: {e}");
            return ExitCode::FAILURE;
        }
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(spec.timeout_s);
    loop {
        match crate::ipc::request(address, &request) {
            Ok(reply) => {
                if wait_done(spec, &reply) {
                    println!("{reply}");
                    return ExitCode::SUCCESS;
                }
            }
            Err(e) => {
                // The channel itself is gone: for `exit` that is the answer.
                if spec.what == WaitFor::Exit {
                    println!(
                        "{}",
                        super::reply_err(&format!("atrium is gone: {e}")).to_json()
                    );
                    return ExitCode::SUCCESS;
                }
                eprintln!("atrium ctl: {e}");
                return ExitCode::FAILURE;
            }
        }
        if std::time::Instant::now() >= deadline {
            println!(
                "{}",
                super::reply_err(&format!(
                    "timeout after {}s waiting for {} of {}",
                    spec.timeout_s,
                    verb_label(spec.what),
                    spec.target
                ))
                .to_json()
            );
            return ExitCode::FAILURE;
        }
        std::thread::sleep(std::time::Duration::from_millis(WAIT_POLL_MS));
    }
}

/// A parsed `ask <target> [--timeout <secs>] <question...>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskSpec {
    pub target: String,
    pub text: String,
    pub timeout_s: u64,
}

/// The default `ask --timeout`, in seconds: a fork answers in well under a
/// minute; a pane whose mod is gone never does.
pub const ASK_DEFAULT_TIMEOUT_S: u64 = 120;
/// The longest `ask --timeout` accepted: ten minutes.
pub const ASK_MAX_TIMEOUT_S: u64 = 600;

/// Parse an `ask` argv. Pure and unit-tested. The question is every token
/// after the target and the flags, space-joined, so it needs no quoting.
pub fn parse_ask(args: &[String]) -> Result<AskSpec, String> {
    let target = value_at(args, 1, "ask needs a target (pane id or role)")?.clone();
    let mut timeout_s = ASK_DEFAULT_TIMEOUT_S;
    let mut words: Vec<&str> = Vec::new();
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--timeout" if words.is_empty() => {
                let t = value_at(args, i + 1, "--timeout needs a number of seconds")?;
                timeout_s = parse_whole(t)
                    .map_err(|()| "--timeout must be a whole number of seconds".to_string())?
                    .filter(|n| *n >= 1 && *n <= ASK_MAX_TIMEOUT_S)
                    .ok_or_else(|| {
                        format!("--timeout {t} must be 1..{ASK_MAX_TIMEOUT_S} seconds")
                    })?;
                i += 2;
            }
            w => {
                words.push(w);
                i += 1;
            }
        }
    }
    let text = words.join(" ");
    if text.trim().is_empty() {
        return Err("ask needs a question after the target".to_string());
    }
    Ok(AskSpec {
        target,
        text,
        timeout_s,
    })
}

/// Does `reply` (one `asked` reply, as JSON text) carry the answer? A refused
/// reply ends the wait too: the pane is gone, or the ask is not ours.
pub fn ask_done(reply: &str) -> bool {
    let Ok(v) = json::parse(reply) else {
        return false;
    };
    let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(false);
    !ok || v.get("reply").and_then(Value::as_str).is_some()
}

/// The `ask` loop: queue the question, then poll `asked` every
/// [`WAIT_POLL_MS`] until the reply or the timeout.
fn ask_cmd(address: &str, cred: Cred<'_>, spec: &AskSpec) -> ExitCode {
    let queued = match build_pairs(
        &["ask".to_string(), spec.target.clone(), spec.text.clone()],
        cred,
    ) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("atrium ctl: {e}");
            return ExitCode::FAILURE;
        }
    };
    let first = match crate::ipc::request(address, &queued) {
        Ok(reply) => reply,
        Err(e) => {
            eprintln!("atrium ctl: {e}");
            return ExitCode::FAILURE;
        }
    };
    let parsed = json::parse(&first).ok();
    let id = parsed
        .as_ref()
        .filter(|v| v.get("ok").and_then(Value::as_bool) == Some(true))
        .and_then(|v| v.get("id").and_then(Value::as_i64))
        .filter(|n| *n > 0);
    let Some(id) = id else {
        println!("{first}");
        return ExitCode::FAILURE;
    };
    let pane = parsed
        .as_ref()
        .and_then(|v| v.get("pane").and_then(Value::as_i64))
        .map(|n| n.to_string())
        .unwrap_or_else(|| spec.target.clone());
    let poll = match build_pairs(&["asked".to_string(), pane, id.to_string()], cred) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("atrium ctl: {e}");
            return ExitCode::FAILURE;
        }
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(spec.timeout_s);
    loop {
        std::thread::sleep(std::time::Duration::from_millis(WAIT_POLL_MS));
        match crate::ipc::request(address, &poll) {
            Ok(reply) => {
                if ask_done(&reply) {
                    let ok = json::parse(&reply)
                        .ok()
                        .and_then(|v| v.get("ok").and_then(Value::as_bool))
                        .unwrap_or(false);
                    println!("{reply}");
                    return if ok {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    };
                }
            }
            Err(e) => {
                eprintln!("atrium ctl: {e}");
                return ExitCode::FAILURE;
            }
        }
        if std::time::Instant::now() >= deadline {
            println!(
                "{}",
                super::reply_err(&format!(
                    "timeout after {}s waiting for {} to answer ask #{id}; read it later with \
                     atrium ctl asked {} {id}",
                    spec.timeout_s, spec.target, spec.target
                ))
                .to_json()
            );
            return ExitCode::FAILURE;
        }
    }
}

fn verb_label(w: WaitFor) -> &'static str {
    match w {
        WaitFor::Answer => "an answer",
        WaitFor::Idle => "idle",
        WaitFor::Exit => "exit",
    }
}

/// True when stdout is a terminal and `NO_COLOR` is not set — the standard
/// condition for emitting SGR color codes. Also gates OSC-8 hyperlinks.
fn should_color() -> bool {
    use std::io::IsTerminal;
    std::io::stdout().is_terminal() && std::env::var("NO_COLOR").is_err()
}

/// Absorb one argv token into a `field=value` list, tolerating **unquoted spaced
/// values**. A token that contains `=` starts a new field (`name` = everything
/// after the first `=`); a token with no `=` is a *continuation* — appended,
/// space-joined, to the current field's value. So the shell-split argv
/// `["msg=merged", "the", "PR", "url=http://x"]` becomes `msg="merged the PR"`,
/// `url="http://x"` without the caller needing to quote. Errors if a continuation
/// arrives before any field has been named.
fn absorb_field_token(fields: &mut Vec<(String, String)>, tok: &str) -> Result<(), String> {
    if let Some((f, val)) = tok.split_once('=') {
        // The payload is an ordered list on the wire: a repeated name would
        // reach the server twice and one would win silently.
        if fields.iter().any(|(have, _)| have == f) {
            return Err(format!("field {f:?} given twice"));
        }
        fields.push((f.to_string(), val.to_string()));
    } else if let Some((_, last)) = fields.last_mut() {
        last.push(' ');
        last.push_str(tok);
    } else {
        return Err(format!("expected field=value, got {tok:?}"));
    }
    Ok(())
}

/// Convert accumulated `(field, value)` string pairs into a JSON object value.
fn fields_to_value(fields: Vec<(String, String)>) -> Value {
    Value::Object(
        fields
            .into_iter()
            .map(|(f, v)| (f, Value::String(v)))
            .collect(),
    )
}

/// Parse a non-negative whole number, telling "too large" (`Ok(None)`) apart
/// from "not a number" (`Err`), whatever the platform's word size.
fn parse_whole(tok: &str) -> Result<Option<u64>, ()> {
    match tok.parse::<u64>() {
        Ok(n) => Ok(Some(n)),
        Err(e) if *e.kind() == std::num::IntErrorKind::PosOverflow => Ok(None),
        Err(_) => Err(()),
    }
}

/// The token at `idx` — a positional, or a flag's value — unless it is missing
/// or is itself a flag, which is the error `missing`. A flag's value taken
/// blindly swallowed the next flag: `--role --here` set role="--here" and lost
/// the placement.
fn value_at<'a>(args: &'a [String], idx: usize, missing: &str) -> Result<&'a String, String> {
    args.get(idx)
        .filter(|t| !t.starts_with('-'))
        .ok_or_else(|| missing.to_string())
}

/// The JSON request under construction: `(key, value)` pairs in wire order.
type Pairs = Vec<(&'static str, Value)>;

/// Why `atrium ctl` argv could not become a request. Always the caller's usage,
/// never the session's state, which is why `ctl_cmd` answers it with the help
/// text. The message names what was wrong (`"send needs text after the target"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError(String);

impl UsageError {
    /// The message, without the `atrium ctl:` prefix.
    pub fn message(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

/// Turn `atrium ctl` argv (after the `ctl` word) + caller id into a JSON request
/// line. Pure and testable. A router: `caller` and `token` first, then the
/// subcommand's own builder below, each of which documents its grammar.
pub fn build_request(args: &[String], caller: Option<usize>) -> Result<String, UsageError> {
    build_pairs(args, Cred::Pane(caller)).map_err(UsageError)
}

/// Whose request the client is building. No `Debug`: one arm holds a secret.
#[derive(Clone, Copy)]
enum Cred<'a> {
    /// A pane's: its id (`ATRIUM_PANE`) and, read when the request is built,
    /// its capability token (`ATRIUM_TOKEN`).
    Pane(Option<usize>),
    /// An operator's: the token read from `--operator-token-file`.
    Operator(&'a str),
}

/// The operator flags of one `atrium ctl` run.
#[derive(Debug, PartialEq, Eq)]
struct OperatorFile {
    path: String,
    /// `--operator <name>`: which entry, when the file names several.
    name: Option<String>,
}

/// Take `--operator-token-file <path>` and `--operator <name>` (either as
/// `--flag value` or `--flag=value`) off the **front** of the arguments.
/// Before the verb only: past it, everything is the verb's own, and `send`'s
/// text may say anything. Each at most once; a name needs a file.
fn take_operator_flags(args: &[String]) -> Result<(Option<OperatorFile>, &[String]), String> {
    const FILE: &str = crate::operator::FLAG;
    const NAME: &str = "--operator";
    let mut path: Option<String> = None;
    let mut name: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let (slot, flag, value, used) = if a == FILE || a == NAME {
            let slot = if a == FILE { &mut path } else { &mut name };
            let missing = format!("{a} needs a value");
            (slot, a, value_at(args, i + 1, &missing)?.clone(), 2)
        } else if let Some(v) = a.strip_prefix(FILE).and_then(|r| r.strip_prefix('=')) {
            (&mut path, FILE, v.to_string(), 1)
        } else if let Some(v) = a.strip_prefix(NAME).and_then(|r| r.strip_prefix('=')) {
            (&mut name, NAME, v.to_string(), 1)
        } else {
            break;
        };
        if value.is_empty() {
            return Err(format!("{flag} needs a value"));
        }
        if slot.replace(value).is_some() {
            return Err(format!("{flag} may be given only once"));
        }
        i += used;
    }
    let rest = &args[i..];
    match (path, name) {
        (None, Some(_)) => Err(format!("{NAME} goes with {FILE} <path>")),
        (None, None) => Ok((None, rest)),
        (Some(_), _) if rest.is_empty() => Err("needs a command after the operator flags".into()),
        (Some(path), name) => Ok((Some(OperatorFile { path, name }), rest)),
    }
}

/// The head of a request: who it is from. `pane_token` is the `ATRIUM_TOKEN`
/// of the pane the client runs in, if it runs in one.
///
/// One credential per request. An operator's request names no pane and
/// carries no pane token, even when the client runs inside a pane and has
/// one: the server refuses a request that carries both.
fn credential_pairs(cred: Cred<'_>, pane_token: Option<String>) -> Result<Pairs, String> {
    let mut pairs: Pairs = Vec::new();
    match cred {
        Cred::Pane(caller) => {
            if let Some(c) = caller {
                let c = i64::try_from(c).map_err(|_| format!("caller id {c} is out of range"))?;
                pairs.push(("caller", Value::Number(Number::Int(c))));
            }
            if let Some(tok) = pane_token.filter(|t| !t.is_empty()) {
                pairs.push(("token", Value::String(tok)));
            }
        }
        Cred::Operator(token) => {
            pairs.push(("operator_token", Value::String(token.to_string())));
        }
    }
    Ok(pairs)
}

/// [`build_request`]'s body. The subcommand builders word their errors as plain
/// strings; the public boundary types them once.
fn build_pairs(args: &[String], cred: Cred<'_>) -> Result<String, String> {
    // The capability token authenticates a pane. It is env-sourced (like the
    // endpoint address and the caller id in `ctl_cmd`); tests, which never set
    // `ATRIUM_TOKEN`, simply send no token and are treated as unauthenticated.
    let mut pairs = credential_pairs(cred, std::env::var(ENV_TOKEN).ok())?;
    match args.first().map(String::as_str) {
        Some("spawn") => spawn_req(args, &mut pairs)?,
        Some("list") => {
            pairs.push(("cmd", s("list")));
        }
        Some("ping") => {
            // `--timeout` is the client's own bound ([`parse_ping`]); the
            // request carries nothing but the verb.
            pairs.push(("cmd", s("ping")));
        }
        Some("metrics") => {
            if let Some(extra) = args.get(1) {
                return Err(format!("metrics: unexpected argument {extra:?}"));
            }
            pairs.push(("cmd", s("metrics")));
        }
        Some("send") => send_req(args, &mut pairs)?,
        Some("status") => status_req(args, &mut pairs)?,
        Some("kill") => kill_req(args, &mut pairs)?,
        Some("command") => command_req(args, &mut pairs)?,
        Some("audit") => audit_req(args, &mut pairs)?,
        Some("board") => board_req(args, &mut pairs)?,
        Some("bus") => bus_req(args, &mut pairs)?,
        Some("respawn") => respawn_req(args, &mut pairs)?,
        Some("hello") => hello_req(args, &mut pairs)?,
        Some("report") => report_req(args, &mut pairs)?,
        Some("whoami") => {
            pairs.push(("cmd", s("whoami")));
        }
        Some("inbox") => {
            pairs.push(("cmd", s("inbox")));
            // `--wait`: hold until a delivery lands. The only flag the verb
            // takes; anything else is a usage error, not silently a poll.
            match args.get(1).map(String::as_str) {
                None => {}
                Some("--wait") if args.len() == 2 => pairs.push(("wait", Value::Bool(true))),
                Some(other) => return Err(format!("inbox: unexpected argument {other:?}")),
            }
        }
        Some("answer") => {
            pairs.push(("cmd", s("answer")));
            let target = value_at(args, 1, "answer needs a target (pane id or role)")?;
            pairs.push(("target", Value::String(target.clone())));
        }
        Some("screen") => {
            pairs.push(("cmd", s("screen")));
            let target = value_at(args, 1, "screen needs a target (pane id or role)")?;
            if let Some(extra) = args.get(2) {
                return Err(format!("screen: unexpected argument {extra:?}"));
            }
            pairs.push(("target", Value::String(target.clone())));
        }
        Some("press") => {
            let how = "press takes <target> <key> --seen <what screen gave>";
            let [_, target, key, flag, seen] = args else {
                return Err(how.to_string());
            };
            if flag != "--seen" {
                return Err(how.to_string());
            }
            pairs.push(("cmd", s("press")));
            pairs.push(("target", s(target)));
            pairs.push(("key", s(&key.to_ascii_lowercase())));
            pairs.push(("seen", s(seen)));
        }
        Some("ask") => {
            // `ctl_cmd` runs `ask` as a loop; this is the queueing request
            // it starts with: `ask <target> <question>` (already joined).
            pairs.push(("cmd", s("ask")));
            let target = value_at(args, 1, "ask needs a target (pane id or role)")?;
            let text = args[2.min(args.len())..].join(" ");
            if text.trim().is_empty() {
                return Err("ask needs a question after the target".to_string());
            }
            pairs.push(("target", Value::String(target.clone())));
            pairs.push(("text", Value::String(text)));
        }
        Some("asked") => {
            pairs.push(("cmd", s("asked")));
            let target = value_at(args, 1, "asked needs a target (pane id or role)")?;
            let id = value_at(args, 2, "asked needs the ask's id")?;
            let n = parse_whole(id)
                .map_err(|()| format!("asked: the id must be a number, got {id:?}"))?
                .and_then(|n| i64::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("asked: bad id {id:?}"))?;
            pairs.push(("target", Value::String(target.clone())));
            pairs.push(("id", Value::Number(Number::Int(n))));
        }
        Some("who") => {
            pairs.push(("cmd", s("who")));
            let path = value_at(args, 1, "who needs a path")?;
            pairs.push(("path", Value::String(path.clone())));
        }
        Some(other) => return Err(format!("unknown subcommand {other:?}")),
        None => {
            return Err(
                "needs a subcommand: spawn | list | send | status | kill | audit | board | bus | \
                 respawn | hello | report | whoami | answer | wait | inbox [--wait] | ask | \
                 asked | who | screen | press"
                    .to_string(),
            )
        }
    }
    Ok(obj(pairs).to_string())
}

/// `spawn [--role R] [--identity I] [--mode M] [--worktree W] [--here [--beside P] [--size S] | --window] [--no-focus] -- <cmd...>`
fn spawn_req(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    pairs.push(("cmd", s("spawn")));
    let mut role: Option<String> = None;
    let mut identity: Option<String> = None;
    let mut new_window = true;
    let mut focus = true;
    let mut beside: Option<i64> = None;
    let mut size: Option<String> = None;
    let mut mode: Option<TrustMode> = None;
    let mut worktree: Option<String> = None;
    let mut hold = false;
    let mut shared = false;
    let mut fork_of: Option<String> = None;
    let mut saw_command = false;
    let mut argv: Vec<String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--worktree" => {
                worktree = Some(value_at(args, i + 1, "--worktree needs a name")?.clone());
                i += 2;
            }
            "--fork-of" => {
                fork_of = Some(value_at(args, i + 1, "--fork-of needs a pane id or role")?.clone());
                i += 2;
            }
            "--mode" => {
                let k = value_at(
                    args,
                    i + 1,
                    "--mode needs a value (plan, accept, or automode)",
                )?;
                mode = Some(TrustMode::from_policy_keyword(k).ok_or_else(|| {
                    format!("--mode: unknown {k:?} (use plan, accept, or automode)")
                })?);
                i += 2;
            }
            "--role" => {
                role = Some(value_at(args, i + 1, "--role needs a value")?.clone());
                i += 2;
            }
            "--identity" => {
                identity = Some(value_at(args, i + 1, "--identity needs a value")?.clone());
                i += 2;
            }
            "--here" => {
                new_window = false;
                i += 1;
            }
            "--no-focus" => {
                focus = false;
                i += 1;
            }
            "--beside" => {
                let tok = value_at(args, i + 1, "--beside needs a pane id")?;
                beside = Some(match parse_whole(tok) {
                    Ok(Some(n)) => i64::try_from(n)
                        .map_err(|_| format!("--beside: pane id {tok:?} is too large"))?,
                    Ok(None) => return Err(format!("--beside: pane id {tok:?} is too large")),
                    Err(()) => {
                        return Err(format!(
                            "--beside: {tok:?} is not a pane id (a number; roles are not accepted here)"
                        ))
                    }
                });
                i += 2;
            }
            "--size" => {
                let tok = value_at(args, i + 1, "--size needs a value (N% or N cells)")?;
                // Validated here so a typo is refused before the request is
                // sent; the wire carries the text as written.
                parse_spawn_size(tok)?;
                size = Some(tok.clone());
                i += 2;
            }
            "--window" => {
                new_window = true;
                i += 1;
            }
            // The tmux shim's placeholder for Claude Code 2.1.325's
            // `split-window … -- cat`; see `SpawnReq::hold`.
            "--hold" => {
                hold = true;
                i += 1;
            }
            "--shared" => {
                shared = true;
                i += 1;
            }
            "--" => {
                argv = args[i + 1..].to_vec();
                saw_command = true;
                break;
            }
            other => return Err(format!("unexpected argument {other:?} (use `-- <cmd>`)")),
        }
    }
    if hold {
        // A placeholder is atrium's own waiting program, beside the caller:
        // it names no command and nothing a worker would carry.
        if new_window {
            return Err("--hold goes with --here (a placeholder sits beside its lead)".to_string());
        }
        if saw_command
            || role.is_some()
            || identity.is_some()
            || mode.is_some()
            || worktree.is_some()
            || shared
            || fork_of.is_some()
        {
            return Err(
                "--hold is a placeholder: it takes no command, --role, --identity, --mode, \
                 --worktree, --shared or --fork-of"
                    .to_string(),
            );
        }
        pairs.push(("hold", Value::Bool(true)));
    }
    // No `-- <cmd>`: the server spawns the caller's own kind (codex from a
    // codex pane, claude from a claude pane; claude from anything else).
    if let Some(r) = role {
        pairs.push(("role", Value::String(r)));
    }
    if let Some(x) = identity {
        pairs.push(("identity", Value::String(x)));
    }
    if let Some(m) = mode {
        pairs.push(("mode", Value::String(m.policy_label().to_string())));
    }
    if let Some(w) = worktree {
        pairs.push(("worktree", Value::String(w)));
    }
    if shared {
        pairs.push(("shared", Value::Bool(true)));
    }
    if let Some(t) = fork_of {
        pairs.push(("fork_of", Value::String(t)));
    }
    pairs.push(("window", Value::Bool(new_window)));
    if !focus {
        pairs.push(("focus", Value::Bool(false)));
    }
    if let Some(b) = beside {
        if new_window {
            return Err("--beside goes with --here (a new window sits beside nothing)".to_string());
        }
        pairs.push(("beside", Value::Number(Number::Int(b))));
    }
    if let Some(sz) = size {
        if new_window {
            return Err("--size goes with --here (a new window is not a split)".to_string());
        }
        pairs.push(("size", Value::String(sz)));
    }
    pairs.push((
        "argv",
        Value::Array(argv.into_iter().map(Value::String).collect()),
    ));
    Ok(())
}

/// `send <target> <text...>`
fn send_req(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    pairs.push(("cmd", s("send")));
    let target = value_at(args, 1, "send needs a target (pane id or role)")?;
    let text = args[2..].join(" ");
    if text.trim().is_empty() {
        return Err("send needs text after the target".to_string());
    }
    pairs.push(("target", Value::String(target.clone())));
    pairs.push(("text", Value::String(text)));
    Ok(())
}

/// `command <target> /<name>`: one slash command and nothing after it. The
/// name is checked here as the server checks it, so a typo is a usage error
/// and not a round trip.
fn command_req(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    pairs.push(("cmd", s("command")));
    let target = value_at(args, 1, "command needs a target (pane id or role)")?;
    let name = value_at(
        args,
        2,
        "command needs a slash command after the target, such as /compact",
    )?;
    if args.len() > 3 {
        return Err(
            "command takes one slash command and no arguments; to say more, use `ctl send`"
                .to_string(),
        );
    }
    if !super::is_command_name(name) {
        return Err(
            "command needs a slash command name: / then 1 to 64 of a-z A-Z 0-9 _ - :, such \
             as /compact"
                .to_string(),
        );
    }
    pairs.push(("target", Value::String(target.clone())));
    pairs.push(("name", Value::String(name.clone())));
    Ok(())
}

/// `status [target]`
fn status_req(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    pairs.push(("cmd", s("status")));
    if let Some(target) = args.get(1).filter(|t| !t.starts_with('-')) {
        pairs.push(("target", Value::String(target.clone())));
    }
    Ok(())
}

/// `kill <target>`
fn kill_req(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    pairs.push(("cmd", s("kill")));
    let target = value_at(args, 1, "kill needs a target (pane id or role)")?;
    pairs.push(("target", Value::String(target.clone())));
    Ok(())
}

/// `hello mod=<version> [engine=<version>] [caps=<a,b,...>]` — a pane's mod
/// announcing itself. Field tokens, like `board set`; `caps` is a comma list.
fn hello_req(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    pairs.push(("cmd", s("hello")));
    let mut fields: Vec<(String, String)> = Vec::new();
    for a in &args[1.min(args.len())..] {
        absorb_field_token(&mut fields, a).map_err(|e| format!("hello: {e}"))?;
    }
    let mut saw_mod = false;
    for (k, val) in fields {
        match k.as_str() {
            "mod" => {
                saw_mod = true;
                pairs.push(("mod", Value::String(val)));
            }
            "engine" => pairs.push(("engine", Value::String(val))),
            "caps" => pairs.push((
                "caps",
                Value::Array(
                    val.split(',')
                        .map(str::trim)
                        .filter(|c| !c.is_empty())
                        .map(|c| Value::String(c.to_string()))
                        .collect(),
                ),
            )),
            other => {
                return Err(format!(
                    "hello: unknown field {other:?} (use mod, engine, caps)"
                ))
            }
        }
    }
    if !saw_mod {
        return Err("hello needs mod=<version>".to_string());
    }
    Ok(())
}

/// `report [status=<s>] [reason=<r>] [context=<pct>] [cost=<usd> [since=<ms>]] [turns=<n>] [answer=<text...>]
/// [doing=<caption>] [touched=<path>]... [ask=<id> reply=<text>]`
/// — a pane's mod reporting about itself. Numbers are typed on the wire so the
/// server never parses text it did not ask for. `touched` may repeat: one
/// real path per token, so a path with a comma or a space survives.
fn report_req(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    pairs.push(("cmd", s("report")));
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut touched: Vec<Value> = Vec::new();
    for a in &args[1.min(args.len())..] {
        if let Some(path) = a.strip_prefix("touched=") {
            if !path.trim().is_empty() {
                touched.push(Value::String(path.to_string()));
            }
            continue;
        }
        absorb_field_token(&mut fields, a).map_err(|e| format!("report: {e}"))?;
    }
    if fields.is_empty() && touched.is_empty() {
        return Err(
            "report needs at least one field=value (status, reason, context, cost, turns, \
             answer, doing, touched, ask+reply)"
                .to_string(),
        );
    }
    if !touched.is_empty() {
        pairs.push(("touched", Value::Array(touched)));
    }
    for (k, val) in fields {
        match k.as_str() {
            "status" => pairs.push(("status", Value::String(val))),
            "reason" => pairs.push(("reason", Value::String(val))),
            "answer" => pairs.push(("answer", Value::String(val))),
            "doing" => pairs.push(("doing", Value::String(val))),
            // The mod's own failure counts, as it wrote them: the server
            // parses and bounds them (`modstate::parse_fail_counts`).
            "fail" => pairs.push(("fail", Value::String(val))),
            "fail_class" => pairs.push(("fail_class", Value::String(val))),
            "fail_msg" => pairs.push(("fail_msg", Value::String(val))),
            "fail_at" => pairs.push(("fail_at", Value::String(val))),
            "fail_thrown" => {
                let n = parse_whole(&val)
                    .map_err(|()| format!("report: fail_thrown must be a whole number, got {val:?}"))?
                    .and_then(|n| i64::try_from(n).ok())
                    .ok_or_else(|| format!("report: fail_thrown {val} is too large"))?;
                pairs.push(("fail_thrown", Value::Number(Number::Int(n))));
            }
            "reply" => pairs.push(("reply", Value::String(val))),
            "ask" => {
                let n = parse_whole(&val)
                    .map_err(|()| format!("report: ask must be the ask's id, got {val:?}"))?
                    .and_then(|n| i64::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| format!("report: bad ask id {val:?}"))?;
                pairs.push(("ask", Value::Number(Number::Int(n))));
            }
            "context" => {
                let n = parse_whole(&val)
                    .map_err(|()| format!("report: context must be a whole number, got {val:?}"))?
                    .filter(|n| *n <= 100)
                    .ok_or_else(|| format!("report: context must be 0..100, got {val:?}"))?;
                pairs.push(("context", Value::Number(Number::Int(n as i64))));
            }
            "turns" => {
                let n = parse_whole(&val)
                    .map_err(|()| format!("report: turns must be a whole number, got {val:?}"))?
                    .and_then(|n| i64::try_from(n).ok())
                    .ok_or_else(|| format!("report: turns {val} is too large"))?;
                pairs.push(("turns", Value::Number(Number::Int(n))));
            }
            "cost" => {
                let c: f64 = val
                    .trim()
                    .parse()
                    .ok()
                    .filter(|c: &f64| c.is_finite() && *c >= 0.0)
                    .ok_or_else(|| {
                        format!("report: cost must be a non-negative number, got {val:?}")
                    })?;
                pairs.push(("cost", Value::Number(Number::Float(c))));
            }
            // When the engine's count of that cost began, in ms since the
            // epoch (`Budget::reported`).
            "since" => {
                let n = parse_whole(&val)
                    .map_err(|()| format!("report: since must be a whole number, got {val:?}"))?
                    .and_then(|n| i64::try_from(n).ok())
                    .ok_or_else(|| format!("report: since {val} is too large"))?;
                pairs.push(("since", Value::Number(Number::Int(n))));
            }
            other => {
                return Err(format!(
                    "report: unknown field {other:?} (use status, reason, context, cost, since, turns, \
                     answer, doing, touched, ask, reply, fail, fail_class, fail_at, fail_thrown, fail_msg)"
                ))
            }
        }
    }
    Ok(())
}

/// `audit [tail]`
fn audit_req(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    pairs.push(("cmd", s("audit")));
    if let Some(tok) = args.get(1).filter(|t| !t.starts_with('-')) {
        let n = parse_whole(tok)
            .map_err(|()| format!("audit tail must be a number, got {tok:?}"))?
            .and_then(|n| i64::try_from(n).ok())
            .ok_or_else(|| format!("audit tail {tok} is too large"))?;
        pairs.push(("tail", Value::Number(Number::Int(n))));
    }
    Ok(())
}

/// `board set|get|list|del|claim|release …`
fn board_req(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    pairs.push(("cmd", s("board")));
    let sub = args
        .get(1)
        .map(String::as_str)
        .ok_or_else(|| "board needs set|get|list|del|claim|release".to_string())?;
    pairs.push(("op", s(sub)));
    match sub {
        "set" => {
            let key = value_at(args, 2, "board set needs a key")?;
            pairs.push(("key", Value::String(key.clone())));
            // Remaining args are `field=value` pairs (empty value clears);
            // unquoted spaced values are joined across tokens.
            let mut fields: Vec<(String, String)> = Vec::new();
            for a in &args[3.min(args.len())..] {
                absorb_field_token(&mut fields, a).map_err(|e| format!("board set: {e}"))?;
            }
            if fields.is_empty() {
                return Err("board set needs at least one field=value".to_string());
            }
            pairs.push(("fields", fields_to_value(fields)));
        }
        "get" | "del" | "release" | "claim" => {
            let key = value_at(args, 2, &format!("board {sub} needs a key"))?;
            pairs.push(("key", Value::String(key.clone())));
            // `claim` only: an optional `--ttl SECS` overrides the default lease.
            if let Some(pos) = args
                .iter()
                .position(|a| a == "--ttl")
                .filter(|_| sub == "claim")
            {
                let tok = value_at(args, pos + 1, "--ttl needs a value in seconds")?;
                // Capped at MAX_TTL_MS, not just i64: the server adds the
                // lease to now_ms.
                let ms = parse_whole(tok)
                    .map_err(|()| "--ttl must be a whole number of seconds".to_string())?
                    .and_then(|secs| secs.checked_mul(1000))
                    .filter(|ms| *ms <= MAX_TTL_MS)
                    .ok_or_else(|| format!("--ttl {tok} is too large (at most 365 days)"))?;
                pairs.push(("ttl_ms", Value::Number(Number::Int(ms as i64))));
            }
        }
        "list" => {}
        other => {
            return Err(format!(
                "board op must be set|get|list|del|claim|release (got {other:?})"
            ))
        }
    }
    Ok(())
}

/// `bus pub|sub|unsub|feed|resolve|topics …`
fn bus_req(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    pairs.push(("cmd", s("bus")));
    let sub = args
        .get(1)
        .map(String::as_str)
        .ok_or_else(|| "bus needs pub|sub|unsub|feed|resolve".to_string())?;
    pairs.push(("op", s(sub)));
    match sub {
        "pub" => bus_pub(args, pairs)?,
        "sub" | "unsub" => {
            let topics: Vec<Value> = args[2.min(args.len())..]
                .iter()
                .filter(|t| !t.starts_with('-'))
                .map(|t| Value::String(t.clone()))
                .collect();
            if sub == "sub" && topics.is_empty() {
                return Err("bus sub needs at least one topic (or `*` for all)".to_string());
            }
            pairs.push(("topics", Value::Array(topics)));
        }
        "feed" => bus_feed(args, pairs)?,
        "resolve" => {
            let tok = value_at(args, 2, "bus resolve needs a seq")?;
            let seq = tok
                .parse::<i64>()
                .map_err(|_| format!("bus resolve: seq must be a number, got {tok:?}"))?;
            pairs.push(("seq", Value::Number(Number::Int(seq.max(0)))));
        }
        // No arguments: the op token alone (already pushed) is the request.
        "topics" => {}
        other => {
            return Err(format!(
                "bus op must be pub|sub|unsub|feed|resolve|topics (got {other:?})"
            ))
        }
    }
    Ok(())
}

/// `bus pub <topic> [--decision | --kind K] [--new] [--to R] field=value…`
fn bus_pub(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    let topic = value_at(args, 2, "bus pub needs a topic")?;
    pairs.push(("topic", Value::String(topic.clone())));
    // Default FYI; `--decision` (or `--kind K`) escalates. Remaining
    // args are `field=value` pairs (unquoted spaced values are
    // joined across tokens) — the structured payload.
    let mut kind = crate::bus::Kind::Fyi;
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut create = false;
    let mut i = 3.min(args.len());
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "--decision" => {
                kind = crate::bus::Kind::DecisionNeeded;
                i += 1;
            }
            "--new" => {
                // Deliberately create a not-yet-seen topic (soft-gate
                // only; a declared fleet rejects off-list regardless).
                create = true;
                i += 1;
            }
            "--to" => {
                // Address the event to a teammate role (e.g. the
                // lead). Sugar for a `to=<role>` field: an
                // agent-addressed decision routes to that agent
                // instead of firing the human's urgent bar.
                let role = value_at(args, i + 1, "--to needs a role (e.g. --to lead)")?;
                fields.push(("to".to_string(), role.clone()));
                i += 2;
            }
            "--kind" => {
                let k = value_at(args, i + 1, "--kind needs fyi or decision_needed")?;
                kind = crate::bus::Kind::from_keyword(k)
                    .ok_or_else(|| format!("--kind: unknown {k:?} (use fyi or decision_needed)"))?;
                i += 2;
            }
            _ => {
                absorb_field_token(&mut fields, a).map_err(|e| format!("bus pub: {e}"))?;
                i += 1;
            }
        }
    }
    if fields.is_empty() {
        return Err("bus pub needs at least one field=value (e.g. msg=merged the PR)".to_string());
    }
    pairs.push(("kind", s(kind.as_str())));
    pairs.push(("fields", fields_to_value(fields)));
    if create {
        pairs.push(("create", Value::Bool(true)));
    }
    Ok(())
}

/// `bus feed [--since N | --since=N]`
fn bus_feed(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    // `--since N` resumes after cursor N; default 0 = from the start. Given at
    // most once: a second one used to send the `since` key twice.
    let mut since: Option<i64> = None;
    let mut i = 2;
    while i < args.len() {
        let n = if args[i] == "--since" {
            i += 2;
            args.get(i - 1)
                .and_then(|t| t.parse::<i64>().ok())
                .ok_or_else(|| "--since needs a number".to_string())?
        } else if let Some(rest) = args[i].strip_prefix("--since=") {
            i += 1;
            rest.parse::<i64>()
                .map_err(|_| "--since needs a number".to_string())?
        } else {
            return Err(format!("unexpected argument {:?} to bus feed", args[i]));
        };
        if since.replace(n).is_some() {
            return Err("--since may be given only once".to_string());
        }
    }
    if let Some(n) = since {
        pairs.push(("since", Value::Number(Number::Int(n.max(0)))));
    }
    Ok(())
}

/// `respawn <target> [--worktree W]`, or `respawn <target> --teammate <line>`
/// (the tmux shim's request for Claude Code 2.1.325's `respawn-pane`; see
/// `RespawnReq::teammate`).
fn respawn_req(args: &[String], pairs: &mut Pairs) -> Result<(), String> {
    pairs.push(("cmd", s("respawn")));
    let target = value_at(args, 1, "respawn needs a target (pane id or role)")?;
    pairs.push(("target", Value::String(target.clone())));
    // Read by position, not searched for: the command line is the caller's
    // text and may spell any flag.
    if args.get(2).map(String::as_str) == Some("--teammate") {
        let line = value_at(args, 3, "--teammate needs the teammate's command line")?;
        if args.len() > 4 {
            return Err(
                "--teammate takes one command line (quote it) and nothing after it".to_string(),
            );
        }
        pairs.push(("teammate", Value::String(line.clone())));
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--worktree") {
        let name = value_at(args, pos + 1, "--worktree needs a name")?;
        pairs.push(("worktree", Value::String(name.clone())));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
