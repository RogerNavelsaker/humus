use clap::{CommandFactory, FromArgMatches};
use humus::cli::Cli;
use humus::commands::run;
use rhizome::output::{Envelope, OutputMode};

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
            let mode = output.resolve();
            match mode {
                OutputMode::Table => {
                    if !output.quiet {
                        eprintln!("error: {}", err.message);
                    }
                }
                OutputMode::Json | OutputMode::Robot | OutputMode::Toon => {
                    let env: Envelope<()> = Envelope::failure(err.err_name, &err.message);
                    if let Ok(s) = env.serialize(mode) {
                        eprintln!("{s}");
                    } else {
                        eprintln!("error: {}", err.message);
                    }
                }
            }
            err.code.into()
        }
    }
}
