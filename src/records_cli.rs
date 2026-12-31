//! `atrium records`: what this project's fleets finished, by kind and model.

use crate::*;

/// `atrium records [--json | --path]`.
pub(crate) fn records_cmd(args: &[String]) -> ExitCode {
    use atrium::records::report;
    if args.iter().any(|a| atrium::help::wants(a)) {
        print!("{}", atrium::help::RECORDS);
        return ExitCode::SUCCESS;
    }
    let how = match args {
        [] => "",
        [one] if one == "--json" || one == "--path" => one.as_str(),
        _ => {
            eprint!(
                "atrium records: unknown argument\n{}",
                atrium::help::RECORDS
            );
            return ExitCode::FAILURE;
        }
    };
    let Some(file) = run_loop::records_file() else {
        eprintln!("atrium records: no state folder here (set ATRIUM_STATE_DIR)");
        return ExitCode::FAILURE;
    };
    if how == "--path" {
        println!("{}", file.display());
        return ExitCode::SUCCESS;
    }
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            eprintln!("atrium records: cannot read {}: {e}", file.display());
            return ExitCode::FAILURE;
        }
    };
    let records = report::read(&String::from_utf8_lossy(&bytes));
    if records.bad > 0 {
        let bad = records.bad;
        eprintln!("atrium records: {bad} line(s) could not be read and are left out");
    }
    if how == "--json" {
        print!("{}", report::to_jsonl(&records.rows));
    } else if records.rows.is_empty() && records.rest.is_empty() {
        println!(
            "atrium records: none for this project yet. A fleet with \"record\": true writes one \
             each time an agent finishes a board item"
        );
    } else {
        print!("{}", report::table(&records));
    }
    ExitCode::SUCCESS
}
