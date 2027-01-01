//! Test-only, and in every test binary: the environment as it is outside atrium.
//!
//! An agent that works on atrium in a pane runs these tests there, and a pane's
//! `ATRIUM_PANE`, `ATRIUM_CTL`, `ATRIUM_MOD` and the rest reach the tests and
//! every atrium they start: teammates were opened in the hosting session, and
//! state looked for in its folder. So they are taken out before the first test,
//! and before there is a second thread that could be reading them. What is set
//! for the tests themselves stays.

/// Runs before `main`, which libtest writes and no test can add to.
#[used]
#[cfg_attr(target_vendor = "apple", link_section = "__DATA,__mod_init_func")]
#[cfg_attr(windows, link_section = ".CRT$XCU")]
#[cfg_attr(
    not(any(target_vendor = "apple", windows)),
    link_section = ".init_array"
)]
static BEFORE_MAIN: extern "C" fn() = plain;

extern "C" fn plain() {
    for (name, _) in std::env::vars_os() {
        let set_by_atrium = name.to_str().is_some_and(|n| {
            n.starts_with("ATRIUM_")
                && !n.starts_with("ATRIUM_TEST_")
                && !n.starts_with("ATRIUM_SOAK_")
        });
        if set_by_atrium {
            std::env::remove_var(name);
        }
    }
    // What `.cargo/config.toml` sets, which gives way to what a pane has.
    let target = concat!(env!("CARGO_MANIFEST_DIR"), "/target");
    std::env::set_var("ATRIUM_STATE_DIR", format!("{target}/test-state"));
    std::env::set_var("ATRIUM_MOD", format!("{target}/test-mod"));
    std::env::set_var("ATRIUM_RESUME_OFFER", "0");
    // The prompt the tests wait for, which for root would be `# `.
    #[cfg(unix)]
    std::env::set_var("PS1", "$ ");
}

#[test]
fn no_variable_of_a_hosting_atrium_reaches_a_test() {
    // Another test may have set one for itself; these none does.
    for name in ["ATRIUM_BIN", "ATRIUM_ROLE"] {
        assert_eq!(std::env::var_os(name), None, "{name}");
    }
}
