//! Session setup.

use super::*;

/// A recovery re-installs the merged deny list as the fleet's, and `run()`
/// re-reads `ATRIUM_DENY` on top of it. Without the dedupe the recorded list
/// grows by the env entries once per recovery generation.
#[test]
fn a_recorded_deny_list_does_not_grow_across_recoveries() {
    let merged = vec![
        "git push".to_string(),
        "cargo bench".to_string(),
        "git push".to_string(),
    ];
    assert_eq!(
        dedup_preserving_order(merged),
        vec!["git push".to_string(), "cargo bench".to_string()],
        "repeats collapse, first-seen order survives"
    );
}

#[test]
fn a_carried_note_is_stamped_when_the_loop_takes_it() {
    // Raised by spawns that ran for longer than the bar keeps a note.
    let raised = Instant::now() - Duration::from_secs(12);
    let now = Instant::now();
    let (note, at) = carried_flash(Some(("ctl channel disabled".to_string(), raised)), now)
        .expect("the note is carried");
    assert_eq!(note, "ctl channel disabled");
    assert_eq!(
        at, now,
        "its time in the bar is from when the loop takes it"
    );
    assert!(
        carried_flash(None, now).is_none(),
        "no note, nothing carried"
    );
}
