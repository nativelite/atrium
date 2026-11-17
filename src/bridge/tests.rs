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

/// A decision round trip: B relayed A's decision #3 in as local #100; a person
/// answers #100 in B; B's bridge sends the answer to A, where it resolves #3.
/// The bridge's own answer (the one it relayed in) is never sent back.
#[test]
fn an_answer_goes_back_to_the_decisions_origin_and_never_echoes() {
    let b = cfg("build-b");
    let mut st_b = State::default();
    st_b.remember("build-a", 3, 100);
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

    // In A: the answer to its own #3 resolves #3 itself.
    let a = cfg("build-a");
    match inbound(
        &a,
        &State::default(),
        "t",
        r#"{"v":1,"type":"resolve","origin":"build-a","seq":3}"#,
    ) {
        Inbound::Resolve { request } => assert_eq!(uint(&request, "seq"), Some(3)),
        other => panic!("{other:?}"),
    }
    // In B: an answer to A's #3 resolves B's copy, #100.
    match inbound(
        &b,
        &st_b,
        "t",
        r#"{"v":1,"type":"resolve","origin":"build-a","seq":3}"#,
    ) {
        Inbound::Resolve { request } => assert_eq!(uint(&request, "seq"), Some(100)),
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
    let back = State::from_value(&json::parse(&st.to_value().to_string()).unwrap());
    assert_eq!(back.feed_cursor, 42);
    assert_eq!(back.resolved_cursor, 9_000);
    assert_eq!(back.by_origin.get(&("build-a".to_string(), 3)), Some(&100));
    assert!(back.already_seen("build-c", 1));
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
    assert_eq!(c.label(), "operator:relay");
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
