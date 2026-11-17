//! `atrium attach`: the terminal's side.
//!
//! ```text
//! atrium attach --operator-token-file <file> [--operator <name>] [<pid> | --socket <ctl socket>]
//! ```
//!
//! Which session: `--socket` names its ctl socket; a `<pid>` names it by its
//! discovery file; otherwise `ATRIUM_CTL`, else the one running session the
//! discovery files name. The ctl request is an operator's (`attach` verb);
//! the reply's ticket opens the attach socket. Then: this terminal in raw
//! mode, its keys and size to the session, the session's frames to it, until
//! the session says goodbye (`Ctrl+A d`, the session ending, a terminal that
//! fell too far behind) or this side's stdin ends.

use super::{socket_for, Frame};
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// What `atrium attach` was asked to do.
#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub token_file: String,
    pub operator: Option<String>,
    pub target: Target,
}

/// Which session.
#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    /// `--socket <ctl socket>`.
    Socket(String),
    /// `<pid>`: its discovery file.
    Pid(u32),
    /// Neither: `ATRIUM_CTL`, else the one running session.
    Default,
}

pub const USAGE: &str = "\
usage: atrium attach --operator-token-file <file> [--operator <name>] [<pid> | --socket <ctl socket>]

  Open this terminal on a session started `fleet up <name> --headless --attachable`.
  The token file's entry must name the attach verb. Which session: --socket names its
  ctl socket, <pid> its discovery file; else ATRIUM_CTL, else the one running session.
  One terminal at a time: a second is refused, naming who is attached and since when.

  Ctrl+A d   detach: this terminal leaves, the session runs on at its --size
  Ctrl+A q   end the session for everyone (asks first: press it again within 3 s)";

/// Parse the arguments after `attach`. Pure.
pub fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut token_file = None;
    let mut operator = None;
    let mut socket = None;
    let mut pid = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a, None),
        };
        let value = |i: &mut usize| -> Result<String, String> {
            let v = match &inline {
                Some(v) => v.clone(),
                None => {
                    *i += 1;
                    args.get(*i)
                        .cloned()
                        .ok_or(format!("{flag} needs a value"))?
                }
            };
            if v.is_empty() {
                return Err(format!("{flag} needs a value"));
            }
            Ok(v)
        };
        let slot = match flag {
            "--operator-token-file" => &mut token_file,
            "--operator" => &mut operator,
            "--socket" => &mut socket,
            "-h" | "--help" => return Err(USAGE.to_string()),
            _ if flag.starts_with('-') => return Err(format!("unknown flag {flag}\n{USAGE}")),
            _ => {
                let p: u32 = a
                    .parse()
                    .map_err(|_| format!("{a:?} is not a session's pid\n{USAGE}"))?;
                if pid.replace(p).is_some() {
                    return Err("one session at a time".to_string());
                }
                i += 1;
                continue;
            }
        };
        let v = value(&mut i)?;
        if slot.replace(v).is_some() {
            return Err(format!("{flag} may be given only once"));
        }
        i += 1;
    }
    let token_file = token_file.ok_or(format!(
        "attaching is an operator's: name your token file\n{USAGE}"
    ))?;
    let target = match (socket, pid) {
        (Some(_), Some(_)) => return Err("a pid or --socket, not both".to_string()),
        (Some(s), None) => Target::Socket(s),
        (None, Some(p)) => Target::Pid(p),
        (None, None) => Target::Default,
    };
    Ok(Args {
        token_file,
        operator,
        target,
    })
}

/// The ctl address of the target session.
fn address(target: &Target) -> Result<String, String> {
    match target {
        Target::Socket(s) => Ok(s.clone()),
        Target::Pid(pid) => {
            let dir = crate::ipc::discovery_dir().ok_or("no per-user state directory")?;
            crate::ipc::discover_in(&dir, nlipc::endpoint_live)
                .into_iter()
                .find(|(p, _)| p == pid)
                .map(|(_, a)| a)
                .ok_or(format!("no running ctl session has pid {pid}"))
        }
        Target::Default => match std::env::var(crate::ctl::ENV_ADDRESS) {
            Ok(a) if !a.is_empty() => Ok(a),
            _ => crate::ipc::discover_one(),
        },
    }
}

/// This process's terminal, as the session's audit log will name it.
fn tty_name() -> Option<String> {
    std::fs::read_link("/proc/self/fd/0")
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|p| p.starts_with("/dev/"))
}

/// The ctl request for a ticket. Holds the operator token: never printed.
pub fn request_line(token: &str, pid: u32, tty: Option<&str>) -> String {
    use json::{Number, Value};
    let mut pairs = vec![
        (
            "operator_token".to_string(),
            Value::String(token.to_string()),
        ),
        ("cmd".to_string(), Value::String("attach".to_string())),
        (
            "pid".to_string(),
            Value::Number(Number::Int(i64::from(pid))),
        ),
    ];
    if let Some(t) = tty {
        pairs.push(("tty".to_string(), Value::String(t.to_string())));
    }
    Value::Object(pairs).to_string()
}

/// `atrium attach …`.
pub fn run(args: &[String]) -> ExitCode {
    if args.iter().any(|a| crate::help::wants(a)) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match attach(args) {
        Ok(reason) => {
            println!("[atrium: {reason}]");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("atrium attach: {e}");
            ExitCode::from(2)
        }
    }
}

fn attach(args: &[String]) -> Result<String, String> {
    let args = parse_args(args)?;
    let token = crate::operator::client_token(
        std::path::Path::new(&args.token_file),
        args.operator.as_deref(),
    )?;
    let address = address(&args.target)?;
    let line = request_line(&token, std::process::id(), tty_name().as_deref());
    let reply = crate::ipc::request(&address, &line)
        .map_err(|e| format!("the session at {address} did not answer: {e}"))?;
    let v = json::parse(&reply).map_err(|_| "the session's reply is not JSON".to_string())?;
    if v.get("ok").and_then(json::Value::as_bool) != Some(true) {
        let why = v
            .get("err")
            .and_then(json::Value::as_str)
            .unwrap_or("refused");
        return Err(why.to_string());
    }
    let socket = v
        .get("socket")
        .and_then(json::Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| socket_for(&address));
    let ticket = v
        .get("ticket")
        .and_then(json::Value::as_str)
        .ok_or("the session's reply has no ticket")?
        .to_string();
    let stream = nlipc::connect_stream(&socket)
        .map_err(|e| format!("cannot open the attach socket {socket}: {e}"))?;
    let mut term =
        rawterm::Terminal::raw().map_err(|e| format!("stdin/stdout must be a terminal: {e}"))?;
    let size = term.size().unwrap_or((24, 80));
    let reason = session(&stream, &mut term, &ticket, size);
    // What the session's screen left set, undone, and this terminal's title
    // back (the session pushed none here; this side pushed it below).
    let mut out = io::stdout();
    let _ = write!(
        out,
        "\x1b[0m\x1b[?1000l\x1b[?1002l\x1b[?1006l\x1b[?2004l\x1b[?25h\x1b[r{}\x1b[?1049l",
        crate::attention::TITLE_RESET
    );
    let _ = out.flush();
    drop(term);
    Ok(reason)
}

/// Run one attached terminal until the stream ends. The reason it ended.
fn session(
    stream: &std::os::unix::net::UnixStream,
    term: &mut rawterm::Terminal,
    ticket: &str,
    (rows, cols): (u16, u16),
) -> String {
    let mut out = io::stdout();
    let _ = write!(out, "{}", crate::attention::TITLE_PUSH);
    let _ = out.flush();
    let hello = json::Value::Object(vec![
        (
            "ticket".to_string(),
            json::Value::String(ticket.to_string()),
        ),
        ("rows".to_string(), int(rows)),
        ("cols".to_string(), int(cols)),
    ])
    .to_string();
    let mut w = stream;
    if let Err(e) = super::send(&mut w, &Frame::Hello(hello)) {
        return format!("the attach socket closed: {e}");
    }
    // The session's frames, on a thread: the screen to stdout, and the end.
    let (done_tx, done) = mpsc::channel::<String>();
    let reader = match stream.try_clone() {
        Ok(r) => r,
        Err(e) => return format!("cannot read the attach socket: {e}"),
    };
    std::thread::spawn(move || {
        let mut r = &reader;
        let mut out = io::stdout();
        let why = loop {
            match Frame::read(&mut r) {
                Ok(Some(Frame::Output(bytes))) => {
                    if out.write_all(&bytes).and_then(|()| out.flush()).is_err() {
                        break "this terminal stopped taking output".to_string();
                    }
                }
                Ok(Some(Frame::Bye(why))) => break why,
                Ok(Some(_)) => break "the session sent something unexpected".to_string(),
                Ok(None) | Err(_) => break "the session closed the connection".to_string(),
            }
        };
        let _ = done_tx.send(why);
    });
    // This side: keys and size to the session, until it says goodbye.
    let mut input = term.input();
    let mut size = (rows, cols);
    let mut checked = Instant::now();
    loop {
        if let Ok(why) = done.try_recv() {
            return why;
        }
        match input.read_bytes(Duration::from_millis(50)) {
            Ok(keys) if keys.is_empty() => {}
            Ok(keys) => {
                if super::send(&mut w, &Frame::Keys(keys)).is_err() {
                    return wait_reason(&done);
                }
            }
            Err(_) => {
                let _ = super::send(&mut w, &Frame::Detach);
                return "this terminal's input ended; detached".to_string();
            }
        }
        if checked.elapsed() >= Duration::from_millis(150) {
            checked = Instant::now();
            if let Ok(now) = rawterm::size() {
                if now != size {
                    size = now;
                    if super::send(&mut w, &Frame::Resize(now.0, now.1)).is_err() {
                        return wait_reason(&done);
                    }
                }
            }
        }
    }
}

/// The session's own reason, if it gives one in time.
fn wait_reason(done: &mpsc::Receiver<String>) -> String {
    done.recv_timeout(Duration::from_secs(2))
        .unwrap_or_else(|_| "the session closed the connection".to_string())
}

fn int(n: u16) -> json::Value {
    json::Value::Number(json::Number::Int(i64::from(n)))
}
