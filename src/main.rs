use clap::{CommandFactory, FromArgMatches};
use humus::cli::Cli;
use humus::commands::run;
use rhizome::output::{ErrorCode, ExitCode, emit_failure};

fn main() -> std::process::ExitCode {
    let cmd = Cli::command()
        .mut_arg("robot", |a| a.global(true))
        .mut_arg("format", |a| a.global(true))
        .mut_arg("quiet", |a| a.global(true));
    let matches = cmd.get_matches();
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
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
