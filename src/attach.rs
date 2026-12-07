//! `atrium attach`: a terminal on a headless session (W5).
//!
//! A session started with `fleet up --headless --attachable` runs on a host
//! that is nobody until somebody attaches, and then is that person's terminal:
//! its frames go to them, their keys come in, their window's size is the
//! layout's. Detaching (`Ctrl+A d`, or the terminal going away) leaves the
//! session running, headless again, at the size it was started with.
//!
//! The ctl channel answers one request with one reply and cannot stream, so
//! the screen and the keys go over a socket of their own beside it,
//! `<ctl socket>.attach`, bound by `nlipc::StreamListener` (the same `0600`
//! and same-uid peer check as the ctl socket). Who may attach is not decided
//! there: every pane runs as the same user and could connect. It is decided by
//! the ctl channel, where it is decided for everything else:
//!
//! 1. the client sends `{"cmd":"attach",…}` with an **operator token** whose
//!    entry names the `attach` verb. The session audits it under the
//!    operator's name, refuses it while somebody is attached (saying who and
//!    since when), and otherwise answers with the attach socket's path and a
//!    one-time **ticket**: 32 bytes of OS entropy, good for [`TICKET_TTL`];
//! 2. the client connects to the attach socket and its first frame presents
//!    the ticket. A connection without the live ticket is closed.
//!
//! **The limit is the same user, as for the ctl socket.** The ticket keeps a
//! pane from attaching by connecting, but a pane runs as the operator's uid
//! and can do anything that uid can to the socket's path: rename or unlink
//! the real socket and bind its own in its place, so that the client presents
//! its ticket (and its keys) to the pane, or shows the pane's frames. Nothing
//! on this channel tells the two apart; that would need an authenticated
//! channel, which neither socket has. A pane that does not do this is never
//! handed a ticket. What a squatter cannot do is hold the session's exit: the
//! teardown does not wait on the path.
//!
//! An attached terminal types as the person at it: everything a key can do in
//! an attached session it can do here, `Ctrl+A q` included (which asks first,
//! since the person may only mean to leave).
//!
//! Wire format, both ways: frames of `tag (1 byte) | length (u32, big
//! endian) | payload`, at most [`MAX_FRAME`] bytes of payload. See [`Frame`].

use std::io::{self, Read, Write};
use std::time::Duration;

/// The largest payload a frame may carry. A screen chunk is at most the
/// screen queue's limit (256 KiB); a key frame is one read of a terminal.
pub const MAX_FRAME: usize = 1 << 20;

/// How long a ticket stays good after the ctl channel hands it out.
pub const TICKET_TTL: Duration = Duration::from_secs(15);

/// How long a connection has to present its ticket: the whole hello, however
/// it is sent, not each read of it.
pub const HELLO_DEADLINE: Duration = Duration::from_secs(5);

/// How long one screen write may take in all, on a terminal that stopped
/// reading or reads a little at a time, before the terminal is let go (the
/// session detaches it and runs on).
pub const WRITE_DEADLINE: Duration = Duration::from_secs(10);

/// The sizes an attached terminal may set: the headless bounds (`--size`).
pub const ROWS: std::ops::RangeInclusive<u16> = 3..=500;
pub const COLS: std::ops::RangeInclusive<u16> = 10..=1000;

/// The suffix of the attach socket's path, after the ctl socket's.
pub const SUFFIX: &str = ".attach";

/// The attach socket beside the ctl socket `ctl`.
pub fn socket_for(ctl: &str) -> String {
    format!("{ctl}{SUFFIX}")
}

/// One frame of the attach stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// Client, first and once: `{"ticket":"…","rows":R,"cols":C}`.
    Hello(String),
    /// Client: bytes typed at the terminal, exactly as read.
    Keys(Vec<u8>),
    /// Client: the terminal's new size, `(rows, cols)`.
    Resize(u16, u16),
    /// Client: leave, and let the session run on.
    Detach,
    /// Session: bytes for the terminal, exactly as the screen wrote them.
    Output(Vec<u8>),
    /// Session, last: why the stream ends (one line of text).
    Bye(String),
}

const T_HELLO: u8 = b'H';
const T_KEYS: u8 = b'K';
const T_RESIZE: u8 = b'R';
const T_DETACH: u8 = b'D';
const T_OUTPUT: u8 = b'O';
const T_BYE: u8 = b'B';

impl Frame {
    /// The frame's bytes on the wire. Pure.
    pub fn encode(&self) -> Vec<u8> {
        let (tag, payload): (u8, &[u8]) = match self {
            Frame::Hello(s) => (T_HELLO, s.as_bytes()),
            Frame::Keys(b) => (T_KEYS, b),
            Frame::Output(b) => (T_OUTPUT, b),
            Frame::Bye(s) => (T_BYE, s.as_bytes()),
            Frame::Detach => (T_DETACH, &[]),
            Frame::Resize(r, c) => {
                let mut out = vec![T_RESIZE, 0, 0, 0, 4];
                out.extend_from_slice(&r.to_be_bytes());
                out.extend_from_slice(&c.to_be_bytes());
                return out;
            }
        };
        let mut out = Vec::with_capacity(5 + payload.len());
        out.push(tag);
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    /// Read one frame. `Ok(None)` is a clean end (the stream closed between
    /// frames); a stream that ends inside a frame, an unknown tag, an
    /// oversized length or a malformed payload is an error.
    pub fn read(r: &mut impl Read) -> io::Result<Option<Frame>> {
        let mut head = [0u8; 5];
        let mut got = 0;
        while got < head.len() {
            match r.read(&mut head[got..]) {
                Ok(0) if got == 0 => return Ok(None),
                Ok(0) => return Err(bad("the stream ended inside a frame header")),
                Ok(n) => got += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        if len > MAX_FRAME {
            return Err(bad("a frame over the size limit"));
        }
        let mut payload = vec![0u8; len];
        r.read_exact(&mut payload)?;
        let text = |p: Vec<u8>| String::from_utf8(p).map_err(|_| bad("a text frame not UTF-8"));
        Ok(Some(match head[0] {
            T_HELLO => Frame::Hello(text(payload)?),
            T_KEYS => Frame::Keys(payload),
            T_OUTPUT => Frame::Output(payload),
            T_BYE => Frame::Bye(text(payload)?),
            T_DETACH if payload.is_empty() => Frame::Detach,
            T_RESIZE if payload.len() == 4 => Frame::Resize(
                u16::from_be_bytes([payload[0], payload[1]]),
                u16::from_be_bytes([payload[2], payload[3]]),
            ),
            _ => return Err(bad("an unknown or malformed frame")),
        }))
    }
}

fn bad(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

/// A size an attached terminal reported, held inside the bounds the session
/// lays panes out in. Pure.
pub fn clamp_size((rows, cols): (u16, u16)) -> (u16, u16) {
    (
        rows.clamp(*ROWS.start(), *ROWS.end()),
        cols.clamp(*COLS.start(), *COLS.end()),
    )
}

/// `who` and how long ago `since_ms` was, for a refusal: "operator:desk
/// (pid 4242 on /dev/pts/3), attached 12m 5s ago". Pure.
pub fn attached_by(who: &str, since_ms: u64, now_ms: u64) -> String {
    let secs = now_ms.saturating_sub(since_ms) / 1000;
    let ago = match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m {}s", s / 60, s % 60),
        s => format!("{}h {}m", s / 3600, (s % 3600) / 60),
    };
    format!("{who}, attached {ago} ago")
}

/// What a client says about itself, for the audit log and a refusal: its pid
/// and its terminal, each bounded and stripped of anything but plain text
/// (they are the client's words). Pure.
pub fn describe_client(label: &str, pid: Option<i64>, tty: Option<&str>) -> String {
    let tty: String = tty
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_graphic())
        .take(64)
        .collect();
    match (pid.filter(|p| *p > 0), tty.is_empty()) {
        (Some(p), false) => format!("{label} (pid {p} on {tty})"),
        (Some(p), true) => format!("{label} (pid {p})"),
        (None, false) => format!("{label} (on {tty})"),
        (None, true) => label.to_string(),
    }
}

#[cfg(unix)]
mod point;
#[cfg(unix)]
pub use point::{install, session, ticket_for, uninstall, AttachPoint, Issued};

#[cfg(unix)]
mod client;
#[cfg(unix)]
pub use client::run as client_main;

/// Write `frame` whole.
pub fn send(w: &mut impl Write, frame: &Frame) -> io::Result<()> {
    w.write_all(&frame.encode())?;
    w.flush()
}

#[cfg(test)]
mod tests;
