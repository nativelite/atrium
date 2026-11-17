//! The session's side of `attach` (unix): the socket, the one terminal
//! attached to it, and what the run loop's host reads from it (a screen sink,
//! a key source, a size).
//!
//! Threads: one accepts; each connection gets one that reads its hello and
//! then its keys; the screen's own writer thread writes frames to whoever is
//! attached. None of them is the run loop, and the loop never waits on the
//! attached terminal: a screen write that blocks blocks the screen's thread
//! (which [`crate::screen::Screen`] already tolerates), and one that blocks
//! past [`WRITE_DEADLINE`] lets the terminal go.

use super::{attached_by, WRITE_DEADLINE};
use super::{clamp_size, Frame, HELLO_DEADLINE, MAX_FRAME, TICKET_TTL};
use crate::events::Doorbell;
use crate::screen::{Screen, SizeSetter, SizeWatch};
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// At most this many connections may be in their hello at once; more are
/// closed unread (a pane can connect as often as it likes).
const MAX_PENDING: usize = 8;

/// What the ctl channel hands an operator for one attach.
pub struct Issued {
    /// The attach socket's path.
    pub socket: String,
    /// The one-time ticket the first frame must present. A secret.
    pub ticket: String,
}

/// No `Debug`: it holds the ticket.
struct Ticket {
    secret: String,
    who: String,
    issued: Instant,
}

struct Client {
    id: u64,
    who: String,
    since_ms: u64,
    /// Frames are written whole under this lock (screen output, the mouse
    /// mode, the last `Bye`).
    writer: Arc<Mutex<UnixStream>>,
    /// The same socket, to shut down without waiting for the writer.
    handle: UnixStream,
}

#[derive(Default)]
struct State {
    client: Option<Client>,
    ticket: Option<Ticket>,
    /// A terminal attached and has not been repainted for yet.
    fresh: bool,
    /// Mouse reporting, as the session last set it.
    mouse: bool,
    /// The mouse mode's sequence, waiting for the next screen write.
    inject: Vec<u8>,
    next_id: u64,
    stopping: bool,
}

struct Shared {
    state: Mutex<State>,
    keys: Mutex<mpsc::Sender<Vec<u8>>>,
    size: SizeSetter,
    /// The size the session was started with: its size while detached.
    home: (u16, u16),
    bell: Mutex<Option<Doorbell>>,
    pending: AtomicUsize,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Shared {
    fn ring(&self) {
        if let Some(b) = lock(&self.bell).as_ref() {
            b.ring();
        }
    }

    /// Let the attached terminal go: `id`'s, or whoever's (`None`). With a
    /// reason it is told why first, if its socket will take the frame now.
    fn end(&self, id: Option<u64>, reason: Option<&str>) {
        let gone = {
            let mut st = lock(&self.state);
            match &st.client {
                // `map_or`, not `is_none_or`: the MSRV is 1.81.
                Some(c) if id.map_or(true, |want| want == c.id) => st.client.take(),
                _ => None,
            }
        };
        let Some(c) = gone else { return };
        if let Some(reason) = reason {
            // Not behind a write that is blocked on a terminal that stopped
            // reading: the shutdown below ends that write.
            if let Ok(mut w) = c.writer.try_lock() {
                let _ = super::send(&mut *w, &Frame::Bye(reason.to_string()));
            }
        }
        let _ = c.handle.shutdown(std::net::Shutdown::Both);
        self.size.set(self.home);
        self.ring();
    }
}

/// This session's attach point, once `fleet up --attachable` has bound it.
/// Not a `OnceLock`: a static is never dropped, and the point's drop is what
/// says goodbye to the terminal and unlinks the socket ([`uninstall`]).
static SESSION: Mutex<Option<Arc<AttachPoint>>> = Mutex::new(None);

/// Make `point` this session's.
pub fn install(point: AttachPoint) -> Arc<AttachPoint> {
    let point = Arc::new(point);
    *lock(&SESSION) = Some(point.clone());
    point
}

/// This session's attach point, if it is attachable.
pub fn session() -> Option<Arc<AttachPoint>> {
    lock(&SESSION).clone()
}

/// The session is ending: the point goes when its last holder lets it go
/// (the host, after the teardown's last frame).
pub fn uninstall() {
    lock(&SESSION).take();
}

/// The `attach` request of operator `label`: a ticket, or why not (the
/// session is not attachable, or somebody is attached).
pub fn ticket_for(
    point: Option<&AttachPoint>,
    label: &str,
    req: &crate::ctl::AttachReq,
) -> crate::ctl::Reply {
    let Some(point) = point else {
        return crate::ctl::reply_err(
            "this session is not attachable: start it with fleet up --headless --attachable",
        );
    };
    let who = super::describe_client(label, req.pid, req.tty.as_deref());
    match point.issue(&who) {
        Ok(issued) => crate::ctl::reply_attach(&issued.socket, issued.ticket),
        Err(why) => crate::ctl::reply_err(&why),
    }
}

/// The attach socket of one session, and the terminal attached to it.
pub struct AttachPoint {
    shared: Arc<Shared>,
    listener: Arc<nlipc::StreamListener>,
    keys: Mutex<Option<mpsc::Receiver<Vec<u8>>>>,
    watch: Mutex<Option<SizeWatch>>,
    accept: Option<std::thread::JoinHandle<()>>,
}

impl AttachPoint {
    /// Bind the attach socket at `path` for a session laid out at `home`
    /// while nobody is attached, and start accepting.
    pub fn bind(path: &str, home: (u16, u16)) -> io::Result<AttachPoint> {
        let listener = Arc::new(nlipc::StreamListener::bind(path)?);
        let (keys_tx, keys_rx) = mpsc::channel();
        let (watch, size) = SizeWatch::settable(home);
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            keys: Mutex::new(keys_tx),
            size,
            home,
            bell: Mutex::new(None),
            pending: AtomicUsize::new(0),
        });
        let accept = {
            let (shared, listener) = (shared.clone(), listener.clone());
            std::thread::Builder::new()
                .name("atrium-attach".to_string())
                .spawn(move || accept_loop(&shared, &listener))?
        };
        Ok(AttachPoint {
            shared,
            listener,
            keys: Mutex::new(Some(keys_rx)),
            watch: Mutex::new(Some(watch)),
            accept: Some(accept),
        })
    }

    /// The socket's path.
    pub fn path(&self) -> String {
        self.listener.path().to_string_lossy().into_owned()
    }

    /// Ring `bell` when a terminal attaches, types, resizes or leaves.
    pub fn set_bell(&self, bell: Doorbell) {
        *lock(&self.shared.bell) = Some(bell);
    }

    /// A ticket for `who` (the operator and what its client said of itself),
    /// replacing any unused one; or why not: somebody is attached, and the
    /// reason says who and since when.
    pub fn issue(&self, who: &str) -> Result<Issued, String> {
        let mut st = lock(&self.shared.state);
        if let Some(c) = &st.client {
            return Err(format!(
                "this session is already attached: {}. Detach there with Ctrl+A d",
                attached_by(&c.who, c.since_ms, now_ms())
            ));
        }
        let secret = crate::uid::token()
            .ok_or("could not draw a ticket from the operating system's random source")?;
        st.ticket = Some(Ticket {
            secret: secret.clone(),
            who: who.to_string(),
            issued: Instant::now(),
        });
        Ok(Issued {
            socket: self.path(),
            ticket: secret,
        })
    }

    /// Who is attached and since when (ms since the epoch), if anyone.
    pub fn attached(&self) -> Option<(String, u64)> {
        lock(&self.shared.state)
            .client
            .as_ref()
            .map(|c| (c.who.clone(), c.since_ms))
    }

    /// True once per attach: a terminal attached and the whole view must be
    /// drawn for it.
    pub fn take_fresh(&self) -> bool {
        std::mem::take(&mut lock(&self.shared.state).fresh)
    }

    /// Let the attached terminal go, telling it `reason`. The session runs on.
    pub fn detach(&self, reason: &str) {
        self.shared.end(None, Some(reason));
    }

    /// The screen frames go to: whoever is attached, else nowhere.
    pub fn screen(&self) -> Screen {
        Screen::new(
            Sink {
                shared: self.shared.clone(),
            },
            crate::screen::DEFAULT_LIMIT,
        )
    }

    /// The size the layout follows: the attached terminal's, else the home
    /// size. Once; a second call gets the home size, fixed.
    pub fn size_watch(&self) -> SizeWatch {
        lock(&self.watch)
            .take()
            .unwrap_or_else(|| SizeWatch::fixed(self.shared.home))
    }

    /// The keys typed at the attached terminal, as a timed read for
    /// [`crate::events::KeyReader::start_with`]: nothing (never an error)
    /// while nobody is attached, since a session nobody is attached to cannot
    /// lose its terminal. Once; `None` after.
    pub fn key_source(
        &self,
    ) -> Option<impl FnMut(Duration) -> io::Result<Vec<u8>> + Send + 'static> {
        let rx = lock(&self.keys).take()?;
        Some(move |wait: Duration| {
            let mut out = match rx.recv_timeout(wait) {
                Ok(bytes) => bytes,
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(Vec::new()),
                // The point is gone (the session is ending): idle out the wait.
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(wait);
                    return Ok(Vec::new());
                }
            };
            for more in rx.try_iter() {
                out.extend_from_slice(&more);
            }
            Ok(out)
        })
    }

    /// Mouse reporting on or off, for the attached terminal and any later one.
    pub fn set_mouse(&self, on: bool) {
        let mut st = lock(&self.shared.state);
        st.mouse = on;
        st.inject = mouse_seq(on).to_vec();
    }
}

impl Drop for AttachPoint {
    fn drop(&mut self) {
        lock(&self.shared.state).stopping = true;
        self.shared.end(None, Some("the session ended"));
        self.listener.wake();
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
    }
}

fn mouse_seq(on: bool) -> &'static [u8] {
    if on {
        b"\x1b[?1000h\x1b[?1002h\x1b[?1006h"
    } else {
        b"\x1b[?1000l\x1b[?1002l\x1b[?1006l"
    }
}

fn accept_loop(shared: &Arc<Shared>, listener: &nlipc::StreamListener) {
    loop {
        let conn = listener.accept();
        if lock(&shared.state).stopping {
            return;
        }
        match conn {
            Ok(stream) => {
                if shared.pending.fetch_add(1, Ordering::SeqCst) >= MAX_PENDING {
                    shared.pending.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let for_thread = shared.clone();
                let spawned = std::thread::Builder::new()
                    .name("atrium-attached".to_string())
                    .spawn(move || serve(&for_thread, stream));
                if spawned.is_err() {
                    // The connection went with the closure; give its slot back.
                    shared.pending.fetch_sub(1, Ordering::SeqCst);
                }
            }
            // The listening socket's own error: back off rather than spin.
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// One connection: its hello, then (attached) its keys until it leaves.
fn serve(shared: &Arc<Shared>, stream: UnixStream) {
    let attached = hello(shared, &stream);
    shared.pending.fetch_sub(1, Ordering::SeqCst);
    let Some(id) = attached else { return };
    let _ = stream.set_read_timeout(None);
    let mut reader = &stream;
    loop {
        match Frame::read(&mut reader) {
            Ok(Some(Frame::Keys(bytes))) => {
                if !bytes.is_empty() && lock(&shared.keys).send(bytes).is_ok() {
                    shared.ring();
                }
            }
            Ok(Some(Frame::Resize(r, c))) => {
                shared.size.set(clamp_size((r, c)));
                shared.ring();
            }
            Ok(Some(Frame::Detach)) => {
                shared.end(Some(id), Some("detached; the session runs on"));
                return;
            }
            // Anything else from a client is a protocol error; a closed or
            // failed stream is the terminal going away. Either way it leaves.
            Ok(Some(_)) => {
                shared.end(Some(id), Some("protocol error"));
                return;
            }
            Ok(None) | Err(_) => {
                shared.end(Some(id), None);
                return;
            }
        }
    }
}

/// Read the hello and, if it presents the live ticket while nobody is
/// attached, attach the connection. The connection's id when it attached.
fn hello(shared: &Arc<Shared>, stream: &UnixStream) -> Option<u64> {
    let _ = stream.set_read_timeout(Some(HELLO_DEADLINE));
    let mut reader = stream;
    let refuse = |why: &str| {
        let mut w = stream;
        let _ = w.set_write_timeout(Some(Duration::from_secs(2)));
        let _ = super::send(&mut w, &Frame::Bye(why.to_string()));
    };
    let Ok(Some(Frame::Hello(text))) = Frame::read(&mut reader) else {
        return None;
    };
    let v = json::parse(&text).ok()?;
    let presented = v.get("ticket").and_then(json::Value::as_str).unwrap_or("");
    let size = (
        v.get("rows").and_then(json::Value::as_i64).unwrap_or(0),
        v.get("cols").and_then(json::Value::as_i64).unwrap_or(0),
    );
    let size = clamp_size((
        u16::try_from(size.0).unwrap_or(u16::MAX),
        u16::try_from(size.1).unwrap_or(u16::MAX),
    ));
    let writer = stream.try_clone().ok()?;
    let handle = stream.try_clone().ok()?;
    let _ = writer.set_write_timeout(Some(WRITE_DEADLINE));
    let (id, mouse) = {
        let mut st = lock(&shared.state);
        let good = st.ticket.as_ref().is_some_and(|t| {
            t.issued.elapsed() <= TICKET_TTL
                && crate::operator::ct_eq(presented.as_bytes(), t.secret.as_bytes())
        });
        if !good {
            drop(st);
            refuse("refused: no live ticket (ask again with atrium attach)");
            return None;
        }
        // Used once, whatever happens next.
        let ticket = st.ticket.take()?;
        if let Some(c) = &st.client {
            let why = format!(
                "refused: this session is already attached: {}",
                attached_by(&c.who, c.since_ms, now_ms())
            );
            drop(st);
            refuse(&why);
            return None;
        }
        st.next_id += 1;
        let id = st.next_id;
        st.client = Some(Client {
            id,
            who: ticket.who,
            since_ms: now_ms(),
            writer: Arc::new(Mutex::new(writer)),
            handle,
        });
        st.fresh = true;
        // Whatever mode change was waiting is in the attach-time state below.
        st.inject.clear();
        (id, st.mouse)
    };
    shared.size.set(size);
    if mouse {
        let w = lock(&shared.state)
            .client
            .as_ref()
            .map(|c| c.writer.clone());
        if let Some(w) = w {
            let _ = super::send(&mut *lock(&w), &Frame::Output(mouse_seq(true).to_vec()));
        }
    }
    shared.ring();
    Some(id)
}

/// The screen's sink: frames for the attached terminal, or nothing.
struct Sink {
    shared: Arc<Shared>,
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let target = {
            let mut st = lock(&self.shared.state);
            let inject = std::mem::take(&mut st.inject);
            st.client.as_ref().map(|c| (c.id, c.writer.clone(), inject))
        };
        if let Some((id, writer, mut chunk)) = target {
            chunk.extend_from_slice(bytes);
            let mut w = lock(&writer);
            for piece in chunk.chunks(MAX_FRAME) {
                if super::send(&mut *w, &Frame::Output(piece.to_vec())).is_err() {
                    drop(w);
                    // A terminal that will not take its screen is let go.
                    self.shared.end(Some(id), None);
                    break;
                }
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
