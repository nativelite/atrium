//! `screen` and `press`: what a pane shows, to who may see it, and one key into
//! an agent's prompt, from an operator who saw that prompt.

use super::operator_tests::{err, ok, op, operators, s, Fx, BRIDGE};
use crate::ctl_server::pane_by_agent_mut;
use crate::ctl_server::screen::dialog_on_screen;
use atrium::ctl::AgentId;

const DIALOG: &str = "\x1b[2J\x1b[H Do you want to proceed?\r\n \u{276F} 1. Yes\r\n   2. No\r\n\r\n Esc to cancel \u{B7} Tab to amend\r\n";

fn show(fx: &mut Fx, id: AgentId, text: &str) {
    let pane = pane_by_agent_mut(&mut fx.windows, id).expect("the pane");
    pane.term.feed(text.as_bytes());
}

fn look(fx: &mut Fx, id: AgentId) -> json::Value {
    let ask = op(BRIDGE, &format!(r#""cmd":"screen","target":"{id}""#));
    let v = fx.apply(&operators(&["screen", "press"]), &ask);
    assert!(ok(&v), "{v}");
    v
}

fn press(id: AgentId, key: &str, seen: &str) -> String {
    format!(r#""cmd":"press","target":"{id}","key":"{key}","seen":"{seen}""#)
}

#[test]
fn an_operator_reads_a_prompt_and_answers_the_one_it_read() {
    let mut fx = Fx::new();
    let (dev, _) = fx.agent_pane("dev", None);
    show(&mut fx, dev, DIALOG);
    let v = look(&mut fx, dev);
    assert_eq!(
        s(&v, "screen"),
        " Do you want to proceed?\n \u{276F} 1. Yes\n   2. No\n\n Esc to cancel \u{B7} Tab to amend"
    );
    let seen = s(&v, "seen").to_string();
    let ops = operators(&["screen", "press"]);
    // Nothing but the listed keys: no text, no mode change, no two at once.
    for key in [
        "!",
        "/",
        "shift+tab",
        "\u{1b}[Z",
        "10",
        "0",
        "",
        "1\\r",
        "yes",
    ] {
        let v = fx.apply(&ops, &op(BRIDGE, &press(dev, key, &seen)));
        assert!(!ok(&v), "{key:?}: {v}");
    }
    let v = fx.apply(&ops, &op(BRIDGE, &press(dev, "1", &seen)));
    assert!(ok(&v), "{v}");
    let row = fx.last();
    assert_eq!(s(&row, "by"), "operator:bridge");
    assert_eq!(s(&row, "detail"), format!("target={dev} key=1"));
    // Sent again at once, before the key could show: not for the next prompt.
    let v = fx.apply(&ops, &op(BRIDGE, &press(dev, "1", &seen)));
    assert!(err(&v).contains("within the last second"), "{v}");
    std::thread::sleep(std::time::Duration::from_millis(1_050));
    // Nor later, though the next one reads the same: one look, one key.
    let v = fx.apply(&ops, &op(BRIDGE, &press(dev, "1", &seen)));
    assert!(err(&v).contains("no longer shows"), "{v}");
    let seen = s(&look(&mut fx, dev), "seen").to_string();
    // Another prompt came up after the look.
    show(&mut fx, dev, "\x1b[H Delete everything?     ");
    let v = fx.apply(&ops, &op(BRIDGE, &press(dev, "1", &seen)));
    assert!(err(&v).contains("no longer shows"), "{v}");
    // Nor is one pane's for another that shows the same.
    let (twin, _) = fx.agent_pane("twin", None);
    let (a, b) = (dev, twin);
    show(&mut fx, a, DIALOG);
    show(&mut fx, b, DIALOG);
    let of_a = look(&mut fx, a);
    assert_eq!(s(&of_a, "screen"), s(&look(&mut fx, b), "screen"));
    let v = fx.apply(&ops, &op(BRIDGE, &press(b, "1", s(&of_a, "seen"))));
    assert!(!ok(&v), "{v}");
}

#[test]
fn a_key_is_never_an_agents_to_press_nor_for_a_shell() {
    let mut fx = Fx::new();
    let (lead, lead_token) = fx.agent_pane("lead", None);
    let (dev, dev_token) = fx.agent_pane("dev", Some(lead));
    let (shell, _) = fx.pane("sh", None);
    show(&mut fx, dev, DIALOG);
    let seen = s(&look(&mut fx, dev), "seen").to_string();
    // Not the one who asks, nor the lead over it, though each sees the screen.
    for token in [&lead_token, &dev_token] {
        let ask = format!(r#"{{"token":"{token}","cmd":"screen","target":"{dev}"}}"#);
        let v = fx.apply(&operators(&["press"]), &ask);
        assert!(s(&v, "screen").contains("proceed"), "{v}");
        let body = press(dev, "1", &seen);
        let v = fx.apply(
            &operators(&["press"]),
            &format!(r#"{{"token":"{token}",{body}}}"#),
        );
        assert!(err(&v).contains("operator's verb"), "{v}");
    }
    // Up the tree is out of reach, and with no credential so is any of it.
    for who in [format!(r#""token":"{dev_token}","#), String::new()] {
        let ask = format!(r#"{{{who}"cmd":"screen","target":"{lead}"}}"#);
        let v = fx.apply(&operators(&["screen"]), &ask);
        assert!(!ok(&v), "{v}");
    }
    // An operator's entry has to name each.
    for (named, body) in [
        ("press", format!(r#""cmd":"screen","target":"{dev}""#)),
        ("screen", press(dev, "1", &seen)),
    ] {
        let v = fx.apply(&operators(&[named]), &op(BRIDGE, &body));
        assert!(!ok(&v), "{v}");
    }
    // Into a shell a key would be part of a command line.
    let seen = s(&look(&mut fx, shell), "seen").to_string();
    let v = fx.apply(
        &operators(&["press"]),
        &op(BRIDGE, &press(shell, "enter", &seen)),
    );
    assert!(err(&v).contains("not an agent's pane"), "{v}");
}

#[test]
fn a_dialog_is_told_from_work_and_from_talk_of_one() {
    let mut fx = Fx::new();
    let (dev, _) = fx.agent_pane("dev", None);
    let mut up = |text: &str| {
        show(&mut fx, dev, &format!("\x1b[2J\x1b[H{text}"));
        dialog_on_screen(pane_by_agent_mut(&mut fx.windows, dev).unwrap())
    };
    assert!(up(DIALOG));
    assert!(!up(
        "\u{273B} Working\u{2026} (12s)\r\n\r\n> \r\n esc to interrupt"
    ));
    assert!(!up("It says: Esc to cancel\r\n1\r\n2\r\n3\r\n> \r\n"));
    assert!(!up(""));
}
