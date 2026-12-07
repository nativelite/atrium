//! The bridge's pure core: what goes out for a reply, what comes in for a line.

use super::*;

fn cfg(session: &str) -> Config {
    Config {
        session: session.to_string(),
        topics: Some(["handoff".to_string()].into_iter().collect()),
        operator: "bridge".to_string(),
        max_hops: 2,
        poll: Duration::from_millis(250),
        state: None,
        from_now: true,
    }
}

fn parse(s: &str) -> Value {
    json::parse(s).expect("test JSON")
}

#[test]
fn a_local_event_on_a_chosen_topic_goes_out_with_its_origin() {
    let c = cfg("build-a");
    let mut st = State::default();
    let reply = parse(
        r#"{"ok":true,"feed":[
          {"seq":3,"topic":"handoff","kind":"fyi","from":"dev_1","ts":9,"resolved":false,"fields":{"msg":"merged"}},
          {"seq":4,"topic":"chatter","kind":"fyi","from":"dev_1","ts":9,"resolved":false,"fields":{}},
          {"seq":5,"topic":"handoff","kind":"fyi","from":"remote:build-b/x","ts":9,"resolved":false,"fields":{},"origin":"build-b/x","hop":1}
        ],"cursor":5}"#,
    );
    let out = outbound_feed(&c, &mut st, &reply);
    assert_eq!(
        out.len(),
        1,
        "only the local event on a chosen topic: {out:?}"
    );
    assert_eq!(text(&out[0], "origin"), Some("build-a/dev_1"));
    assert_eq!(uint(&out[0], "hop"), Some(0));
    assert_eq!(uint(&out[0], "seq"), Some(3));
    assert_eq!(st.feed_cursor, 5, "the cursor passes skipped events too");
}

#[test]
fn a_reported_loss_becomes_a_gap_line() {
    let c = cfg("build-a");
    let mut st = State::default();
    let out = outbound_feed(
        &c,
        &mut st,
        &parse(r#"{"ok":true,"feed":[],"cursor":0,"lost":{"from":1,"to":40}}"#),
    );
    assert_eq!(text(&out[0], "type"), Some("gap"));
    assert_eq!(
        (uint(&out[0], "from"), uint(&out[0], "to")),
        (Some(1), Some(40))
    );
}

#[test]
fn an_atrium_event_and_a_slash_in_a_label_still_make_a_valid_origin() {
    assert_eq!(origin_label(None), "atrium");
    assert_eq!(origin_label(Some("a/b")), "a_b");
    let label = origin_label(Some(&"x".repeat(100)));
    assert_eq!(label.chars().count(), 64);
    assert!(crate::operator::relay_origin(&format!("s/{}", origin_label(Some("pane 3")))).is_ok());
}

#[test]
fn an_inbound_event_becomes_a_relay_one_hop_further() {
    let c = cfg("build-b");
    let st = State::default();
    let line = r#"{"v":1,"type":"event","origin":"build-a/dev_1","hop":0,"seq":3,"topic":"handoff","kind":"decision_needed","ts":9,"fields":{"q":"ship?"}}"#;
    match inbound(&c, &st, "tok", line) {
        Inbound::Relay {
            request,
            session,
            seq,
        } => {
            assert_eq!((session.as_str(), seq), ("build-a", 3));
            assert_eq!(text(&request, "op"), Some("relay"));
            assert_eq!(text(&request, "operator_token"), Some("tok"));
            assert_eq!(text(&request, "kind"), Some("decision_needed"));
            assert_eq!(uint(&request, "hop"), Some(1));
        }
        other => panic!("expected a relay, got {other:?}"),
    }
}

#[test]
fn loops_replays_and_long_paths_are_dropped() {
    let c = cfg("build-b");
    let mut st = State::default();
    let ev = |origin: &str, hop: u8, seq: u64| {
        format!(
            r#"{{"v":1,"type":"event","origin":"{origin}","hop":{hop},"seq":{seq},"topic":"handoff","fields":{{}}}}"#
        )
    };
    assert!(
        matches!(inbound(&c, &st, "t", &ev("build-b/me", 0, 1)), Inbound::Drop(w) if w.contains("own"))
    );
    assert!(
        matches!(inbound(&c, &st, "t", &ev("build-a/x", 2, 1)), Inbound::Drop(w) if w.contains("crossed"))
    );
    st.remember("build-a", 7, 100);
    assert!(
        matches!(inbound(&c, &st, "t", &ev("build-a/x", 0, 7)), Inbound::Drop(w) if w.contains("already"))
    );
    assert!(matches!(
        inbound(&c, &st, "t", &ev("build-a/x", 0, 8)),
        Inbound::Relay { .. }
    ));
}

#[test]
fn malformed_lines_are_dropped_with_a_reason() {
    let c = cfg("b");
    let st = State::default();
    for (line, why) in [
        ("not json", "not JSON"),
        (r#"{"v":2,"type":"event"}"#, "wire version"),
        (r#"{"v":1,"type":"teleport"}"#, "unknown line type"),
        (
            r#"{"v":1,"type":"event","origin":"a/x","seq":1}"#,
            "needs origin, seq and topic",
        ),
        (
            r#"{"v":1,"type":"event","origin":"nosession","seq":1,"topic":"t"}"#,
            "<session>/<pane label>",
        ),
    ] {
        match inbound(&c, &st, "t", line) {
            Inbound::Drop(w) => assert!(w.contains(why), "{line}: {w}"),
            other => panic!("{line}: expected a drop, got {other:?}"),
        }
    }
    assert!(matches!(
        inbound(&c, &st, "t", &"x".repeat(MAX_LINE + 1)),
        Inbound::Drop(_)
    ));
}

/// A feed reply holding one local event per `(seq, topic, kind)`.
fn feed_of(events: &[(u64, &str, &str)]) -> Value {
    let rows: Vec<String> = events
        .iter()
        .map(|(seq, topic, kind)| {
            format!(
                r#"{{"seq":{seq},"topic":"{topic}","kind":"{kind}","from":"lead","ts":1,"resolved":false,"fields":{{}}}}"#
            )
        })
        .collect();
    parse(&format!(r#"{{"ok":true,"feed":[{}]}}"#, rows.join(",")))
}

/// A decision round trip: B relayed A's decision #3 in as local #100; a person
/// answers #100 in B; B's bridge sends the answer to A, where it resolves #3.
/// The bridge's own answer (the one it relayed in) is never sent back.
#[test]
fn an_answer_goes_back_to_the_decisions_origin_and_never_echoes() {
    let b = cfg("build-b");
    let mut st_b = State::default();
    st_b.remember("build-a", 3, 100);
    st_b.remember("build-a", 4, 101);
    // B's bridge answered #101 itself (a resolve relayed in from A).
    assert!(st_b.note_resolve_reply(101, &parse(r#"{"ok":true,"seq":101,"resolved":true}"#)));
    // #7 is B's own decision, which B's bridge sent out.
    outbound_feed(
        &b,
        &mut st_b,
        &feed_of(&[(7, "handoff", "decision_needed")]),
    );
    let res = parse(
        r#"{"ok":true,"resolutions":[
          {"seq":100,"resolved_at":50,"by":"human","origin":"build-a/dev_1"},
          {"seq":101,"resolved_at":60,"by":"operator:bridge","origin":"build-a/dev_1"},
          {"seq":7,"resolved_at":70,"by":"lead"}
        ],"cursor":70}"#,
    );
    let out = outbound_resolutions(&b, &mut st_b, &res);
    let got: Vec<(Option<&str>, Option<u64>)> = out
        .iter()
        .map(|l| (text(l, "origin"), uint(l, "seq")))
        .collect();
    assert_eq!(
        got,
        vec![(Some("build-a"), Some(3)), (Some("build-b"), Some(7))],
        "{out:?}"
    );
    assert_eq!(st_b.resolved_cursor, 70);

    // In A: the answer to its own #3 (which A's bridge sent out) resolves #3.
    let a = cfg("build-a");
    let mut st_a = State::default();
    outbound_feed(
        &a,
        &mut st_a,
        &feed_of(&[(3, "handoff", "decision_needed")]),
    );
    match inbound(
        &a,
        &st_a,
        "t",
        r#"{"v":1,"type":"resolve","origin":"build-a","seq":3}"#,
    ) {
        Inbound::Resolve { request, local } => {
            assert_eq!(uint(&request, "seq"), Some(3));
            assert_eq!(local, 3);
        }
        other => panic!("{other:?}"),
    }
    // In B: an answer to A's #3 resolves B's copy, #100.
    match inbound(
        &b,
        &st_b,
        "t",
        r#"{"v":1,"type":"resolve","origin":"build-a","seq":3}"#,
    ) {
        Inbound::Resolve { request, local } => {
            assert_eq!(uint(&request, "seq"), Some(100));
            assert_eq!(local, 100);
        }
        other => panic!("{other:?}"),
    }
    // An answer to a decision this session never received is not guessed.
    assert!(matches!(
        inbound(
            &b,
            &st_b,
            "t",
            r#"{"v":1,"type":"resolve","origin":"build-c","seq":3}"#
        ),
        Inbound::Drop(_)
    ));
}

#[test]
fn state_round_trips_through_its_json() {
    let mut st = State {
        feed_cursor: 42,
        resolved_cursor: 9_000,
        ..State::default()
    };
    st.remember("build-a", 3, 100);
    st.remember("build-c", 1, 101);
    st.note_sent(7, "handoff");
    st.note_resolve_reply(100, &parse(r#"{"ok":true,"resolved":true}"#));
    st.resolved_seen.insert(55);
    let back = State::from_value(&json::parse(&st.to_value().to_string()).unwrap());
    assert_eq!(back.feed_cursor, 42);
    assert_eq!(back.resolved_cursor, 9_000);
    assert_eq!(back.by_origin.get(&("build-a".to_string(), 3)), Some(&100));
    assert!(back.already_seen("build-c", 1));
    assert_eq!(back.sent.get(&7).map(String::as_str), Some("handoff"));
    assert!(back.own_resolved.contains(&100));
    assert!(back.resolved_seen.contains(&55));
    assert_eq!(back, st);
    assert_eq!(
        State::from_value(&json::parse("{}").unwrap()),
        State::default()
    );
}

#[test]
fn the_command_line_is_checked() {
    let a = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    let (c, f, named) = parse_args(&a(
        "--session build-a --operator-token-file /x --topics a,B --max-hops 3",
    ))
    .unwrap();
    assert_eq!(c.session, "build-a");
    assert_eq!(f, PathBuf::from("/x"));
    assert_eq!(
        c.topics,
        Some(["a".to_string(), "b".to_string()].into_iter().collect())
    );
    assert_eq!(c.max_hops, 3);
    assert!(
        !named,
        "no --operator: the token file is read as atrium ctl reads it"
    );
    let (c, _, named) =
        parse_args(&a("--session s --operator-token-file /x --operator relay")).unwrap();
    assert!(named);
    assert_eq!(c.operator, "relay");
    assert_eq!(
        parse_args(&a("--session s --operator-token-file /x --topics *"))
            .unwrap()
            .0
            .topics,
        None
    );
    assert!(parse_args(&a("--operator-token-file /x"))
        .unwrap_err()
        .contains("--session"));
    assert!(parse_args(&a("--session Bad_Name --operator-token-file /x")).is_err());
    assert!(parse_args(&a("--session s --operator-token-file /x --max-hops 9")).is_err());
    assert!(parse_args(&a("--session s --operator-token-file /x --poll-ms 1")).is_err());
    assert!(parse_args(&a("--session s --operator-token-file /x --bogus 1")).is_err());
    assert!(
        parse_args(&a("--session s --operator-token-file /x"))
            .unwrap()
            .0
            .from_now
    );
    assert!(
        !parse_args(&a("--session s --operator-token-file /x --start beginning"))
            .unwrap()
            .0
            .from_now
    );
    assert!(parse_args(&a("--session s --operator-token-file /x --start later")).is_err());
}

/// Without `--operator` the bridge reads a single-token file as `atrium ctl`
/// does, and in a file of several takes the entry named `bridge`.
#[cfg(unix)]
#[test]
fn the_token_is_the_files_only_one_or_the_entry_named_bridge() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("atrium-bridge-token-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, text: &str| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        p
    };
    let tok = |seed: u8| -> String {
        (0..32u8)
            .map(|i| format!("{:02x}", i.wrapping_mul(37).wrapping_add(seed)))
            .collect()
    };
    let (t1, t2) = (tok(11), tok(23));
    let single = write("single", &format!("{t1}\n"));
    assert_eq!(bridge_token(&single, "bridge", false).unwrap(), t1);
    assert!(
        bridge_token(&single, "bridge", true).is_err(),
        "a named lookup needs entries"
    );
    let many = write(
        "many",
        &format!(
            r#"{{"operators":[{{"name":"desk","token":"{t1}","verbs":["audit"]}},
               {{"name":"bridge","token":"{t2}","verbs":["bus relay"]}}]}}"#
        ),
    );
    assert_eq!(bridge_token(&many, "bridge", false).unwrap(), t2);
    assert_eq!(bridge_token(&many, "desk", true).unwrap(), t1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// H1: a line is read into at most `max` bytes; the rest of an oversized one is
/// skipped up to its newline and the line reported, and the next line is read
/// as if nothing happened.
#[test]
fn an_oversized_stdin_line_is_dropped_without_being_held() {
    use std::io::{BufReader, Cursor};
    let max = 16;
    let input = format!("a\n{}\nb\r\n\n{}\nc", "x".repeat(1000), "y".repeat(max));
    let mut r = BufReader::with_capacity(7, Cursor::new(input.into_bytes()));
    let mut buf = Vec::new();
    let mut got = Vec::new();
    loop {
        let line = read_line_bounded(&mut r, &mut buf, max).unwrap();
        assert!(buf.len() <= max, "never more than max bytes held");
        if line == Line::Eof {
            break;
        }
        got.push(line);
    }
    assert_eq!(
        got,
        vec![
            Line::Text("a".into()),
            Line::TooLong(1000),
            Line::Text("b".into()),
            Line::Text(String::new()),
            Line::Text("y".repeat(max)),
            Line::Text("c".into()),
        ]
    );
    let mut r = BufReader::new(Cursor::new(vec![b'o', b'k', 0xff, b'\n']));
    assert_eq!(
        read_line_bounded(&mut r, &mut buf, max).unwrap(),
        Line::NotUtf8
    );
}

/// H2: a resolve for this session's own seq is taken only for a decision this
/// bridge sent out, on a topic it still sends; anything else is dropped.
#[test]
fn a_resolve_for_this_session_needs_a_decision_this_bridge_sent() {
    let a = cfg("build-a");
    let mut st = State::default();
    outbound_feed(
        &a,
        &mut st,
        &feed_of(&[
            (3, "handoff", "decision_needed"),
            (4, "handoff", "fyi"),
            (5, "chatter", "decision_needed"),
        ]),
    );
    let resolve =
        |seq: u64| format!(r#"{{"v":1,"type":"resolve","origin":"build-a","seq":{seq}}}"#);
    assert!(matches!(
        inbound(&a, &st, "t", &resolve(3)),
        Inbound::Resolve { local: 3, .. }
    ));
    for seq in [4, 5, 99] {
        match inbound(&a, &st, "t", &resolve(seq)) {
            Inbound::Drop(w) => assert!(w.contains("not a decision this bridge sent"), "{w}"),
            other => panic!("#{seq}: expected a drop, got {other:?}"),
        }
    }
    // Restarted on other topics: a decision sent on a topic no longer sent is
    // not answered from outside.
    let mut other = cfg("build-a");
    other.topics = Some(["review".to_string()].into_iter().collect());
    assert!(matches!(
        inbound(&other, &st, "t", &resolve(3)),
        Inbound::Drop(_)
    ));
    // The memory of sent decisions is bounded.
    for seq in 0..(SENT_CAP as u64 + 10) {
        st.note_sent(1_000 + seq, "handoff");
    }
    assert!(st.sent.len() <= SENT_CAP);
}

/// M5: the bridge knows its own answers by the seqs the session said it
/// resolved for it, not by a name: with a token file whose entry is not called
/// `bridge`, an answer it relayed in is still not sent back.
#[test]
fn the_bridges_own_answers_are_known_by_seq_not_by_name() {
    let b = cfg("build-b");
    let mut st = State::default();
    st.remember("build-a", 3, 100);
    st.remember("build-a", 4, 101);
    assert!(st.note_resolve_reply(100, &parse(r#"{"ok":true,"seq":100,"resolved":true}"#)));
    assert!(
        !st.note_resolve_reply(101, &parse(r#"{"ok":true,"seq":101,"resolved":false}"#)),
        "an answer someone else gave first is not the bridge's"
    );
    let res = parse(
        r#"{"ok":true,"resolutions":[
          {"seq":100,"resolved_at":50,"by":"operator:kafka","origin":"build-a/dev_1"},
          {"seq":101,"resolved_at":51,"by":"operator:bridge","origin":"build-a/dev_1"}
        ],"cursor":51}"#,
    );
    let out = outbound_resolutions(&b, &mut st, &res);
    let got: Vec<Option<u64>> = out.iter().map(|l| uint(l, "seq")).collect();
    assert_eq!(got, vec![Some(4)], "{out:?}");
}

/// M9: the resolution cursor is inclusive, so a second answer in the cursor's
/// millisecond is not lost, and the bridge drops what it already saw there.
#[test]
fn two_answers_in_one_millisecond_each_go_out_once() {
    let a = cfg("build-a");
    let mut st = State::default();
    outbound_feed(
        &a,
        &mut st,
        &feed_of(&[
            (7, "handoff", "decision_needed"),
            (8, "handoff", "decision_needed"),
            (9, "handoff", "decision_needed"),
        ]),
    );
    let reply = |rows: &[(u64, u64)]| {
        let rows: Vec<String> = rows
            .iter()
            .map(|(seq, at)| format!(r#"{{"seq":{seq},"resolved_at":{at},"by":"lead"}}"#))
            .collect();
        parse(&format!(
            r#"{{"ok":true,"resolutions":[{}]}}"#,
            rows.join(",")
        ))
    };
    let seqs =
        |out: Vec<Value>| -> Vec<u64> { out.iter().filter_map(|l| uint(l, "seq")).collect() };
    assert_eq!(
        seqs(outbound_resolutions(&a, &mut st, &reply(&[(7, 50)]))),
        vec![7]
    );
    assert_eq!(st.resolved_cursor, 50);
    assert_eq!(
        seqs(outbound_resolutions(
            &a,
            &mut st,
            &reply(&[(7, 50), (8, 50)])
        )),
        vec![8]
    );
    assert!(seqs(outbound_resolutions(
        &a,
        &mut st,
        &reply(&[(7, 50), (8, 50)])
    ))
    .is_empty());
    assert_eq!(
        seqs(outbound_resolutions(
            &a,
            &mut st,
            &reply(&[(8, 50), (9, 60)])
        )),
        vec![9]
    );
    assert_eq!(st.resolved_cursor, 60);
    assert_eq!(
        st.resolved_seen.iter().copied().collect::<Vec<_>>(),
        vec![9]
    );
}

/// M10: an answer to a local event goes out only if this bridge sent that
/// decision (not one on a topic it does not send, nor one it never saw).
#[test]
fn only_answers_to_decisions_this_bridge_sent_go_out() {
    let a = cfg("build-a");
    let mut st = State::default();
    outbound_feed(
        &a,
        &mut st,
        &feed_of(&[
            (7, "handoff", "decision_needed"),
            (8, "chatter", "decision_needed"),
        ]),
    );
    let out = outbound_resolutions(
        &a,
        &mut st,
        &parse(
            r#"{"ok":true,"resolutions":[
              {"seq":7,"resolved_at":5,"by":"lead"},
              {"seq":8,"resolved_at":6,"by":"lead"},
              {"seq":2,"resolved_at":7,"by":"lead"}
            ]}"#,
        ),
    );
    let got: Vec<Option<u64>> = out.iter().map(|l| uint(l, "seq")).collect();
    assert_eq!(got, vec![Some(7)], "{out:?}");
    assert_eq!(
        st.resolved_cursor, 7,
        "the cursor passes skipped answers too"
    );
}
