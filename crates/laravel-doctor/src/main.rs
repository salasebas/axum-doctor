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
    let mut status = ExitCode::SUCCESS;
    for pattern in patterns {
        if let Some(finding) = check_route(&pattern) {
            println!("{}: {}", finding.id, finding.message);
            for help in finding.help {
                println!("  help: {help}");
            }
            status = ExitCode::FAILURE;
        }
    }
    status
}
