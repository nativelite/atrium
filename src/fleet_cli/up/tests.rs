//! Recognising `atrium up <name>` as `atrium fleet up <name>`, and the session
//! posture a launch resolves to.

use super::{resolve_trust, up_alias};
use atrium::ctl::TrustMode;

/// One fleet named `f` whose top-level keys are `extra` (a JSON fragment).
fn fleet_with(extra: &str) -> atrium::fleet::Fleet {
    let text =
        format!(r#"{{"fleets":{{"f":{{{extra}"agents":[{{"name":"a","cmd":["claude"]}}]}}}}}}"#);
    atrium::fleet::parse(&text)
        .expect("test fleet parses")
        .get("f")
        .expect("fleet f")
        .clone()
}

#[test]
fn the_command_line_posture_wins_over_the_files() {
    let fleet = fleet_with(r#""trust":"plan","#);
    assert_eq!(
        resolve_trust("f", TrustMode::Auto, &fleet),
        Ok(TrustMode::Auto)
    );
}

#[test]
fn the_files_posture_applies_when_the_command_line_said_nothing() {
    let fleet = fleet_with(r#""trust":"accept","#);
    assert_eq!(
        resolve_trust("f", TrustMode::Off, &fleet),
        Ok(TrustMode::Edits)
    );
    // No posture anywhere stays no posture.
    assert_eq!(
        resolve_trust("f", TrustMode::Off, &fleet_with("")),
        Ok(TrustMode::Off)
    );
}

#[test]
fn a_posture_keyword_that_is_not_one_names_itself_and_the_choices() {
    let fleet = fleet_with(r#""trust":"yolo","#);
    assert_eq!(
        resolve_trust("f", TrustMode::Off, &fleet),
        Err(
            "atrium fleet: fleet \"f\" declares trust \"yolo\", which is not one of plan, \
             accept, automode, skip"
                .to_string()
        )
    );
}

fn v(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

#[test]
fn up_name_is_the_alias() {
    // `atrium --trust automode up context-build`: after the leading flags are
    // stripped, `rest` is `["up", "context-build"]` — the alias, launching
    // that fleet with the trust atrium already parsed.
    assert_eq!(
        up_alias(&v(&["up", "context-build"])),
        Some(Ok("context-build"))
    );
}

#[test]
fn non_up_is_not_the_alias() {
    // A real hosted program is left alone (host it as before, never a fleet).
    assert_eq!(up_alias(&v(&["claude", "--model", "opus"])), None);
    assert_eq!(up_alias(&[]), None);
}

#[test]
fn up_without_a_name_is_a_usage_error() {
    assert!(matches!(up_alias(&v(&["up"])), Some(Err(_))));
    // A flag where the name should be is not a name.
    assert!(matches!(up_alias(&v(&["up", "--trust"])), Some(Err(_))));
}

#[test]
fn flags_after_the_name_are_rejected_with_a_pointer() {
    // Flags belong BEFORE `up`; trailing tokens are a usage error, not a
    // silent drop (dropping them is exactly how the posture went missing).
    let args = v(&["up", "context-build", "--allow-ctl"]);
    match up_alias(&args) {
        Some(Err(msg)) => {
            assert!(
                msg.contains("before `up`"),
                "message should redirect: {msg}"
            );
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
}

/// The launch's note is handed to the loop: a `RunArgs` built here with
/// `flash: None` would drop what the bind and the spawn raised before it.
#[test]
fn the_launch_hands_its_note_to_the_loop() {
    let src = include_str!("../up.rs");
    assert!(
        !src.contains("flash: None"),
        "a RunArgs here must carry the note"
    );
    assert!(
        src.contains("            flash,\n"),
        "the note is passed to run"
    );
}
