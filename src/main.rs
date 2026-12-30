use anyhow::Result;
use clap::Parser;
use clap::error::ErrorKind;
use commands::Cli;

use crate::output::OutputFormat;

mod bundle;
mod client;
mod commands;
mod config;
mod contract;
mod error;
mod mcp;
mod output;
mod project;
mod style;
mod templates;

#[tokio::main]
async fn main() {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => usage_error(&error),
    };

    let format = cli.output;
    if let Err(e) = run(cli).await {
        contract::report(&e, format);
        std::process::exit(i32::from(contract::exit_code(&e)));
    }
}

/// The format asked for on a command line that did not parse.
fn requested_format(args: &[String]) -> OutputFormat {
    let value = args.iter().enumerate().find_map(|(at, arg)| {
        arg.strip_prefix("--output=").or_else(|| {
            (arg == "--output")
                .then(|| args.get(at + 1))?
                .map(String::as_str)
        })
    });
    match value {
        Some("json") => OutputFormat::Json,
        Some("yaml") => OutputFormat::Yaml,
        _ => OutputFormat::Table,
    }
}

/// A mistake in the command line, as data when a script asked for data.
fn usage_error(error: &clap::Error) -> ! {
    let args: Vec<String> = std::env::args().collect();
    let format = requested_format(&args);
    let help = matches!(
        error.kind(),
        ErrorKind::DisplayHelp
            | ErrorKind::DisplayVersion
            | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
    );
    if help || format == OutputFormat::Table {
        error.exit();
    }
    let text = error.render().to_string();
    let message = text.trim().trim_start_matches("error: ").to_string();
    contract::report(&error::CliError::Usage(message).into(), format);
    std::process::exit(i32::from(contract::USAGE));
}

async fn run(cli: Cli) -> Result<()> {
    // Respect NO_COLOR env var and --no-color flag
    if cli.no_color || std::env::var("NO_COLOR").is_ok() {
        console::set_colors_enabled(false);
        console::set_colors_enabled_stderr(false);
    }

    cli.execute().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_format_is_found_on_a_bad_command_line() {
        let args = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        assert!(requested_format(&args("zy --output json nope")) == OutputFormat::Json);
        assert!(requested_format(&args("zy nope --output=yaml")) == OutputFormat::Yaml);
        assert!(requested_format(&args("zy nope")) == OutputFormat::Table);
    }
}
