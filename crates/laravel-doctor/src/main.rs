use std::io::{self, ErrorKind, Write};
use std::process::ExitCode;

use clap::{builder::NonEmptyStringValueParser, Parser};
use laravel_doctor::check_route;

#[derive(Parser)]
#[command(
    name = "cargo-laravel-doctor",
    bin_name = "cargo laravel-doctor",
    version,
    about
)]
enum Cli {
    #[command(about = "Check one or more Laravel Rust route patterns")]
    Check {
        #[arg(required = true, value_name = "PATTERN", value_parser = NonEmptyStringValueParser::new())]
        patterns: Vec<String>,
    },
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().collect::<Vec<_>>();
    if args.get(1).is_some_and(|arg| arg == "laravel-doctor") {
        args.remove(1);
    }
    let Cli::Check { patterns } = Cli::parse_from(args);
    let mut report = String::new();
    for finding in patterns.iter().filter_map(|pattern| check_route(pattern)) {
        report.push_str(&format!("{}: {}\n", finding.id, finding.message));
        for help in finding.help {
            report.push_str(&format!("  help: {help}\n"));
        }
    }
    match io::stdout().write_all(report.as_bytes()) {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => {
            let _ = writeln!(io::stderr(), "error: failed to write to stdout: {error}");
            ExitCode::from(4)
        }
        _ if report.is_empty() => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
