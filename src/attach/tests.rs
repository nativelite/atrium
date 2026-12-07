//! The attach stream's frames and rules, and (unix) a real attach point.

use super::*;

#[cfg(unix)]
fn args(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_string).collect()
}

#[test]
fn every_frame_round_trips_and_a_clean_end_is_none() {
    let frames = [
        Frame::Hello(r#"{"ticket":"t","rows":40,"cols":120}"#.to_string()),
        Frame::Keys(vec![0x01, b'd', 0x00, 0xff]),
        Frame::Resize(40, 120),
        Frame::Detach,
        Frame::Output(b"\x1b[2J\x1b[Hhello".to_vec()),
        Frame::Bye("detached; the session runs on".to_string()),
    ];
    let mut wire = Vec::new();
    for f in &frames {
        wire.extend_from_slice(&f.encode());
    }
    let mut r = &wire[..];
    for f in &frames {
        assert_eq!(Frame::read(&mut r).unwrap().as_ref(), Some(f));
    }
    assert_eq!(Frame::read(&mut r).unwrap(), None, "a clean end");
}

#[test]
fn a_bad_frame_is_an_error_not_a_guess() {
    let read = |bytes: &[u8]| Frame::read(&mut &bytes[..]);
    assert!(read(b"K\x00\x00").is_err(), "a cut header");
    assert!(read(b"K\x00\x00\x00\x05ab").is_err(), "a cut payload");
    assert!(read(b"Z\x00\x00\x00\x00").is_err(), "an unknown tag");
    assert!(
        read(b"R\x00\x00\x00\x03abc").is_err(),
        "a resize is four bytes"
    );
    assert!(
        read(b"D\x00\x00\x00\x01x").is_err(),
        "a detach carries nothing"
    );
    assert!(read(b"H\x00\x00\x00\x01\xff").is_err(), "a hello is text");
    let mut huge = vec![b'O'];
    huge.extend_from_slice(&((MAX_FRAME as u32) + 1).to_be_bytes());
    assert!(
        read(&huge).is_err(),
        "over the limit, refused before it is read"
    );
}

#[test]
fn an_attached_size_is_held_to_the_headless_bounds() {
    assert_eq!(clamp_size((40, 120)), (40, 120));
    assert_eq!(clamp_size((0, 0)), (3, 10));
    assert_eq!(clamp_size((9000, 9000)), (500, 1000));
}

#[test]
fn a_refusal_says_who_and_how_long_ago() {
    assert_eq!(
        attached_by("operator:desk (pid 7)", 1_000, 1_000 + 42_000),
        "operator:desk (pid 7), attached 42s ago"
    );
    assert!(attached_by("x", 0, 725_000).ends_with("12m 5s ago"));
    assert!(attached_by("x", 0, 7_380_000).ends_with("2h 3m ago"));
}

#[test]
fn what_a_client_says_of_itself_is_bounded_plain_text() {
    assert_eq!(
        describe_client("operator:desk", Some(42), Some("/dev/pts/3")),
        "operator:desk (pid 42 on /dev/pts/3)"
    );
    assert_eq!(
        describe_client("operator:desk", None, None),
        "operator:desk"
    );
    let d = describe_client("operator:desk", Some(-1), Some("/dev/\x1b[31mpts 9"));
    assert_eq!(d, "operator:desk (on /dev/[31mpts9)");
    let long = "x".repeat(500);
    assert!(describe_client("o", Some(1), Some(&long)).len() < 100);
}

#[cfg(unix)]
#[test]
fn the_arguments_name_a_token_file_and_at_most_one_session() {
    use client::{parse_args, Target};
    let a = parse_args(&args("--operator-token-file /t --operator desk 4242")).unwrap();
    assert_eq!(a.token_file, "/t");
    assert_eq!(a.operator.as_deref(), Some("desk"));
    assert_eq!(a.target, Target::Pid(4242));
    let a = parse_args(&args("--operator-token-file=/t --socket=/run/a.sock")).unwrap();
    assert_eq!(a.target, Target::Socket("/run/a.sock".to_string()));
    assert_eq!(
        parse_args(&args("--operator-token-file /t"))
            .unwrap()
            .target,
        Target::Default
    );
    assert!(parse_args(&args("4242"))
        .unwrap_err()
        .contains("operator's"));
    assert!(parse_args(&args("--operator-token-file /t 1 2")).is_err());
    assert!(parse_args(&args("--operator-token-file /t --socket /s 1")).is_err());
    assert!(parse_args(&args("--operator-token-file /t --bogus")).is_err());
    assert!(parse_args(&args("--operator-token-file /t abc")).is_err());
    assert!(parse_args(&args("--operator-token-file")).is_err());
}

#[cfg(unix)]
#[test]
fn the_ticket_request_is_an_operators_attach() {
    let line = client::request_line("secret-token", 42, Some("/dev/pts/3"));
    let v = json::parse(&line).unwrap();
    assert_eq!(v.get("cmd").and_then(json::Value::as_str), Some("attach"));
    assert_eq!(
        v.get("operator_token").and_then(json::Value::as_str),
        Some("secret-token")
    );
    assert_eq!(v.get("pid").and_then(json::Value::as_i64), Some(42));
    assert!(v.get("token").is_none(), "never a pane's token too");
}

#[cfg(unix)]
mod live {
    use super::super::*;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    fn point(tag: &str) -> AttachPoint {
        let path = std::env::temp_dir().join(format!("atrium-attach-{tag}-{}", std::process::id()));
        AttachPoint::bind(&path.to_string_lossy(), (50, 200)).expect("bind")
    }

    fn hello(p: &AttachPoint, ticket: &str, rows: u16, cols: u16) -> UnixStream {
        let mut s = nlipc::connect_stream(&p.path()).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let text = format!(r#"{{"ticket":"{ticket}","rows":{rows},"cols":{cols}}}"#);
        send(&mut s, &Frame::Hello(text)).unwrap();
        s
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The whole life of one attach: refused without the ticket, attached
    /// with it (once), keys and size in, screen out, a second attach refused
    /// naming the first, and a detach that hands the home size back.
    #[test]
    fn a_ticket_attaches_one_terminal_that_types_resizes_sees_and_detaches() {
        let p = point("life");
        let mut keys = p.key_source().expect("the key source");
        let watch = p.size_watch();
        let mut screen = p.screen();

        // No ticket issued: refused.
        let mut s = hello(&p, "guess", 40, 120);
        assert!(
            matches!(Frame::read(&mut s).unwrap(), Some(Frame::Bye(w)) if w.contains("ticket"))
        );

        let issued = p.issue("operator:desk (pid 7)").unwrap();
        assert_eq!(issued.socket, p.path());
        // The wrong ticket is refused, and the right one still works after.
        let mut s = hello(&p, "nope", 40, 120);
        assert!(matches!(Frame::read(&mut s).unwrap(), Some(Frame::Bye(_))));
        let mut s = hello(&p, &issued.ticket, 40, 120);
        until("attached", || p.attached().is_some());
        assert!(p.take_fresh(), "a fresh attach asks for a full repaint");
        assert!(!p.take_fresh(), "once");
        until("the terminal's size", || watch.latest() == Some((40, 120)));

        // Keys in, exactly.
        send(&mut s, &Frame::Keys(b"\x01d-not-a-detach".to_vec())).unwrap();
        let mut got = Vec::new();
        until("the keys", || {
            got.extend(keys(Duration::from_millis(20)).unwrap());
            got == b"\x01d-not-a-detach"
        });
        // Size in.
        send(&mut s, &Frame::Resize(30, 90)).unwrap();
        until("the resize", || watch.latest() == Some((30, 90)));
        // Screen out.
        use std::io::Write;
        screen.write_all(b"frame one").unwrap();
        screen.flush().unwrap();
        assert_eq!(
            Frame::read(&mut s).unwrap(),
            Some(Frame::Output(b"frame one".to_vec()))
        );

        // A second attach is refused, saying who and when; so is reusing the ticket.
        let busy = p
            .issue("operator:other")
            .err()
            .expect("refused while attached");
        assert!(
            busy.contains("operator:desk (pid 7), attached") && busy.contains("Ctrl+A d"),
            "{busy}"
        );
        let mut again = hello(&p, &issued.ticket, 40, 120);
        assert!(matches!(
            Frame::read(&mut again).unwrap(),
            Some(Frame::Bye(_))
        ));

        // Detach: told why, the home size back, nobody attached.
        send(&mut s, &Frame::Detach).unwrap();
        let bye = loop {
            match Frame::read(&mut s).unwrap() {
                Some(Frame::Bye(w)) => break w,
                Some(_) => {}
                None => panic!("closed without a reason"),
            }
        };
        assert!(bye.contains("detached"), "{bye}");
        until("detached", || p.attached().is_none());
        assert_eq!(watch.latest(), Some((50, 200)), "the home size again");
        // Nobody attached: the screen goes nowhere, and keys never fail.
        screen.write_all(b"unseen").unwrap();
        screen.flush().unwrap();
        assert_eq!(keys(Duration::from_millis(10)).unwrap(), Vec::<u8>::new());
        // And the next attach works.
        let t = p.issue("operator:desk").unwrap().ticket;
        let _s = hello(&p, &t, 40, 120);
        until("attached again", || p.attached().is_some());
    }

    /// A terminal that just goes away (its socket closes) is detached; the
    /// session is told nothing it must act on.
    #[test]
    fn a_terminal_that_vanishes_is_detached() {
        let p = point("gone");
        let t = p.issue("operator:desk").unwrap().ticket;
        let s = hello(&p, &t, 40, 120);
        until("attached", || p.attached().is_some());
        drop(s);
        until("detached", || p.attached().is_none());
    }

    /// Run `f` on a thread; its result, or `None` if it is still running
    /// after `limit` (a hang fails the test instead of hanging it).
    fn within<T: Send + 'static>(
        limit: Duration,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(limit).ok()
    }

    /// A pane (the same user) can unlink the attach socket's path, or bind
    /// its own socket there; then the teardown's wake cannot reach the accept
    /// thread. The session's end must not wait on it.
    #[test]
    fn a_session_ends_promptly_though_a_pane_took_its_socket_path() {
        let p = point("unlinked");
        std::fs::remove_file(p.path()).unwrap();
        assert!(
            within(Duration::from_secs(3), move || drop(p)).is_some(),
            "the drop hung on an unlinked socket path"
        );

        let p = point("squatted");
        let path = p.path();
        std::fs::remove_file(&path).unwrap();
        let squatter = std::os::unix::net::UnixListener::bind(&path).unwrap();
        assert!(
            within(Duration::from_secs(3), move || drop(p)).is_some(),
            "the drop hung on a socket path another socket took"
        );
        drop(squatter);
        let _ = std::fs::remove_file(&path);
    }

    /// The hello's deadline is for the whole hello, not for each read: a
    /// client that sends one byte at a time, each well inside the deadline,
    /// is still cut off when the deadline is up (else eight such clients
    /// hold every pending slot and lock the operator out).
    #[test]
    fn a_hello_that_trickles_is_cut_off_at_its_deadline() {
        use std::io::{Read, Write};
        let path =
            std::env::temp_dir().join(format!("atrium-attach-trickle-{}", std::process::id()));
        let p = AttachPoint::bind_with(
            &path.to_string_lossy(),
            (50, 200),
            Duration::from_millis(500),
            WRITE_DEADLINE,
        )
        .expect("bind");
        let mut s = nlipc::connect_stream(&p.path()).unwrap();
        s.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        // A hello promising 64 bytes, then one byte every ~150 ms: no read
        // waits near 500 ms, and the whole would take ten seconds.
        s.write_all(b"H\x00\x00\x00\x40").unwrap();
        let start = Instant::now();
        let closed = loop {
            if start.elapsed() > Duration::from_secs(3) {
                break false;
            }
            if s.write_all(b"x").is_err() {
                break true;
            }
            let mut buf = [0u8; 64];
            match s.read(&mut buf) {
                Ok(0) => break true,
                Ok(_) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break true,
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let took = start.elapsed();
        assert!(closed, "a trickling hello held its slot for 3 s");
        assert!(took < Duration::from_secs(2), "cut off only after {took:?}");
    }

    /// The write deadline is for the whole frame, not for each write: a
    /// terminal that takes a little at a time, often enough that no single
    /// write waits out the deadline, is still let go when it is up.
    #[test]
    fn a_terminal_that_reads_a_little_at_a_time_is_let_go_at_the_deadline() {
        use std::io::Read;
        let (a, mut b) = UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 64 << 10];
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(5) {
                match b.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        });
        // 16 MiB at ~640 KiB/s is half a minute of steady progress.
        let sent = within(Duration::from_secs(3), move || {
            point::send_within(
                &a,
                &Frame::Output(vec![0; 16 << 20]),
                Duration::from_millis(500),
            )
        })
        .expect("still writing after 3 s: the deadline is per write, not per frame");
        assert!(sent.is_err(), "the whole frame went in 3 s?");
    }

    /// The socket is owner-only, and removed when the session lets it go.
    #[test]
    fn the_socket_file_is_the_sessions_and_goes_with_it() {
        let p = point("file");
        let path = p.path();
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        drop(p);
        assert!(!std::path::Path::new(&path).exists());
    }
}
