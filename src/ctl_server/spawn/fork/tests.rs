use super::*;

fn v(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

fn src(args: &[&str]) -> Source {
    Source {
        session: "s-1".to_string(),
        argv: v(args),
        warning: None,
    }
}

#[test]
fn a_flag_value_is_not_a_prompt() {
    let source = src(&["claude"]);
    for argv in [
        &["claude", "--add-dir", "../shared"][..],
        &["claude", "--add-dir", "a", "b", "--model", "opus"],
        &["claude", "--settings", "f.json"],
        &["claude", "--append-system-prompt", "be brief"],
        &["claude", "--mcp-config=x.json", "--verbose"],
    ] {
        assert!(added_args(&v(argv), &source).is_ok(), "{argv:?}");
    }
    for argv in [
        &["claude", "--verbose", "do the task"][..],
        &["claude", "--settings", "f.json", "do the task"],
    ] {
        assert!(added_args(&v(argv), &source).is_err(), "{argv:?}");
    }
}

#[test]
fn a_fork_resumes_the_source_on_its_model_and_effort() {
    let source = src(&["claude", "--model=opus", "--effort", "low"]);
    assert_eq!(
        added_args(&v(&["claude"]), &source).unwrap(),
        v(&[
            "--model",
            "opus",
            "--effort",
            "low",
            "--resume",
            "s-1",
            "--fork-session"
        ])
    );
    // What the caller names is not added again; effort may differ.
    let mine = v(&["claude", "--model", "opus", "--effort=high"]);
    assert_eq!(
        added_args(&mine, &source).unwrap(),
        v(&["--resume", "s-1", "--fork-session"])
    );
}

#[test]
fn a_fork_refuses_another_model_command_session_or_a_prompt() {
    let source = src(&["claude", "--model", "opus"]);
    for argv in [
        &["claude", "--model", "haiku"][..],
        &["claude", "--model=haiku"],
        &["codex"],
        &["claude", "--resume", "x"],
        &["claude", "--resume=x"],
        &["claude", "-r", "x"],
        &["claude", "--continue"],
        &["claude", "-c"],
        &["claude", "do the task"],
    ] {
        assert!(added_args(&v(argv), &source).is_err(), "{argv:?}");
    }
}

#[test]
fn the_identity_names_the_pane_its_place_and_its_spawner() {
    let place = Place {
        worktree: Some(("w", "atrium/adhoc/w")),
        dir: "/x/w",
    };
    let t = identity_text(AgentId(4), Some("b"), &place, "pane 0", false);
    assert!(t.starts_with(
        "You are now pane 4, role b, in git worktree w at /x/w on branch atrium/adhoc/w."
    ));
    assert!(t.contains("spawned by pane 0."));
    assert!(t.contains("You may not spawn teammates."));
    let place = Place {
        worktree: None,
        dir: "/x",
    };
    let t = identity_text(AgentId(4), None, &place, "operator:ci", true);
    assert!(t.starts_with("You are now pane 4, working in directory /x."));
}
