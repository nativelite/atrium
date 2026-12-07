//! W4: events relayed in from another session (`bus relay`), the resolution
//! cursor (`bus resolutions`), the feed's loss marker, and quiet empty pulls.

use super::operator_tests::{err, ok, op, operators, s, Fx, BRIDGE};
use json::Value;

fn relay(topic: &str, origin: &str, hop: u8, fields: &str) -> String {
    format!(
        r#""cmd":"bus","op":"relay","topic":"{topic}","kind":"fyi","origin":"{origin}","hop":{hop},"fields":{fields}"#
    )
}

fn event_of(v: &Value) -> &Value {
    v.get("event").expect("a published event")
}

fn int(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(-1)
}

/// A relayed event is stored with its origin and hop, sent as
/// `remote:<origin>`, wakes a subscribed agent with that sender named, and is
/// recorded under the operator's name with the origin in the detail.
#[test]
fn an_operator_relays_an_event_that_wakes_a_subscriber_as_remote() {
    let mut fx = Fx::new();
    let (dev, _) = fx.agent_pane("dev", None);
    fx.bus.subscribe("dev", &["handoff".to_string()]);
    let v = fx.apply(
        &operators(&["bus relay"]),
        &op(
            BRIDGE,
            &relay("handoff", "build-a/dev_1", 1, r#"{"msg":"merged"}"#),
        ),
    );
    assert!(ok(&v), "{v}");
    let e = event_of(&v);
    assert_eq!(s(e, "from"), "remote:build-a/dev_1");
    assert_eq!(s(e, "origin"), "build-a/dev_1");
    assert_eq!(int(e, "hop"), 1);
    let woke: Vec<String> = fx
        .pending
        .iter()
        .filter(|p| p.peek().0 == dev)
        .map(|p| p.peek().1.to_string())
        .collect();
    assert_eq!(woke.len(), 1, "the subscriber is woken");
    assert!(
        woke.iter()
            .any(|t| t.contains(r#"from teammate "remote:build-a/dev_1""#) && t.contains("merged")),
        "{woke:?}"
    );
    let row = fx.last();
    assert_eq!(s(&row, "by"), "operator:bridge");
    assert!(
        s(&row, "detail").contains("origin=build-a/dev_1 hop=1"),
        "{row}"
    );
}

/// `bus relay` is its own grant: `bus pub` does not imply it, and a pane can
/// never relay (it would pass its own publish off as remote).
#[test]
fn relaying_needs_its_own_verb_and_is_never_a_panes() {
    let mut fx = Fx::new();
    let body = relay("handoff", "build-a/dev_1", 1, r#"{"msg":"x"}"#);
    let v = fx.apply(&operators(&["bus pub"]), &op(BRIDGE, &body));
    assert!(err(&v).contains("bus relay"), "{v}");
    let (_, token) = fx.pane("lead", None);
    let v = fx.apply(
        &operators(&["bus relay"]),
        &format!(r#"{{"token":"{token}",{body}}}"#),
    );
    assert!(err(&v).contains("operator's verb"), "{v}");
    assert!(fx.bus.tail(usize::MAX).is_empty(), "nothing was published");
}

/// A malformed origin or hop is refused before anything is stored, and the
/// refused value is not copied into the log.
#[test]
fn a_relay_with_a_bad_origin_or_hop_is_refused() {
    let mut fx = Fx::new();
    let ops = operators(&["bus relay"]);
    for (origin, hop, why) in [
        ("no-slash", 1, "<session>/<pane label>"),
        ("Build-A/dev", 1, "session must be"),
        ("-a/dev", 1, "session must be"),
        ("a/b/c", 1, "may not contain /"),
        ("a/", 1, "is empty"),
        // JSON-escaped, so it gets past the parser (which refuses a raw one)
        // and reaches the vetting.
        (r"a/dev\u001b[31m", 1, "control or direction"),
        ("a/dev", 0, "hop must be"),
        ("a/dev", 9, "hop must be"),
    ] {
        let v = fx.apply(&ops, &op(BRIDGE, &relay("t", origin, hop, "{}")));
        assert!(err(&v).contains(why), "{origin:?} hop {hop}: {v}");
    }
    assert!(fx.bus.tail(usize::MAX).is_empty());
    let log = serde_free_log(&fx);
    assert!(!log.contains('\u{1b}'), "an escape never reaches the log");
}

fn serde_free_log(fx: &Fx) -> String {
    fx.log()
        .iter()
        .map(|r| r.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Each remote pane has its own rate budget: one chatty remote pane is capped
/// without silencing another relayed through the same bridge (within its
/// session's budget, below).
#[test]
fn relayed_events_are_rate_capped_per_remote_pane() {
    let mut fx = Fx::new();
    let ops = operators(&["bus relay"]);
    for _ in 0..atrium::bus::RATE_MAX {
        assert!(ok(
            &fx.apply(&ops, &op(BRIDGE, &relay("t", "a/p1", 1, "{}")))
        ));
    }
    let v = fx.apply(&ops, &op(BRIDGE, &relay("t", "a/p1", 1, "{}")));
    assert!(err(&v).contains("rate cap"), "{v}");
    assert!(ok(
        &fx.apply(&ops, &op(BRIDGE, &relay("t", "a/p2", 1, "{}")))
    ));
}

/// A peer that rotates its pane labels gets a fresh per-pane budget each time,
/// so the origin's session has one budget across all its labels; another
/// session relayed by the same bridge is not touched by it.
#[test]
fn relayed_events_are_rate_capped_per_remote_session() {
    let mut fx = Fx::new();
    let ops = operators(&["bus relay"]);
    for i in 0..atrium::bus::RELAY_SESSION_RATE_MAX {
        let v = fx.apply(&ops, &op(BRIDGE, &relay("t", &format!("a/p{i}"), 1, "{}")));
        assert!(ok(&v), "{v}");
    }
    let v = fx.apply(&ops, &op(BRIDGE, &relay("t", "a/fresh", 1, "{}")));
    assert!(err(&v).contains("rate cap"), "{v}");
    assert!(ok(
        &fx.apply(&ops, &op(BRIDGE, &relay("t", "b/p1", 1, "{}")))
    ));
}

/// A resolution records who answered and when, and `bus resolutions` is a
/// token-free cursor over them; an answer relayed in by the bridge is marked as
/// the bridge's, so the bridge can tell it from a local one.
#[test]
fn resolutions_are_a_cursor_with_who_answered() {
    let mut fx = Fx::new();
    let (_, lead_token) = fx.pane("lead", None);
    let ops = operators(&["bus pub", "bus resolve"]);
    let pub_decision = |fx: &mut Fx, q: &str| -> i64 {
        let v = fx.apply(
            &ops,
            &op(
                BRIDGE,
                &format!(
                    r#""cmd":"bus","op":"pub","topic":"ops","kind":"decision_needed","fields":{{"q":"{q}"}},"create":true"#
                ),
            ),
        );
        int(event_of(&v), "seq")
    };
    let d1 = pub_decision(&mut fx, "one");
    let d2 = pub_decision(&mut fx, "two");
    let v = fx.apply(
        &ops,
        &format!(r#"{{"token":"{lead_token}","cmd":"bus","op":"resolve","seq":{d1}}}"#),
    );
    assert!(ok(&v), "{v}");
    let v = fx.apply(
        &ops,
        &op(BRIDGE, &format!(r#""cmd":"bus","op":"resolve","seq":{d2}"#)),
    );
    assert!(ok(&v), "{v}");

    let read = |fx: &mut Fx, since: i64| {
        fx.apply(
            &ops,
            &format!(r#"{{"cmd":"bus","op":"resolutions","since":{since}}}"#),
        )
    };
    let v = read(&mut fx, 0);
    assert!(ok(&v), "{v}");
    let items = v
        .get("resolutions")
        .and_then(Value::as_array)
        .expect("items");
    let got: Vec<(i64, &str)> = items.iter().map(|i| (int(i, "seq"), s(i, "by"))).collect();
    assert_eq!(got, vec![(d1, "lead"), (d2, "operator:bridge")], "{v}");
    let cursor = int(&v, "cursor");
    assert!(cursor > 0);
    // Inclusive of the cursor's millisecond (a second answer can land in it
    // after a read): what was resolved then is read again, and the reader
    // drops the seqs it saw; past it, nothing.
    let len = |v: &Value| {
        v.get("resolutions")
            .and_then(Value::as_array)
            .map(<[Value]>::len)
    };
    let again = read(&mut fx, cursor);
    assert!(
        matches!(len(&again), Some(1..=2)),
        "the cursor's millisecond is read again: {again}"
    );
    assert_eq!(len(&read(&mut fx, cursor + 1)), Some(0));
}

/// A reader whose cursor fell behind the ring is told which seqs it lost; one
/// that kept up gets the reply shape it always had.
#[test]
fn a_feed_behind_the_ring_reports_what_it_lost() {
    let mut fx = Fx::new();
    let ops = operators(&[]);
    for i in 0..(atrium::bus::RING_CAP as u64 + 5) {
        fx.bus
            .publish(
                "t",
                atrium::bus::Kind::Fyi,
                None,
                &[("n".into(), i.to_string())],
                i,
            )
            .unwrap();
    }
    let v = fx.apply(&ops, r#"{"cmd":"bus","op":"feed","since":0}"#);
    let lost = v.get("lost").expect("a loss is reported");
    assert_eq!((int(lost, "from"), int(lost, "to")), (1, 5), "{lost}");
    let cursor = int(&v, "cursor");
    let v = fx.apply(
        &ops,
        &format!(r#"{{"cmd":"bus","op":"feed","since":{cursor}}}"#),
    );
    assert!(
        v.get("lost").is_none(),
        "a reader that kept up sees no loss: {v}"
    );
}

/// A bridge pulls the feed and the resolutions a few times a second: a pull
/// that found nothing leaves no row, one that found something does.
#[test]
fn empty_bus_pulls_leave_no_row_and_a_found_one_does() {
    let mut fx = Fx::new();
    let ops = operators(&[]);
    let before = fx.log().len();
    for line in [
        r#"{"cmd":"bus","op":"feed","since":0}"#,
        r#"{"cmd":"bus","op":"resolutions","since":0}"#,
    ] {
        assert!(ok(&fx.apply(&ops, line)));
    }
    assert_eq!(fx.log().len(), before, "empty pulls are not actions");
    fx.bus
        .publish(
            "t",
            atrium::bus::Kind::Fyi,
            None,
            &[("m".into(), "x".into())],
            1,
        )
        .unwrap();
    assert!(ok(&fx.apply(&ops, r#"{"cmd":"bus","op":"feed","since":0}"#)));
    assert_eq!(
        fx.log().len(),
        before + 1,
        "a pull that found an event is recorded"
    );
}
