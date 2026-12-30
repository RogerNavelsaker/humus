use clap::{CommandFactory, FromArgMatches};
use humus::cli::Cli;
use humus::commands::run;
use rhizome::output::{ErrorCode, ExitCode, OutputMode, emit_failure};

fn detect_output_flags() -> (OutputMode, bool) {
    let mut mode = OutputMode::Table;
    let mut quiet = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--robot" {
            mode = OutputMode::Robot;
        } else if arg == "--quiet" || arg == "-q" {
            quiet = true;
        } else if arg == "--format" || arg == "-f" {
            if let Some(val) = args.next() {
                match val.as_str() {
                    "json" => mode = OutputMode::Json,
                    "robot" => mode = OutputMode::Robot,
                    "toon" => mode = OutputMode::Toon,
                    "table" => mode = OutputMode::Table,
                    _ => {}
                }
            }
        } else if let Some(val) = arg.strip_prefix("--format=") {
            match val {
                "json" => mode = OutputMode::Json,
                "robot" => mode = OutputMode::Robot,
                "toon" => mode = OutputMode::Toon,
                "table" => mode = OutputMode::Table,
                _ => {}
            }
        }
    }
    (mode, quiet)
}

fn main() -> std::process::ExitCode {
    let cmd = Cli::command()
        .mut_arg("robot", |a| a.global(true))
        .mut_arg("format", |a| a.global(true))
        .mut_arg("quiet", |a| a.global(true));
    let matches = match cmd.try_get_matches() {
        Ok(m) => m,
        Err(e) => {
            if matches!(
                e.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) {
                let _ = e.print();
                return std::process::ExitCode::SUCCESS;
            }
            let (mode, quiet) = detect_output_flags();
            if emit_failure(mode, ErrorCode::Usage, &e.to_string(), quiet).is_err() {
                eprintln!("error: {e}");
            }
            return ExitCode::Usage.into();
        }
    };
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(c) => c,
        Err(e) => {
            let (mode, quiet) = detect_output_flags();
            if emit_failure(mode, ErrorCode::Usage, &e.to_string(), quiet).is_err() {
                eprintln!("error: {e}");
            }
            return ExitCode::Usage.into();
        }
    };
    let output = cli.output.clone();

    match run(cli.command, &output) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            let err_code = match err.code {
                ExitCode::Usage => ErrorCode::Usage,
                ExitCode::NotFound => ErrorCode::NotFound,
                ExitCode::Conflict => ErrorCode::Conflict,
                ExitCode::General => ErrorCode::General,
                _ => ErrorCode::CommandFailed,
            };
            if emit_failure(output.resolve(), err_code, &err.message, output.quiet).is_err() {
                eprintln!("error: {}", err.message);
            }
            err.code.into()
        }
    }
}
