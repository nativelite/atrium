//! `atrium cost`: what claude sessions spent, from their transcripts.

use crate::*;

/// `atrium cost FILE... [--json]`. Every file is read before anything is
/// printed, so a report is never of only some of them.
pub(crate) fn cost_cmd(args: &[String]) -> ExitCode {
    use atrium::cost;
    if args.iter().any(|a| atrium::help::wants(a)) {
        print!("{}", atrium::help::COST);
        return ExitCode::SUCCESS;
    }
    let mut json = false;
    let mut files = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            flag if flag.starts_with('-') => {
                eprint!("atrium cost: unknown flag {flag:?}\n{}", atrium::help::COST);
                return ExitCode::FAILURE;
            }
            file => files.push(file),
        }
    }
    if files.is_empty() {
        eprint!("atrium cost: no transcript named\n{}", atrium::help::COST);
        return ExitCode::FAILURE;
    }
    let mut sessions = Vec::new();
    for file in files {
        match std::fs::read(file) {
            Ok(bytes) => sessions.push(cost::read_transcript(
                file,
                &String::from_utf8_lossy(&bytes),
            )),
            Err(e) => {
                eprintln!("atrium cost: cannot read {file}: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    if json {
        println!("{}", cost::to_json(&sessions));
    } else {
        print!("{}", cost::table(&sessions));
    }
    ExitCode::SUCCESS
}
