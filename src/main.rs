use anyhow::Result;
use clap::Parser;
use commands::Cli;

mod client;
mod commands;
mod config;
mod contract;
mod error;
mod mcp;
mod output;
mod style;
mod templates;

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    let format = cli.output;
    if let Err(e) = run(cli).await {
        contract::report(&e, format);
        std::process::exit(i32::from(contract::exit_code(&e)));
    }
}

async fn run(cli: Cli) -> Result<()> {
    // Respect NO_COLOR env var and --no-color flag
    if cli.no_color || std::env::var("NO_COLOR").is_ok() {
        console::set_colors_enabled(false);
        console::set_colors_enabled_stderr(false);
    }

    cli.execute().await
}
