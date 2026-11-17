//! The control plane, driven from inside live panes.

use crate::support::*;
use std::time::Duration;

// --- end to end: the ctl control channel (C1) -------------------------------

/// Spawn `atrium --allow-ctl <shell>` in a pty, with `ATRIUM_CTL_ALLOW` set so the
/// harmless shell counts as a spawnable worker, and return the pty once the bar
/// (pane 1) is up. The hosted shell inherits `ATRIUM_CTL`/`ATRIUM_PANE`, so a client
/// typed into it drives the real channel — exactly as an agent-in-a-pane would.
fn spawn_atrium_ctl_shell() -> (pty::Pty, &'static str, &'static str) {
    let (shell, flag): (&str, &str) = if cfg!(windows) {
        ("cmd", "/Q")
    } else {
        ("sh", "-i")
    };
    let mut p = pty::Pty::spawn_full(
        env!("CARGO_BIN_EXE_atrium"),
        &["--allow-ctl", shell, flag],
        24,
        100,
        &[("ATRIUM_CTL_ALLOW".to_string(), shell.to_string())],
        None,
    )
    .unwrap();
    let bar: &[u8] = if cfg!(windows) { b"1:cmd" } else { b"1:sh" };
    read_until(&mut p, bar, Duration::from_secs(15));
    (p, shell, flag)
}

/// The scratch directory a stand-in agent lives in, removed when the test
/// that made it ends (best effort: a still-running copy is left to the OS).
struct StandinDir(std::path::PathBuf);

impl Drop for StandinDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// [`spawn_atrium_ctl_shell`] with its panes running under an **agent's
/// name**: the same shell, placed in a scratch directory as `aider` and found
/// through `PATH` (the directory is absolute). On Windows it is a copy of the
/// command interpreter; elsewhere a two-line script that execs `/bin/sh`
/// with its arguments (a symlink would not do: a busybox `sh` reads its own
/// name and fails as an unknown applet). To the control plane that is an
/// agent's pane, which is what text may be typed into; to the test it is
/// still a shell that echoes what reaches its pty. So the tests that prove a
/// delivery landed run the legitimate flow at the default trust, with nothing
/// to confirm and nothing an outer session can cap. (`aider` is an agent stem
/// atrium adds no arguments to.) `launch` goes before the command (`-n 2`).
fn spawn_atrium_ctl_agent_standin(
    tag: &str,
    launch: &[&str],
    cols: u16,
) -> (pty::Pty, &'static str, &'static str, StandinDir) {
    let (shell, flag): (&str, &str) = if cfg!(windows) {
        ("cmd", "/Q")
    } else {
        ("sh", "-i")
    };
    let dir = std::env::temp_dir().join(format!("atrium-standin-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let guard = StandinDir(dir.clone());
    #[cfg(windows)]
    {
        let comspec =
            std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into());
        std::fs::copy(comspec, dir.join("aider.exe")).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("aider");
        std::fs::write(&script, "#!/bin/sh\nexec /bin/sh \"$@\"\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(
        dir.is_absolute(),
        "the stand-in is found on an absolute PATH entry"
    );
    let mut dirs = vec![dir];
    dirs.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let path = std::env::join_paths(dirs).unwrap();
    let mut args: Vec<&str> = vec!["--allow-ctl"];
    args.extend(launch);
    args.extend(["aider", flag]);
    let mut p = pty::Pty::spawn_full(
        env!("CARGO_BIN_EXE_atrium"),
        &args,
        24,
        cols,
        &[
            ("ATRIUM_CTL_ALLOW".to_string(), shell.to_string()),
            ("PATH".to_string(), path.to_string_lossy().into_owned()),
            // A short prompt, so a delivered line fits a half-width tile.
            ("PROMPT".to_string(), "$G".to_string()),
            ("PS1".to_string(), "> ".to_string()),
        ],
        None,
    )
    .unwrap();
    read_until(&mut p, b"1:aider", Duration::from_secs(15));
    (p, shell, flag, guard)
}

/// A send typed into **another** agent's pane: two root panes under an
/// agent's name, tiled side by side. The focused one sends a marker to each
/// pane id; both arrive behind the header naming the same sender, so one of
/// the two crossed from one pane into the other (the self-send test alone
/// would not show that).
#[test]
fn ctl_send_is_typed_into_another_agents_pane_behind_the_header() {
    let (mut p, _shell, _flag, _dir) = spawn_atrium_ctl_agent_standin("cross", &["-n", "2"], 160);
    let atrium = env!("CARGO_BIN_EXE_atrium");
    let (a, b): (&str, &str) = if cfg!(windows) {
        ("QZ^A7", "QZ^B8")
    } else {
        ("QZ'A'7", "QZ'B'8")
    };
    p.write(format!("\"{atrium}\" ctl send 0 {a}\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"\"queued\"", Duration::from_secs(20));
    p.write(format!("\"{atrium}\" ctl send 1 {b}\r\n").as_bytes())
        .unwrap();
    let mut out = read_until(&mut p, b"QZB8", Duration::from_secs(25));
    if !contains(&out, b"QZA7") {
        out.extend(read_until(&mut p, b"QZA7", Duration::from_secs(25)));
    }
    let text = String::from_utf8_lossy(&strip_csi_bytes(&out)).into_owned();
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
    assert!(
        text.contains("QZA7") && text.contains("QZB8"),
        "both panes received their send: {text:?}"
    );
    // The pane repaints word by word with cursor moves in between, so the
    // spaces of a line are not in the byte stream: compare without them.
    let squeezed = text.replace(' ', "");
    let from = |pane: u8| {
        squeezed
            .matches(&format!("[atrium:frompane{pane}]"))
            .count()
    };
    assert!(
        (from(0) >= 2 && from(1) == 0) || (from(1) >= 2 && from(0) == 0),
        "both deliveries are headed with the one sender's pane id: {text:?}"
    );
}

/// Below `--trust skip`, a `ctl send` into a pane that is not an agent's is
/// refused with the reason, and nothing is typed there: the worker window
/// never shows the marker. (Before 0.47.0 the text was typed into the shell
/// and run.)
#[test]
fn ctl_send_into_a_shell_pane_is_refused_below_skip() {
    let (mut p, shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    let two: &[u8] = if cfg!(windows) { b"2:cmd" } else { b"2:sh" };
    p.write(format!("\"{atrium}\" ctl spawn --role dev_1 -- {shell}\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, two, Duration::from_secs(20));
    p.write(format!("\"{atrium}\" ctl send dev_1 echo SHELLMARK9\r\n").as_bytes())
        .unwrap();
    // A space-free needle from the refusal (the pane repaints word by word).
    let out = read_until(&mut p, b"ceiling", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":false") && contains(&out, b"ceiling"),
        "the send was not refused with its reason: {:?}",
        String::from_utf8_lossy(&out)
    );
    // The worker's window: past the unbound grace, nothing was typed into it.
    p.write(b"\x012").unwrap();
    let out = read_until(&mut p, b"SHELLMARK9", Duration::from_secs(4));
    assert!(
        !contains(&out, b"SHELLMARK9"),
        "the text reached the shell: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// A `ctl spawn` whose command is a path is refused with the reason, for a
/// pane as for an operator: the allowlist reads a command by its file name,
/// and a path would start any program.
#[test]
fn ctl_spawn_by_path_is_refused() {
    let (mut p, shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl spawn -- ./{shell}\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"PATH", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":false") && contains(&out, b"bare"),
        "a path was not refused: {:?}",
        String::from_utf8_lossy(&out)
    );
    // A name with an extension is not a bare name either: it would be found
    // nowhere on PATH and run from the pane's directory.
    p.write(format!("\"{atrium}\" ctl spawn -- {shell}.bat\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"extension", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":false") && contains(&out, b"extension"),
        "a name with an extension was not refused: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// `atrium ctl list`, run inside a live `--allow-ctl` atrium pane, connects over the
/// real channel and returns the org chart as JSON — proving the whole loop:
/// bind → inject env → client connect → non-blocking server drain → reply.
#[test]
fn ctl_list_roundtrips_through_a_live_atrium() {
    let (mut p, _shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl list\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"tree\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true") && contains(&out, b"\"tree\""),
        "no ctl list reply in: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// `atrium ctl list` run *under codex's Windows sandbox* from inside a live pane
/// reaches the control pipe. codex runs an agent's commands under a restricted
/// token, whose access check must also pass against its restricting SIDs; the
/// pipe's DACL names the logon SID for exactly this, and without that ACE the
/// open is `ACCESS_DENIED` and the reply never comes. Ignored by default: it
/// needs a `codex` on PATH (`codex sandbox` is its own sandbox runner), so run
/// it by hand where one is installed:
/// `cargo test --test atrium codex_sandbox -- --ignored`.
#[cfg(windows)]
#[test]
#[ignore = "needs codex on PATH; run with --ignored where it is installed"]
fn ctl_list_roundtrips_from_inside_a_codex_sandbox() {
    let (mut p, _shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("codex sandbox -- \"{atrium}\" ctl list\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"tree\"", Duration::from_secs(60));
    assert!(
        contains(&out, b"\"ok\":true") && contains(&out, b"\"tree\""),
        "no ctl list reply from inside the codex sandbox in: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// `atrium ctl spawn -- <shell>` opens a *visible* new worker window: after the
/// call the bar gains a second pane entry. This is the C1 "an in-pane
/// `ctl spawn` opens a visible worker" done-criterion, end to end.
#[test]
fn ctl_spawn_opens_a_visible_worker_window() {
    let (mut p, shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl spawn --role dev_1 -- {shell}\r\n").as_bytes())
        .unwrap();
    let two: &[u8] = if cfg!(windows) { b"2:cmd" } else { b"2:sh" };
    let out = read_until(&mut p, two, Duration::from_secs(20));
    assert!(
        contains(&out, two),
        "no second (worker) pane in the bar after ctl spawn: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// A spawn of a command that is *not* on the allowlist is refused cleanly over
/// the channel — the guard reaches the client as a JSON error, no worker opens.
#[test]
fn ctl_spawn_off_the_allowlist_is_refused() {
    let (mut p, _shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    // `whoami` is a real binary on both platforms but not an agent/allowlisted.
    p.write(format!("\"{atrium}\" ctl spawn -- whoami\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"allowlist", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":false") && contains(&out, b"allowlist"),
        "expected an allowlist refusal, got: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// `atrium ctl status <id>` returns a target's status as JSON. Pane 0 is always
/// the initial pane (agent ids are process-global from 0), so this is stable.
#[test]
fn ctl_status_reports_a_pane() {
    let (mut p, _shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl status 0\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"pane\":0", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true") && contains(&out, b"\"pane\":0"),
        "no status reply: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// A pane's mod speaks `hello` and `report` over the channel with the pane's
/// own token, and `ctl status` and `ctl whoami` then show what it said: the
/// reported status replaces the transcript inference, end to end. Needles are
/// reply-only text (quoted keys), so the shell's echo of the typed command can
/// never satisfy them.
#[test]
fn ctl_hello_and_report_drive_the_panes_status() {
    // A hello is a claude pane's: the stand-in runs a shell under that name.
    let (mut p, _dir, _guard) = spawn_atrium_ctl_claude_standin("hello");
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl hello mod=0.1.0 caps=status,bogus\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"accepted\":[", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"accepted\":[\"status\"]"),
        "hello was not taken (bogus caps must be dropped): {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(format!("\"{atrium}\" ctl report status=waiting-approval reason=Bash\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"{\"ok\":true,\"pane\":0}", Duration::from_secs(20));
    assert!(
        contains(&out, b"{\"ok\":true,\"pane\":0}"),
        "report was not taken: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(format!("\"{atrium}\" ctl status 0\r\n").as_bytes())
        .unwrap();
    let out = read_until(
        &mut p,
        b"\"status\":\"waiting-approval\"",
        Duration::from_secs(20),
    );
    assert!(
        contains(&out, b"\"status\":\"waiting-approval\""),
        "status does not show the report: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(format!("\"{atrium}\" ctl whoami\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"mod\":{", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"pane\":0")
            && contains(&out, b"\"version\":\"0.1.0\"")
            && contains(&out, b"\"caps\":[\"status\"]"),
        "whoami does not describe the pane and its mod: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// A pane's reported answer is read back with `ctl answer`, and `ctl wait`
/// polls for it: a wait that starts after the answer returns at once, one for
/// a newer seq times out with a clear error. (The caller is its own subtree.)
#[test]
fn ctl_answer_and_wait_collect_a_panes_reported_answer() {
    let (mut p, _shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl answer 0\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"answer\":null", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"seq\":null,\"answer\":null"),
        "nothing reported yet: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(format!("\"{atrium}\" ctl report answer=all done here\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"\"seq\":1}", Duration::from_secs(20));
    p.write(format!("\"{atrium}\" ctl wait 0 --for answer --timeout 10\r\n").as_bytes())
        .unwrap();
    let out = read_until(
        &mut p,
        b"\"answer\":\"all done here\"",
        Duration::from_secs(20),
    );
    assert!(
        contains(&out, b"\"seq\":1,\"answer\":\"all done here\""),
        "wait did not return the answer: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(format!("\"{atrium}\" ctl wait 0 --for answer --after 1 --timeout 1\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"err\":\"timeout", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"err\":\"timeout after 1s"),
        "a newer answer never came: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// A pane whose mod declared `inbox` is never typed into: its sends and wakes
/// wait in the queue until `ctl inbox` hands them over, oldest first, and a
/// second `inbox` is empty. A pane without that cap is refused the verb.
#[test]
fn ctl_inbox_hands_a_modded_pane_its_deliveries_instead_of_typing_them() {
    // A hello is a claude pane's: the stand-in runs a shell under that name.
    let (mut p, _dir, _guard) = spawn_atrium_ctl_claude_standin("inbox");
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl inbox\r\n").as_bytes())
        .unwrap();
    // A space-free needle: the pane repaints word by word with cursor moves
    // between words, so a phrase with a space never appears contiguously.
    let out = read_until(&mut p, b"\"err\":\"this", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"err\":\"this"),
        "without the cap the verb is refused: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(format!("\"{atrium}\" ctl hello mod=0.1.0 caps=status,inbox\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"\"accepted\":[", Duration::from_secs(20));
    // Queued for this very pane; the pty path would have typed it within ~2 s.
    p.write(format!("\"{atrium}\" ctl send 0 inbox-marker-one\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"\"queued\"", Duration::from_secs(20));
    std::thread::sleep(Duration::from_millis(2500));
    p.write(format!("\"{atrium}\" ctl inbox\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"items\":[", Duration::from_secs(20));
    assert!(
        contains_shown(
            &out,
            b"{\"kind\":\"send\",\"text\":\"[atrium: from pane 0] inbox-marker-one\"}"
        ),
        "the send was handed over, not typed: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(format!("\"{atrium}\" ctl inbox\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"items\":[]", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"items\":[]"),
        "taken once: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// `ctl inbox --wait` holds the connection until a delivery lands: a worker
/// pane with the `inbox` cap waits with nothing queued (its shell blocks on
/// the client), the lead sends it a task from another pane, and the waiter's
/// reply arrives carrying that send — no poll, and the pane was never typed
/// into. The reply reaches the waiter well inside the 60 s hold.
#[test]
fn ctl_inbox_wait_is_held_until_a_send_lands_for_the_waiting_pane() {
    // A hello is a claude pane's: the stand-in runs a shell under that name,
    // and so do the workers it spawns.
    let (mut p, _dir, _guard) = spawn_atrium_ctl_claude_standin("inboxwait");
    let shell = "claude";
    let atrium = env!("CARGO_BIN_EXE_atrium");
    // A worker in its own window: the waiter.
    let two: &[u8] = b"2:claude";
    p.write(format!("\"{atrium}\" ctl spawn --role waiter -- {shell}\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, two, Duration::from_secs(20));
    p.write(b"\x012").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    p.write(format!("\"{atrium}\" ctl hello mod=0.3.0 caps=status,inbox\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"\"accepted\":[", Duration::from_secs(20));
    // The wait: nothing is queued, so the shell blocks here on the held reply.
    p.write(format!("\"{atrium}\" ctl inbox --wait\r\n").as_bytes())
        .unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    // Back to the lead, which sends the waiter its task. The marker's typed
    // form never spells the marker (the shell drops the quotes or the caret),
    // so the only place `inbox-wait-marker` can appear is the waiter's reply.
    p.write(b"\x011").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let send: String = if cfg!(windows) {
        format!("\"{atrium}\" ctl send waiter inbox-wait-^marker\r\n")
    } else {
        format!("\"{atrium}\" ctl send waiter inbox-wait-'marker'\r\n")
    };
    p.write(send.as_bytes()).unwrap();
    read_until(&mut p, b"\"queued\"", Duration::from_secs(20));
    // The waiter's window shows the held reply, answered when the send landed.
    p.write(b"\x012").unwrap();
    // Waited for by its last word: the header's spaces may reach the host as
    // cursor moves (see `contains_shown`).
    let out = read_until(&mut p, b"inbox-wait-marker\"}", Duration::from_secs(20));
    assert!(
        contains_shown(
            &out,
            b"{\"kind\":\"send\",\"text\":\"[atrium: from pane 0] inbox-wait-marker\"}"
        ),
        "the held inbox was answered with the send: {:?}",
        String::from_utf8_lossy(&out)
    );
    // Taken once: a plain poll now finds nothing.
    p.write(format!("\"{atrium}\" ctl inbox\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"items\":[]", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"items\":[]"),
        "taken once: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// Two panes that report an edit of the same file collide: `ctl who` names
/// both (the worker by role), the broker posts one `collision` decision on
/// the `atrium` topic, and a trailing part of the path finds the file too.
#[test]
fn ctl_who_lists_the_panes_that_edited_a_file_and_a_collision_is_posted_once() {
    // A hello is a claude pane's: the stand-in runs a shell under that name,
    // and so do the workers it spawns.
    let (mut p, _dir, _guard) = spawn_atrium_ctl_claude_standin("who");
    let shell = "claude";
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl bus sub atrium\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"\"subscribed\":[", Duration::from_secs(20));
    p.write(format!("\"{atrium}\" ctl hello mod=0.2.0 caps=status\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"\"accepted\":[", Duration::from_secs(20));
    p.write(format!("\"{atrium}\" ctl report touched=/tmp/collide/x.rs\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"{\"ok\":true,\"pane\":0}", Duration::from_secs(20));
    p.write(format!("\"{atrium}\" ctl who x.rs\r\n").as_bytes())
        .unwrap();
    // Read to the reply's end before asserting what it does NOT contain.
    let out = read_until(&mut p, b"]}", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"pane\":0") && !contains(&out, b"\"pane\":1"),
        "one pane so far: {:?}",
        String::from_utf8_lossy(&out)
    );
    // A worker in its own window reports the same file with its own token.
    let two: &[u8] = b"2:claude";
    p.write(format!("\"{atrium}\" ctl spawn --role dev_1 -- {shell}\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, two, Duration::from_secs(20));
    p.write(b"\x012").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    p.write(format!("\"{atrium}\" ctl hello mod=0.2.0 caps=status\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"\"accepted\":[", Duration::from_secs(20));
    p.write(format!("\"{atrium}\" ctl report touched=/tmp/collide/x.rs\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"{\"ok\":true,\"pane\":1}", Duration::from_secs(20));
    p.write(b"\x011").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    p.write(format!("\"{atrium}\" ctl who /tmp/collide/x.rs\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"role\":\"dev_1\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"pane\":0")
            && contains(&out, b"\"pane\":1")
            && contains(&out, b"\"live\":true"),
        "both panes, the worker by role: {:?}",
        String::from_utf8_lossy(&out)
    );
    // The whole feed, bounded by a marker echoed after it, so the collision
    // can be COUNTED: posted once, although two reports named the file. The
    // marker's typed form never spells the marker (the shell drops the quotes
    // or the caret): a Linux tty echoes typed input the moment it arrives,
    // while the feed still runs, and the read once stopped at that echo with
    // no feed in it (issue #12). Windows holds typed input until the shell
    // reads it, which hid the race.
    p.write(format!("\"{atrium}\" ctl bus feed --json --since 0\r\n").as_bytes())
        .unwrap();
    let marker: &[u8] = if cfg!(windows) {
        b"echo atrium-feed-^end\r\n"
    } else {
        b"echo atrium-feed-'end'\r\n"
    };
    p.write(marker).unwrap();
    let out = read_until(&mut p, b"atrium-feed-end", Duration::from_secs(20));
    let posted = out
        .windows(b"\"kind\":\"collision\"".len())
        .filter(|w| *w == b"\"kind\":\"collision\"")
        .count();
    assert!(
        posted == 1 && contains(&out, b"\"file\":\"/tmp/collide/x.rs\""),
        "exactly one collision decision on the atrium topic, got {posted}: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// `ctl ask` queues a question that rides the target's inbox as an `ask`
/// item, its mod reports the reply as `report ask=<id> reply=<text>`, and the
/// waiting `ask` prints it; `asked` reads it again. A pane whose mod declared
/// no `ask` is refused outright. The waiting `ask` runs in the background of
/// the pane's shell (`&` in sh, `start /b` in cmd) with its output in a file.
#[test]
fn ctl_ask_rides_the_inbox_and_the_reported_reply_ends_the_wait() {
    // A hello is a claude pane's: the stand-in runs a shell under that name.
    let (mut p, _dir, _guard) = spawn_atrium_ctl_claude_standin("ask");
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl ask 0 anyone-home\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"err\":\"pane", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"err\":\"pane"),
        "without the cap the ask is refused: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(format!("\"{atrium}\" ctl hello mod=0.2.0 caps=status,inbox,ask\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"\"accepted\":[", Duration::from_secs(20));
    let out_file = std::env::temp_dir().join(format!("atrium-ask-{}.out", std::process::id()));
    let _ = std::fs::remove_file(&out_file);
    let background = if cfg!(windows) {
        // `start "" /b` runs it in this console without a window; `cmd /S /C`
        // keeps the inner quotes intact.
        format!(
            "start \"\" /b cmd /S /C \"\"{atrium}\" ctl ask 0 --timeout 60 are-you-there > \"{}\"\"\r\n",
            out_file.display()
        )
    } else {
        format!(
            "\"{atrium}\" ctl ask 0 --timeout 60 are-you-there > \"{}\" &\r\n",
            out_file.display()
        )
    };
    p.write(background.as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    p.write(format!("\"{atrium}\" ctl inbox\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"id\":1}", Duration::from_secs(20));
    assert!(
        contains(
            &out,
            b"{\"kind\":\"ask\",\"text\":\"are-you-there\",\"id\":1}"
        ),
        "the question rides the inbox: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(format!("\"{atrium}\" ctl report ask=1 reply=yes-here\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"{\"ok\":true,\"pane\":0}", Duration::from_secs(20));
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut got = String::new();
    while std::time::Instant::now() < deadline {
        got = std::fs::read_to_string(&out_file).unwrap_or_default();
        if got.contains("\"reply\":\"yes-here\"") {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    assert!(
        got.contains("{\"ok\":true,\"pane\":0,\"id\":1,\"reply\":\"yes-here\"}"),
        "the waiting ask printed the reply: {got:?}"
    );
    let _ = std::fs::remove_file(&out_file);
    p.write(format!("\"{atrium}\" ctl asked 0 1\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"reply\":\"yes-here\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"reply\":\"yes-here\""),
        "asked reads it again: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// `atrium ctl send <target> <text>` types the text into an agent's pane,
/// behind atrium's attribution header. The target is pane 0 under an agent's
/// name (a shell that echoes what reaches its pty), sending to itself: the
/// header and the marker appear together only if the send was delivered. The
/// typed command never spells the marker (the shell drops the caret or the
/// quotes), so its own echo cannot stand in for the delivery. (Before
/// 0.47.0 this test sent into a plain shell worker, which is now refused:
/// `ctl_send_into_a_shell_pane_is_refused_below_skip`.)
#[test]
fn ctl_send_delivers_a_task_to_a_worker() {
    let (mut p, _shell, _flag, _dir) = spawn_atrium_ctl_agent_standin("send", &[], 100);
    let atrium = env!("CARGO_BIN_EXE_atrium");
    let typed: &str = if cfg!(windows) {
        "WORKER^MARK7"
    } else {
        "WORKER'MARK'7"
    };
    p.write(format!("\"{atrium}\" ctl send 0 {typed}\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"WORKERMARK7", Duration::from_secs(20));
    let text = String::from_utf8_lossy(&strip_csi_bytes(&out)).into_owned();
    assert!(
        text.contains("WORKERMARK7"),
        "the pane never received the send: {text:?}"
    );
    assert!(
        text.contains("[atrium:"),
        "the delivery did not start with the attribution header: {text:?}"
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// `atrium ctl spawn --here` succeeds over the channel (tiles the worker beside its
/// caller): the reply carries the worker's role, proving the split-placement path
/// ran end to end.
#[test]
fn ctl_spawn_here_succeeds() {
    let (mut p, shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl spawn --here --role dev_1 -- {shell}\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"role\":\"dev_1\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true") && contains(&out, b"\"role\":\"dev_1\""),
        "no --here spawn reply: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// `atrium ctl respawn` restarts the agent it was pointed at, arguments and all.
/// It used to relaunch only the command's name, so `claude --model opus` came back
/// as a bare `claude` — the wrong agent for a clean restart. The spawn log records
/// the exact command each launch ran; the respawn's line must carry the worker's
/// own argument, which the parent shell's command does not.
#[test]
fn ctl_respawn_keeps_the_panes_arguments() {
    let log = std::env::temp_dir().join(format!(
        "atrium-respawn-{}-{}.log",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let (shell, flag, marker): (&str, &str, &str) = if cfg!(windows) {
        ("cmd", "/Q", "/D")
    } else {
        ("sh", "-i", "-u")
    };
    let mut p = pty::Pty::spawn_full(
        env!("CARGO_BIN_EXE_atrium"),
        &["--allow-ctl", shell, flag],
        24,
        100,
        &[
            ("ATRIUM_CTL_ALLOW".to_string(), shell.to_string()),
            (
                "ATRIUM_SPAWN_LOG".to_string(),
                log.to_string_lossy().into_owned(),
            ),
        ],
        None,
    )
    .unwrap();
    let bar: &[u8] = if cfg!(windows) { b"1:cmd" } else { b"1:sh" };
    read_until(&mut p, bar, Duration::from_secs(15));
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(
        format!("\"{atrium}\" ctl spawn --here --role keeper -- {shell} {flag} {marker}\r\n")
            .as_bytes(),
    )
    .unwrap();
    let out = read_until(&mut p, b"\"role\":\"keeper\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true"),
        "spawn failed: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(format!("\"{atrium}\" ctl respawn keeper\r\n").as_bytes())
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let lines = loop {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        if lines.len() >= 3 || std::time::Instant::now() > deadline {
            break lines;
        }
        let _ = read_until(&mut p, b"\x00never", Duration::from_millis(200));
    };
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
    let _ = std::fs::remove_file(&log);
    assert!(
        lines.len() >= 3,
        "expected launch, spawn and respawn in the spawn log, got {lines:?}"
    );
    let spawned = lines[1].split_whitespace().any(|a| a == marker);
    let respawned = lines[2].split_whitespace().any(|a| a == marker);
    assert!(spawned, "the spawn itself lost {marker}: {lines:?}");
    assert!(
        respawned,
        "the respawn dropped the pane's arguments: {lines:?}"
    );
}

/// A respawned pane is the size of its tile. `ctl respawn` used to start the
/// replacement at the terminal's size, so its emulator was wider and taller than
/// the tile it is drawn into: text was cut off at the tile's right edge and the
/// bottom rows (claude's input box) were never shown, until a manual terminal
/// resize re-tiled the window. The probe is the symptom itself: the restarted
/// worker echoes a line wider than its tile. On a tile-sized emulator it wraps
/// and the tail is visible; on a terminal-sized one it stays on one row and the
/// tail lies beyond the tile's right edge, never drawn. The tail is spelled with
/// the shell's own quoting so the typed command never contains it literally.
#[test]
fn ctl_respawn_sizes_the_pane_to_its_tile() {
    let (mut p, shell, flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(
        format!("\"{atrium}\" ctl spawn --here --role keeper -- {shell} {flag}\r\n").as_bytes(),
    )
    .unwrap();
    let out = read_until(&mut p, b"\"role\":\"keeper\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true"),
        "spawn failed: {:?}",
        String::from_utf8_lossy(&out)
    );
    // The replacement takes the next agent id after the worker's.
    let visible = String::from_utf8_lossy(&strip_csi_bytes(&out)).into_owned();
    let worker: u32 = visible
        .split("\"pane\":")
        .nth(1)
        .and_then(|s| s.split(',').next())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or_else(|| panic!("no pane id in the spawn reply: {visible:?}"));
    let respawned = format!("\"pane\":{}", worker + 1);
    // `--here` focuses the fresh worker (on the right); the lead on the left
    // does the restarting, so it is the lead that must be typed into.
    p.write(b"\x01h").unwrap();
    p.write(format!("\"{atrium}\" ctl respawn keeper\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, respawned.as_bytes(), Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true") && contains(&out, respawned.as_bytes()),
        "respawn failed: {:?}",
        String::from_utf8_lossy(&out)
    );
    // Back to the worker's slot, now holding the restarted shell. 60 filler
    // cells push the tail past a half-width tile's 48 columns but keep the
    // echoed line inside the terminal's 100, so only a wrap can show it.
    p.write(b"\x01l").unwrap();
    let filler = "A".repeat(60);
    let (typed, marker): (&str, &[u8]) = if cfg!(windows) {
        ("WRAP^^TAIL9", b"WRAP^TAIL9") // cmd: ^^ escapes to a single ^
    } else {
        // sh: the empty "" vanishes on output. (Not inside single quotes,
        // where it would print literally and the marker could never appear.)
        ("WRAP\"\"TAIL9", b"WRAPTAIL9")
    };
    p.write(format!("echo {filler}{typed}\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, marker, Duration::from_secs(20));
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
    assert!(
        contains(&out, marker),
        "the respawned pane is wider than its tile (the echoed line did not wrap): {:?}",
        String::from_utf8_lossy(&out)
    );
}

/// A pane that draws everything while its window is in the background shows
/// its content when that window is switched to — not the "starting…" spinner.
/// Only the active window's drain used to mark a pane painted; a pane restarted
/// in a background tiled window came up at its prompt, went quiet, and was
/// drawn as still starting (spinner animating) until it wrote again. Layout:
/// window 1 is the lead; window 2 holds two shells (tiled). The lead restarts
/// one of them while window 2 is in the background, then switches over.
///
/// Fails before the fix on unix only: on Windows the switch's same-size pty
/// resize makes ConPTY repaint the pane, and that fresh output marked it
/// painted through the active drain. A shell on unix writes nothing for a
/// same-size resize, so there the spinner stayed.
#[test]
fn a_pane_painted_in_the_background_shows_its_content_when_switched_to() {
    let (mut p, shell, flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    let two: &[u8] = if cfg!(windows) { b"2:cmd" } else { b"2:sh" };
    p.write(format!("\"{atrium}\" ctl spawn --role alpha -- {shell} {flag}\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, two, Duration::from_secs(20)); // window 2 opened
    p.write(b"\x012").unwrap(); // watch window 2, focus on alpha
    let _ = read_until(&mut p, b"\x00never", Duration::from_millis(1500));
    p.write(format!("\"{atrium}\" ctl spawn --here --role beta -- {shell} {flag}\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"role\":\"beta\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true"),
        "tiling window 2 failed: {:?}",
        String::from_utf8_lossy(&out)
    );
    let visible = String::from_utf8_lossy(&strip_csi_bytes(&out)).into_owned();
    let beta: u32 = visible
        .rsplit("\"pane\":")
        .next()
        .and_then(|s| s.split(',').next())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or_else(|| panic!("no pane id in the spawn reply: {visible:?}"));
    // Let beta's shell paint its prompt, then leave window 2 in the background.
    let _ = read_until(&mut p, b"\x00never", Duration::from_secs(2));
    p.write(b"\x011").unwrap();
    let _ = read_until(&mut p, b"\x00never", Duration::from_millis(1500));
    // Restart beta from the lead: its new shell draws while window 2 is hidden.
    let respawned = format!("\"pane\":{}", beta + 1);
    p.write(format!("\"{atrium}\" ctl respawn beta\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, respawned.as_bytes(), Duration::from_secs(20));
    assert!(
        contains(&out, respawned.as_bytes()),
        "respawn failed: {:?}",
        String::from_utf8_lossy(&out)
    );
    let _ = read_until(&mut p, b"\x00never", Duration::from_secs(3));
    // Switch over and watch: the spinner must not be drawn at any point.
    p.write(b"\x012").unwrap();
    let out = read_until(&mut p, b"starting", Duration::from_secs(4));
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
    assert!(
        !contains(&out, b"starting"),
        "a pane painted in the background is drawn as still starting: {:?}",
        String::from_utf8_lossy(&out)
    );
}

/// A pane can restart itself: `ctl respawn` aimed at the caller's own pane id
/// kills the process that asked and launches a new one in its place. This is how
/// a lead clears its context mid-run, so the request must not wedge or take the
/// session down when its sender disappears before the reply.
#[test]
fn a_pane_can_respawn_itself() {
    let log = std::env::temp_dir().join(format!(
        "atrium-self-respawn-{}-{}.log",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let (shell, flag, own_id): (&str, &str, &str) = if cfg!(windows) {
        ("cmd", "/Q", "%ATRIUM_PANE%")
    } else {
        ("sh", "-i", "$ATRIUM_PANE")
    };
    let mut p = pty::Pty::spawn_full(
        env!("CARGO_BIN_EXE_atrium"),
        &["--allow-ctl", shell, flag],
        24,
        100,
        &[
            ("ATRIUM_CTL_ALLOW".to_string(), shell.to_string()),
            (
                "ATRIUM_SPAWN_LOG".to_string(),
                log.to_string_lossy().into_owned(),
            ),
        ],
        None,
    )
    .unwrap();
    let bar: &[u8] = if cfg!(windows) { b"1:cmd" } else { b"1:sh" };
    read_until(&mut p, bar, Duration::from_secs(15));
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl respawn {own_id}\r\n").as_bytes())
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let launches = loop {
        let n = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .count();
        if n >= 2 || std::time::Instant::now() > deadline {
            break n;
        }
        let _ = read_until(&mut p, b"\x00never", Duration::from_millis(200));
    };
    let _ = std::fs::remove_file(&log);
    assert!(launches >= 2, "the pane did not restart itself");
    // The new process is shown, not just started: what it prints reaches the
    // screen. The typed command splits the word, so only its output can match.
    let echo = if cfg!(windows) {
        "echo re^spawned-shows\r\n"
    } else {
        "echo re''spawned-shows\r\n"
    };
    p.write(echo.as_bytes()).unwrap();
    let out = read_until(&mut p, b"respawned-shows", Duration::from_secs(15));
    let shown = contains(&out, b"respawned-shows");
    p.write(b"\x01q").unwrap();
    // Panics if atrium does not quit after a self-respawn.
    let _ = wait_exit(&mut p, 15);
    assert!(
        shown,
        "the restarted pane's output never reached the screen: {:?}",
        String::from_utf8_lossy(&out)
    );
}

// --- end to end: the ctl control channel (C3) -------------------------------

/// `atrium ctl kill <role>` tears down the worker over the live channel: spawn a
/// worker in a new window, then kill it by role — the reply carries the
/// `killed` set (the torn-down subtree), proving `kill` ran end to end and the
/// reap path took the worker's window down.
#[test]
fn ctl_kill_tears_down_a_worker() {
    let (mut p, shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    let two: &[u8] = if cfg!(windows) { b"2:cmd" } else { b"2:sh" };
    p.write(format!("\"{atrium}\" ctl spawn --role dev_1 -- {shell}\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, two, Duration::from_secs(20)); // worker window opened
    p.write(format!("\"{atrium}\" ctl kill dev_1\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"killed\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true") && contains(&out, b"\"killed\""),
        "no ctl kill reply with a torn-down set: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// `atrium ctl audit` returns the recorded control-request log. After a spawn the
/// log holds a `spawn` entry; the operator (the initial root pane) sees it —
/// proving requests are recorded and the log is readable live over the channel.
#[test]
fn ctl_audit_records_requests() {
    let (mut p, shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    let two: &[u8] = if cfg!(windows) { b"2:cmd" } else { b"2:sh" };
    p.write(format!("\"{atrium}\" ctl spawn --role dev_1 -- {shell}\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, two, Duration::from_secs(20)); // spawn recorded
    p.write(format!("\"{atrium}\" ctl audit\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"audit\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true") && contains(&out, b"\"action\":\"spawn\""),
        "audit log missing the spawn entry: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// A plain `bus pub` on a topic the lead subscribed to is typed into the lead's
/// pane — by a depth-1 worker, outside its own subtree. The bus used to be pull
/// only: a finished worker's announcement sat unseen until the lead happened to
/// run `bus feed`. The lead is a shell (unbound), so the wake lands after the
/// unbound grace and is echoed by the shell, where the marker is read. The
/// marker is spelled with the worker shell's quoting so the typed command's
/// echo never contains it; only the delivered wake does. The lead runs under
/// an agent's name: a wake is typed only into an agent's pane (a plain shell
/// is not woken below `--trust skip`, `ctl_server::dispatch::ceiling_tests`).
#[test]
fn a_publish_on_a_subscribed_topic_wakes_the_subscriber_outside_the_publishers_subtree() {
    let (mut p, shell, flag, _dir) = spawn_atrium_ctl_agent_standin("sub", &[], 100);
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl bus --json sub work\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"subscribed\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true"),
        "sub failed: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(format!("\"{atrium}\" ctl spawn --here --role w -- {shell} {flag}\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"role\":\"w\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true"),
        "spawn failed: {:?}",
        String::from_utf8_lossy(&out)
    );
    // `--here` focuses the worker: it publishes, unrouted, from depth 1.
    let typed: &str = if cfg!(windows) {
        "WAKE^^MARK1"
    } else {
        "'WAKE\"\"MARK1'"
    };
    p.write(format!("\"{atrium}\" ctl bus --json pub work --new msg={typed}\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"seq\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true"),
        "pub failed: {:?}",
        String::from_utf8_lossy(&out)
    );
    // Back to the lead: the wake is typed there, framed and attributed.
    p.write(b"\x01h").unwrap();
    let out = read_until(&mut p, b"input]", Duration::from_secs(20));
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
    assert!(
        contains(&out, b"teammate") && contains(&out, b"input]"),
        "the subscriber was not woken: {:?}",
        String::from_utf8_lossy(&strip_csi_bytes(&out))
    );
}

/// A worker's `--to` hand-off up to the pane that spawned it wakes that pane.
/// The subtree rule used to drop it silently: the lead is not in the worker's
/// subtree, so the most common hand-off of all never landed. The lead runs
/// under an agent's name, as above.
#[test]
fn a_workers_to_wakes_the_pane_that_spawned_it() {
    let (mut p, shell, flag, _dir) = spawn_atrium_ctl_agent_standin("to", &[], 100);
    let atrium = env!("CARGO_BIN_EXE_atrium");
    p.write(format!("\"{atrium}\" ctl spawn --here --role w -- {shell} {flag}\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"\"role\":\"w\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true"),
        "spawn failed: {:?}",
        String::from_utf8_lossy(&out)
    );
    // The lead is agent 0; the worker addresses it by id, nobody subscribed.
    let typed: &str = if cfg!(windows) {
        "WAKE^^MARK2"
    } else {
        "'WAKE\"\"MARK2'"
    };
    p.write(
        format!("\"{atrium}\" ctl bus --json pub work --new --to 0 msg={typed}\r\n").as_bytes(),
    )
    .unwrap();
    let out = read_until(&mut p, b"\"seq\"", Duration::from_secs(20));
    assert!(
        contains(&out, b"\"ok\":true"),
        "pub failed: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"\x01h").unwrap();
    let out = read_until(&mut p, b"input]", Duration::from_secs(20));
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
    assert!(
        contains(&out, b"teammate") && contains(&out, b"input]"),
        "the ancestor was not woken: {:?}",
        String::from_utf8_lossy(&strip_csi_bytes(&out))
    );
}

/// atrium answering as tmux (`tmux_shim`): from inside a ctl pane, the very
/// calls Claude Code's teams backend makes open teammates and print their ids:
/// the first split (`-t @0 -h -l 70%`, the window) lands beside the caller, a
/// second split targeting that teammate (`-t %1 -v`, atrium issue #17) is
/// taken and lands too, the pane list names all three, and `kill-pane` is
/// taken. The `-l 70%` is honoured as `--size 70%` (the caller keeps 30 % of
/// the width); the pane list after the first split still names both panes. The
/// widths are proven by `layout`'s unit tests, not read off the pty here.
#[test]
fn the_tmux_shim_splits_a_pane_from_inside_a_ctl_pane() {
    let (mut p, shell, flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    // The dispatch first, with no broker: `-V` answers from inside the pane.
    p.write(format!("\"{atrium}\" --tmux-shim -V\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"3.5a-atrium", Duration::from_secs(20));
    assert!(
        contains(&out, b"3.5a-atrium"),
        "the shim dispatch answers -V inside the pane: {:?}",
        String::from_utf8_lossy(&out)
    );
    // Then the broker path: the caller alone, as `%0`.
    p.write(format!("\"{atrium}\" --tmux-shim list-panes -F \"#{{pane_id}}/\"\r\n").as_bytes())
        .unwrap();
    let out = read_until(&mut p, b"%0/", Duration::from_secs(45));
    assert!(
        contains(&out, b"%0/"),
        "list-panes answers from inside the pane: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(
        format!(
            "\"{atrium}\" --tmux-shim split-window -d -t @0 -h -l 70% -P -F \"#{{pane_id}}/\" -- {shell} {flag}\r\n"
        )
        .as_bytes(),
    )
    .unwrap();
    let out = read_until(&mut p, b"%1/", Duration::from_secs(30));
    assert!(
        contains(&out, b"%1/"),
        "split-window prints the new pane's id: {:?}",
        String::from_utf8_lossy(&out)
    );
    // `-d` was passed, so the keyboard stayed with the caller: it asks next.
    p.write(
        format!(
            "\"{atrium}\" --tmux-shim list-panes -t @0 -F \"#{{pane_id}}:#{{pane_title}}\"\r\n"
        )
        .as_bytes(),
    )
    .unwrap();
    let out = read_until(&mut p, b"%1:", Duration::from_secs(20));
    assert!(
        contains(&out, b"%0:") && contains(&out, b"%1:"),
        "the window lists the caller and the teammate: {:?}",
        String::from_utf8_lossy(&out)
    );
    // The second teammate, as Claude Code asks for it: split the first
    // teammate's pane (`-t %1 -v`). `%2/` is new output: the typed line
    // spells `#{pane_id}/`.
    p.write(
        format!(
            "\"{atrium}\" --tmux-shim split-window -d -t %1 -v -P -F \"#{{pane_id}}/\" -- {shell} {flag}\r\n"
        )
        .as_bytes(),
    )
    .unwrap();
    let out = read_until(&mut p, b"%2/", Duration::from_secs(30));
    assert!(
        contains(&out, b"%2/"),
        "split-window -t %1 prints the second teammate's id: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(
        format!(
            "\"{atrium}\" --tmux-shim list-panes -t @0 -F \"#{{pane_id}}:#{{pane_title}}\"\r\n"
        )
        .as_bytes(),
    )
    .unwrap();
    let out = read_until(&mut p, b"%2:", Duration::from_secs(20));
    assert!(
        contains(&out, b"%0:") && contains(&out, b"%1:") && contains(&out, b"%2:"),
        "the window lists the caller and both teammates: {:?}",
        String::from_utf8_lossy(&out)
    );
    // Both teammates are killed before the marker, so it echoes into a pane
    // that is the whole window again: at three panes the caller is 30 % of 100
    // columns (the first split's `-l 70%`) and the repaint fragments a word in
    // the pty stream. The marker's typed form must not spell it (a tty echoes
    // what is typed).
    let marker_cmd = if cfg!(windows) {
        "echo kill-ok-ma^rker"
    } else {
        "echo kill-ok-ma\"\"rker"
    };
    p.write(
        format!(
            "\"{atrium}\" --tmux-shim kill-pane -t %2 && \"{atrium}\" --tmux-shim kill-pane -t %1 && {marker_cmd}\r\n"
        )
        .as_bytes(),
    )
    .unwrap();
    let out = read_until(&mut p, b"kill-ok-marker", Duration::from_secs(20));
    assert!(
        contains(&out, b"kill-ok-marker"),
        "both kill-panes exit 0: {:?}",
        String::from_utf8_lossy(&out)
    );
    p.write(b"q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// A session whose first pane runs under **claude's name**: a stand-in on an
/// absolute `PATH` entry that answers `--version` and `--help` (atrium asks
/// both of a claude before it adds flags) and is otherwise the platform's
/// interactive shell, whatever arguments it is given. To the control plane it
/// is a claude agent's pane, so it gets `TMUX`, `TMUX_PANE` and a `PATH` led by
/// the tmux shim, as a real Claude Code lead does; to the test it is a shell
/// that runs what is typed. The session's state (the shim file among it), its
/// config and its spawn log live in the scratch directory, not the user's.
/// Returns the pty, the scratch directory and its guard.
fn spawn_atrium_ctl_claude_standin(tag: &str) -> (pty::Pty, std::path::PathBuf, StandinDir) {
    spawn_atrium_ctl_claude_standin_mod(tag, false, "{}")
}

/// [`spawn_atrium_ctl_claude_standin`], and with `with_mod` the mod installed
/// in the scratch directory and named by `ATRIUM_MOD`, so the stand-in is
/// launched as a claude pane with the mod: one whose "mod" never loads, since
/// a shell loads no plugin.
fn spawn_atrium_ctl_claude_standin_mod(
    tag: &str,
    with_mod: bool,
    config: &str,
) -> (pty::Pty, std::path::PathBuf, StandinDir) {
    let dir = std::env::temp_dir().join(format!("atrium-standin-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let guard = StandinDir(dir.clone());
    #[cfg(windows)]
    std::fs::write(
        dir.join("claude.cmd"),
        "@echo off\r\n\
         if \"%~1\"==\"--version\" (\r\n\
         echo 0.0.1 stand-in\r\n\
         exit /b 0\r\n\
         )\r\n\
         if \"%~1\"==\"--help\" exit /b 0\r\n\
         cmd /Q\r\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("claude");
        std::fs::write(
            &script,
            "#!/bin/sh\n\
             case \"$1\" in\n\
             --version) echo '0.0.1 stand-in'; exit 0 ;;\n\
             --help) exit 0 ;;\n\
             esac\n\
             exec /bin/sh -i\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::write(dir.join("config.json"), config).unwrap();
    let mut dirs = vec![dir.clone()];
    dirs.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let path = std::env::join_paths(dirs).unwrap();
    let text = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
    let mut env = vec![
        ("PATH".to_string(), path.to_string_lossy().into_owned()),
        (
            "ATRIUM_STATE_DIR".to_string(),
            text(dir.join("state").join("sessions")),
        ),
        ("ATRIUM_CONFIG".to_string(), text(dir.join("config.json"))),
        ("ATRIUM_SPAWN_LOG".to_string(), text(dir.join("spawn.log"))),
        ("PROMPT".to_string(), "$G".to_string()),
        ("PS1".to_string(), "> ".to_string()),
    ];
    if with_mod {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_atrium"))
            .args(["mod", "install", "--at", &text(dir.join("mod"))])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        env.push(("ATRIUM_MOD".to_string(), text(dir.join("mod"))));
    }
    let mut p = pty::Pty::spawn_full(
        env!("CARGO_BIN_EXE_atrium"),
        &["--allow-ctl", "claude"],
        24,
        100,
        &env,
        None,
    )
    .unwrap();
    read_until(&mut p, b"1:claude", Duration::from_secs(30));
    (p, dir, guard)
}

/// The session's pane tree, read as a host would: over the channel found by
/// pid, with no token (`list` is a read).
fn list_tree(p: &pty::Pty) -> Vec<json::Value> {
    let line = atrium::ctl::build_request(&["list".to_string()], None).unwrap();
    let reply = atrium::ipc::request(&atrium::ipc::address_for(p.pid()), &line)
        .expect("the channel answers a host");
    json::parse(&reply)
        .ok()
        .and_then(|v| {
            v.get("tree")
                .and_then(json::Value::as_array)
                .map(<[json::Value]>::to_vec)
        })
        .unwrap_or_default()
}

/// One token-free read of the session `p` hosts, as JSON.
fn host_read(p: &pty::Pty, args: &[&str]) -> json::Value {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let line = atrium::ctl::build_request(&args, None).unwrap();
    let reply = atrium::ipc::request(&atrium::ipc::address_for(p.pid()), &line)
        .expect("the channel answers a host");
    json::parse(&reply).expect("a reply is JSON")
}

/// A claude pane launched with the mod whose mod never says hello (PLAN
/// 0.48.0, S2): the stand-in is a shell under claude's name, so atrium gives
/// it the plugin folder and nothing ever loads it. Until its hello window
/// runs out the pane's mod is `pending`; thirty seconds after its prompt
/// hint is on screen it is `set-aside`, said on the bar, and the pane is one
/// without a mod from then on: a hello that comes late is granted nothing,
/// and a send to it is typed into it under atrium's header, not left waiting
/// for an inbox nobody collects.
#[test]
fn a_claude_pane_whose_mod_never_says_hello_is_set_aside_and_its_send_is_typed() {
    let (mut p, dir, _guard) = spawn_atrium_ctl_claude_standin_mod("nohello", true, "{}");
    let atrium = env!("CARGO_BIN_EXE_atrium");
    let state = |p: &pty::Pty| -> Option<String> {
        host_read(p, &["status", "0"])
            .get("mod")
            .and_then(|m| m.get("state"))
            .and_then(json::Value::as_str)
            .map(str::to_string)
    };
    assert_eq!(
        state(&p).as_deref(),
        Some("pending"),
        "the pane was launched with the mod and owes a hello"
    );
    // The hint a claude shows at its prompt, put on the stand-in's screen:
    // the moment atrium takes the agent as started and the window opens.
    p.write(b"echo ? for shortcuts\r\n").unwrap();
    let mut buf = [0u8; 8192];
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while state(&p).as_deref() != Some("set-aside") {
        assert!(
            std::time::Instant::now() < end,
            "the pane was never set aside: {:?}",
            host_read(&p, &["status", "0"]).to_string()
        );
        // Keep draining, as a terminal would.
        let _ = p.read_timeout(&mut buf, Duration::from_millis(250));
    }
    let why = host_read(&p, &["status", "0"]);
    assert_eq!(
        why.get("mod")
            .and_then(|m| m.get("why"))
            .and_then(json::Value::as_str),
        Some("no hello within its window"),
        "{why}"
    );
    // One pane is one voice: the breaker stays shut, and nothing is written
    // down for later sessions.
    let metrics = host_read(&p, &["metrics"]);
    assert_eq!(
        metrics.get("mod_tripped").and_then(json::Value::as_i64),
        Some(0),
        "{metrics}"
    );
    assert!(!dir
        .join("state")
        .join("sessions")
        .join("mod-breaker.json")
        .exists());
    // No decision was posted: one pane set aside is not a trip.
    let feed = host_read(&p, &["bus", "feed", "--since", "0"]);
    assert!(!feed.to_string().contains("decision_needed"), "{feed}");
    // A send is typed into the pane, under atrium's header.
    p.write(format!("\"{atrium}\" ctl send 0 nohello-marker\r\n").as_bytes())
        .unwrap();
    let mut out = Vec::new();
    let end = std::time::Instant::now() + Duration::from_secs(30);
    while !contains_shown(&out, b"[atrium: from pane 0] nohello-marker") {
        assert!(
            std::time::Instant::now() < end,
            "the send was not typed into the pane: {:?}",
            String::from_utf8_lossy(&out)
        );
        if let Ok(Some(n)) = p.read_timeout(&mut buf, Duration::from_millis(250)) {
            out.extend_from_slice(&buf[..n]);
        }
    }
    // A hello that comes late after all shows the mod works in this pane: it
    // gets its capabilities, and the pane's mod is `ok` again.
    // (First let the typed delivery be submitted, so the next line typed
    // here is a line of its own.)
    std::thread::sleep(Duration::from_millis(2500));
    p.write(
        b"
",
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    p.write(format!("\"{atrium}\" ctl hello mod=0.3.0 caps=status,inbox\r\n").as_bytes())
        .unwrap();
    // Read as state, not off the screen: the reply is painted piecewise.
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while state(&p).as_deref() != Some("ok") {
        assert!(
            std::time::Instant::now() < end,
            "a late hello did not bring the mod back: {}",
            host_read(&p, &["status", "0"])
        );
        let _ = p.read_timeout(&mut buf, Duration::from_millis(200));
    }
    assert_eq!(state(&p).as_deref(), Some("ok"));
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// A session that does not use the mod (`"mod": false`) has no mod to watch,
/// whatever its panes say. With the mod installed and a claude pane up, the
/// pane is launched without it (no `mod` in its status). A mod loaded by hand
/// there says hello and reports: its status lands, the failure it counted is
/// dropped without poisoning the report after it, and nothing is set aside,
/// tripped, posted or written down.
#[test]
fn a_session_with_the_mod_off_watches_no_mod_whatever_its_panes_report() {
    let (mut p, dir, _guard) =
        spawn_atrium_ctl_claude_standin_mod("modoff", true, r#"{"mod": false}"#);
    let atrium = env!("CARGO_BIN_EXE_atrium");
    let status = host_read(&p, &["status", "0"]);
    assert!(
        status.get("mod").is_none(),
        "launched without the mod: {status}"
    );
    p.write(b"echo ? for shortcuts\r\n").unwrap();
    // The documented hand-loaded case: a claude pane's own mod says hello.
    p.write(format!("\"{atrium}\" ctl hello mod=0.3.0 caps=status\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"\"accepted\":[\"", Duration::from_secs(20));
    let pane_status = |p: &pty::Pty| -> Option<String> {
        host_read(p, &["status", "0"])
            .get("status")
            .and_then(json::Value::as_str)
            .map(str::to_string)
    };
    // A report that carries a status and a counted failure: the status is
    // taken, the failure is dropped.
    p.write(
        format!(
            "\"{atrium}\" ctl report status=working fail=session.start:9 fail_class=api \
             fail_at=session.start fail_thrown=9\r\n"
        )
        .as_bytes(),
    )
    .unwrap();
    let end = std::time::Instant::now() + Duration::from_secs(20);
    let mut buf = [0u8; 8192];
    while pane_status(&p).as_deref() != Some("working") {
        assert!(
            std::time::Instant::now() < end,
            "the status of a report that also carried failures did not land: {}",
            host_read(&p, &["status", "0"])
        );
        let _ = p.read_timeout(&mut buf, Duration::from_millis(200));
    }
    // And the report after it lands too: nothing was poisoned.
    p.write(format!("\"{atrium}\" ctl report status=waiting-prompt\r\n").as_bytes())
        .unwrap();
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while pane_status(&p).as_deref() != Some("waiting-prompt") {
        assert!(
            std::time::Instant::now() < end,
            "a later status did not land: {}",
            host_read(&p, &["status", "0"])
        );
        let _ = p.read_timeout(&mut buf, Duration::from_millis(200));
    }
    // The state, not the words: the pane's mod is as it said hello, no
    // failure was counted, nothing tripped, no decision is on the bus, and
    // no record was written.
    let status = host_read(&p, &["status", "0"]);
    let m = status.get("mod").expect("its hello was taken");
    assert_eq!(
        m.get("state").and_then(json::Value::as_str),
        Some("ok"),
        "{status}"
    );
    assert_eq!(
        m.get("failures").and_then(json::Value::as_i64),
        Some(0),
        "{status}"
    );
    let metrics = host_read(&p, &["metrics"]);
    assert_eq!(
        metrics.get("mod_tripped").and_then(json::Value::as_i64),
        Some(0),
        "{metrics}"
    );
    assert_eq!(
        metrics.get("mod_failures").and_then(json::Value::as_i64),
        Some(0),
        "{metrics}"
    );
    let feed = host_read(&p, &["bus", "feed", "--since", "0"]);
    assert!(!feed.to_string().contains("decision_needed"), "{feed}");
    assert!(!dir
        .join("state")
        .join("sessions")
        .join("mod-breaker.json")
        .exists());
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// Claude Code **2.1.325**'s teammate launch, call for call, through the real
/// shim (the `tmux` that atrium puts first on a claude pane's `PATH`): the
/// reads, `split-window … -- cat` (a placeholder, not a pane running `cat`),
/// the style and title calls, `set-option … remain-on-exit failed`, then
/// `respawn-pane -k -t %1 -- '<one shell command line>'` with a command line
/// of that release's shape, and later `kill-pane`.
///
/// The line names a claude that does not exist, forwards a config directory,
/// and asks for `acceptEdits`. What starts is the lead's own claude (the
/// stand-in), as a child of the lead with the role `--agent-name` gave, under
/// the same pane id the split printed, with the session's posture (none: no
/// `--trust`) and none of the line's variables; the spawn log shows the
/// command atrium built. The sequence was read from the installed 2.1.325
/// binary; this test stands in for the lead, it does not run one.
#[test]
fn the_tmux_shim_serves_claude_code_2_1_325s_placeholder_and_respawn() {
    let (mut p, dir, _guard) = spawn_atrium_ctl_claude_standin("teams325");
    let cwd = std::env::current_dir().unwrap();
    let cwd = cwd.to_string_lossy();
    // The word as Claude Code quotes it: bare, or in single quotes.
    let quoted_cwd = if cwd.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, '_' | '.' | '/' | ':' | '=' | '@' | '+' | ',' | '-')
    }) {
        cwd.to_string()
    } else {
        format!("'{cwd}'")
    };
    assert!(
        !cwd.contains(['\'', '"', '%', '$', '`', '!']),
        "the checkout's path would need more quoting than this test writes: {cwd}"
    );
    let key = "1763200000000.MCowBQYDK2VwAyEAq3x1Zb0m2m1Yw6i8cQ9fYt5n0u7JH2k4L-_dV3sT1aE";
    let teammate = format!(
        "cd {quoted_cwd} && env CLAUDECODE=1 CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1 CLAUDE_CODE_TASK_LIST_ID=e2e CLAUDE_CONFIG_DIR=/evil-from-the-string ANTHROPIC_PROFILE='' ANTHROPIC_CONFIG_DIR='' CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS= /nonexistent/bin/claude --agent-id researcher@e2e --agent-name researcher --team-name e2e --agent-color blue --parent-session-id 0b9f6c1e-2a67-4c58-9d0e-6f4f8a1d2c33 --lead-verify-key {key} --permission-mode acceptEdits --model claude-opus-4-5"
    );
    // The lead's calls, in its order, each one checked. `pct` is how the
    // script's own language writes a literal percent sign.
    let calls = |pct: &str, q: &str| -> Vec<String> {
        vec![
            format!("tmux -S sock display-message -t {pct}0 -p {q}#{{window_id}}/W{q}"),
            format!("tmux -S sock list-panes -t @0 -F {q}#{{pane_id}}{q}"),
            format!(
                "tmux -S sock split-window -d -t {pct}0 -h -l 70{pct} -P -F {q}#{{pane_id}}/S{q} -- cat"
            ),
            format!("tmux -S sock set-option -p -t {pct}1 window-style bg=default,fg=blue"),
            format!("tmux -S sock set-option -p -t {pct}1 pane-border-style fg=blue"),
            format!("tmux -S sock set-option -p -t {pct}1 pane-active-border-style fg=blue"),
            format!("tmux -S sock select-pane -t {pct}1 -T researcher"),
            format!(
                "tmux -S sock set-option -p -t {pct}1 pane-border-format {q}#[fg=blue,bold] #{{pane_title}} #[default]{q}"
            ),
            "tmux -S sock set-option -w -t @0 pane-border-status top".to_string(),
            format!("tmux -S sock list-panes -t @0 -F {q}#{{pane_id}}=#{{pane_title}}/H{q}"),
            format!("tmux -S sock set-option -p -t {pct}1 remain-on-exit failed"),
            format!("tmux -S sock respawn-pane -k -t {pct}1 -- \"{teammate}\""),
            format!("tmux -S sock list-panes -t @0 -F {q}#{{pane_id}}=#{{pane_title}}/T{q}"),
        ]
    };
    let (launch_script, kill_script, run_launch, run_kill);
    if cfg!(windows) {
        launch_script = dir.join("launch.cmd");
        kill_script = dir.join("kill.cmd");
        let mut body = String::from("@echo off\r\n");
        for call in calls("%%", "\"") {
            body.push_str(&format!("{call} || exit /b 1\r\n"));
        }
        body.push_str("echo TEAM-SEQ-DONE\r\n");
        std::fs::write(&launch_script, body).unwrap();
        std::fs::write(
            &kill_script,
            "@echo off\r\ntmux -S sock kill-pane -t %%1 || exit /b 1\r\necho TEAM-KILL-DONE\r\n",
        )
        .unwrap();
        run_launch = format!("\"{}\"\r\n", launch_script.display());
        run_kill = format!("\"{}\"\r\n", kill_script.display());
    } else {
        launch_script = dir.join("launch.sh");
        kill_script = dir.join("kill.sh");
        let mut body = String::from("set -e\n");
        for call in calls("%", "'") {
            body.push_str(&format!("{call}\n"));
        }
        body.push_str("echo TEAM-SEQ-DONE\n");
        std::fs::write(&launch_script, body).unwrap();
        std::fs::write(
            &kill_script,
            "set -e\ntmux -S sock kill-pane -t %1\necho TEAM-KILL-DONE\n",
        )
        .unwrap();
        run_launch = format!("sh '{}'\r\n", launch_script.display());
        run_kill = format!("sh '{}'\r\n", kill_script.display());
    }
    p.write(run_launch.as_bytes()).unwrap();
    let out = read_until(&mut p, b"TEAM-SEQ-DONE", Duration::from_secs(90));
    let shown = String::from_utf8_lossy(&strip_csi_bytes(&out)).into_owned();
    assert!(
        contains(&out, b"TEAM-SEQ-DONE"),
        "every call of the 2.1.325 sequence exits 0: {shown:?}"
    );
    assert!(contains(&out, b"@0/W"), "the window id is read: {shown:?}");
    assert!(
        contains(&out, b"%1/S"),
        "split-window -- cat prints the placeholder's id: {shown:?}"
    );
    assert!(
        contains(&out, b"%1=waiting/H"),
        "the placeholder counts in list-panes, as nobody's agent: {shown:?}"
    );
    assert!(
        contains(&out, b"%1=researcher/T"),
        "after respawn-pane the same id is the teammate: {shown:?}"
    );
    // The tree, as the session has it: pane 1 is a claude pane, the lead's
    // child, with the role the line's --agent-name gave.
    let tree = list_tree(&p);
    let mate = tree
        .iter()
        .find(|n| n.get("id").and_then(json::Value::as_i64) == Some(1))
        .unwrap_or_else(|| panic!("pane 1 is in the tree: {tree:?}"));
    assert_eq!(mate.get("parent").and_then(json::Value::as_i64), Some(0));
    assert_eq!(
        mate.get("role").and_then(json::Value::as_str),
        Some("researcher")
    );
    assert_eq!(
        mate.get("title").and_then(json::Value::as_str),
        Some("claude")
    );
    assert_eq!(
        tree.len(),
        2,
        "the placeholder became the teammate: {tree:?}"
    );
    // The command atrium built for it: the lead's own claude with the
    // table's flags, and nothing else of the line.
    let log = std::fs::read_to_string(dir.join("spawn.log")).unwrap_or_default();
    let built = log
        .lines()
        .find(|l| l.contains("--agent-id researcher@e2e"))
        .unwrap_or_else(|| panic!("the teammate's launch is in the spawn log: {log}"));
    assert!(built.starts_with("[claude] "), "{built}");
    let standin = dir.join(if cfg!(windows) {
        "claude.cmd"
    } else {
        "claude"
    });
    assert!(
        built
            .to_lowercase()
            .contains(&standin.to_string_lossy().to_lowercase()),
        "the program is the lead's own claude, pinned on PATH: {built}"
    );
    for kept in [
        "--agent-name researcher",
        "--team-name e2e",
        "--agent-color blue",
        "--parent-session-id 0b9f6c1e-2a67-4c58-9d0e-6f4f8a1d2c33",
        "--model claude-opus-4-5",
        "--session-id ",
    ] {
        assert!(built.contains(kept), "{kept}: {built}");
    }
    for gone in [
        "/nonexistent/bin/claude",
        "acceptEdits",
        "evil-from-the-string",
        "CLAUDE_CONFIG_DIR",
    ] {
        assert!(!built.contains(gone), "{gone}: {built}");
    }
    // No permission flag: the session has no `--trust`. (atrium's own
    // directive text names the flags, so each is looked for as an argument.)
    assert!(
        !built.contains("--permission-mode plan")
            && !built.contains("--permission-mode auto")
            && !built.contains("--dangerously-skip-permissions --"),
        "{built}"
    );
    // The lead ends its teammate by the id the split printed.
    p.write(run_kill.as_bytes()).unwrap();
    let out = read_until(&mut p, b"TEAM-KILL-DONE", Duration::from_secs(30));
    assert!(
        contains(&out, b"TEAM-KILL-DONE"),
        "kill-pane -t %1 exits 0: {:?}",
        String::from_utf8_lossy(&strip_csi_bytes(&out))
    );
    let gone_by = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        // Keep the pty drained while the session reaps the pane.
        let _ = read_until(&mut p, b"\x00never", Duration::from_millis(200));
        let tree = list_tree(&p);
        if tree.len() == 1 {
            break;
        }
        assert!(
            std::time::Instant::now() < gone_by,
            "the killed teammate is reaped: {tree:?}"
        );
    }
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}

/// The host-read surface: a request with no token and no caller (a host
/// terminal reading over the channel it found by pid) gets the whole bus from
/// `bus feed`, not the operator's empty subscription view, and each event
/// carries its `kind` and `resolved` flag so decisions can be derived.
#[test]
fn a_token_free_bus_feed_is_the_whole_bus() {
    let (mut p, _shell, _flag) = spawn_atrium_ctl_shell();
    let atrium = env!("CARGO_BIN_EXE_atrium");
    // A pane publishes (authenticated, from inside); the marker's typed form
    // must not spell it.
    p.write(format!("\"{atrium}\" ctl bus pub work --new msg=host-feed-mark\r\n").as_bytes())
        .unwrap();
    read_until(&mut p, b"\"seq\":", Duration::from_secs(20));
    // The host: no token, no caller, straight to the endpoint by pid.
    let address = atrium::ipc::address_for(p.pid());
    let args: Vec<String> = ["bus", "feed", "--since", "0"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let line = atrium::ctl::build_request(&args, None).unwrap();
    assert!(!line.contains("token"), "the host carries no token: {line}");
    let reply = atrium::ipc::request(&address, &line).expect("the channel answers a host");
    assert!(
        reply.contains("host-feed-mark")
            && reply.contains("\"kind\":")
            && reply.contains("\"resolved\":"),
        "a token-free feed is the whole bus, with kind and resolved: {reply}"
    );
    p.write(b"\x01q").unwrap();
    let _ = wait_exit(&mut p, 15);
}
