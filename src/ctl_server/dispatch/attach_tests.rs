//! W5: `attach` over the ctl channel. An operator's, named in its entry; a
//! pane's token is never handed a ticket; a session that is not attachable
//! says so; and the ticket never reaches the audit log.

use super::operator_tests::{err, ok, op, operators, s, Fx, BRIDGE};

const ATTACH: &str = r#""cmd":"attach","pid":4242,"tty":"/dev/pts/3""#;

#[test]
fn attach_is_an_operators_verb_named_in_its_entry() {
    let mut fx = Fx::new();
    // Not named: refused before anything else is asked.
    let v = fx.apply(&operators(&["bus pub"]), &op(BRIDGE, ATTACH));
    assert!(err(&v).contains("\"attach\""), "{v}");
    // A pane, with its own token: never.
    let (_, token) = fx.pane("lead", None);
    let v = fx.apply(
        &operators(&["attach"]),
        &format!(r#"{{"token":"{token}",{ATTACH}}}"#),
    );
    assert!(err(&v).contains("operator's verb"), "{v}");
    // No token at all: unauthenticated.
    let v = fx.apply(&operators(&["attach"]), &format!("{{{ATTACH}}}"));
    assert!(!ok(&v), "{v}");
}

/// Named, in a session that was not started `--attachable` (the tests'
/// session never is): refused with how to start one (on unix; elsewhere,
/// that attach is not there yet), and recorded under the operator's name
/// with what the client said of itself.
#[test]
fn a_session_that_is_not_attachable_says_how_to_start_one() {
    let mut fx = Fx::new();
    let v = fx.apply(&operators(&["attach"]), &op(BRIDGE, ATTACH));
    let why = if cfg!(unix) {
        "--attachable"
    } else {
        "attach is not available on this platform yet"
    };
    assert!(err(&v).contains(why), "{v}");
    let row = fx.last();
    assert_eq!(s(&row, "by"), "operator:bridge");
    assert_eq!(s(&row, "action"), "attach");
    assert!(
        s(&row, "detail").contains("pid 4242 on /dev/pts/3"),
        "{row}"
    );
}

/// A tty that would drive a terminal is refused, not logged.
#[test]
fn a_tty_with_control_characters_is_refused() {
    let mut fx = Fx::new();
    let v = fx.apply(
        &operators(&["attach"]),
        &op(BRIDGE, r#""cmd":"attach","pid":1,"tty":"/dev/\u001b[2Jx""#),
    );
    assert!(!ok(&v), "{v}");
    let log: String = fx.log().iter().map(|r| r.to_string()).collect();
    assert!(!log.contains('\u{1b}'), "{log}");
}

/// The ticket reply: socket and ticket on the wire, the ticket never in a
/// `{:?}` (a reply is logged in debugging) and never in the audit note.
#[test]
fn a_ticket_is_on_the_wire_and_nowhere_else() {
    let r = atrium::ctl::reply_attach("/run/a.sock.attach", "s3cret".repeat(8));
    assert!(!format!("{r:?}").contains("s3cret"));
    let line = r.to_json();
    assert!(line.contains(r#""socket":"/run/a.sock.attach""#) && line.contains("s3cret"));
    let (good, note) = super::audit_outcome(&r);
    assert!(good && !note.contains("s3cret"));
}
