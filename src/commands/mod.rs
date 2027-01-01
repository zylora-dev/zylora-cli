pub mod agent;
pub mod api;
pub mod auth;
pub mod billing;
pub mod deploy;
pub mod deployments;
pub mod doctor;
pub mod functions;
pub mod gpus;
pub mod init;
pub mod instances;
pub mod invoke;
pub mod jobs;
pub mod metrics;
pub mod models;
pub mod publish;
pub mod registry;
pub mod reservations;
pub mod runs;
pub mod secrets;
pub mod templates;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::output::OutputFormat;

fn help_styles() -> clap::builder::Styles {
    use clap::builder::styling::{AnsiColor, Effects, Styles};
    Styles::styled()
        .header(AnsiColor::Cyan.on_default() | Effects::BOLD)
        .usage(AnsiColor::Cyan.on_default() | Effects::BOLD)
        .literal(AnsiColor::Green.on_default() | Effects::BOLD)
        .placeholder(AnsiColor::Yellow.on_default())
}

/// Zylora GPU platform CLI.
///
/// Deploy serverless GPU functions, push models, manage your account.
/// Docs: https://docs.zylora.dev/cli
#[derive(Debug, Parser)]
#[command(
    name = "zy",
    version,
    about = "zy, the Zylora CLI: run Python and containers on serverless GPUs",
    long_about = None,
    propagate_version = true,
    styles = help_styles(),
    after_help = "Get started: zy login, then zy init --template hello, then zy deploy.\nDocs: https://docs.zylora.dev   For AI agents: zy agent"
)]
pub struct Cli {
    /// Disable colored output (or set NO_COLOR=1).
    #[arg(long, global = true)]
    pub no_color: bool,

    /// Output format.
    #[arg(long, global = true, default_value = "table")]
    pub output: OutputFormat,

    /// Skip confirmation prompts (for CI/CD).
    #[arg(long, short = 'y', global = true)]
    pub yes: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Authenticate with Zylora (browser-based OAuth).
    Login,

    /// Remove stored authentication token.
    Logout,

    /// Show current user, organization, and plan.
    Whoami,

    /// Check your login, project file and plan limits before deploying.
    Doctor,

    /// Initialize a new Zylora project in the current directory.
    Init(init::InitArgs),

    /// Browse built-in project templates.
    #[command(subcommand)]
    Templates(templates::TemplatesCommand),

    /// Deploy the current project to Zylora.
    Deploy(deploy::DeployArgs),

    /// Invoke a deployed function.
    Invoke(invoke::InvokeArgs),

    /// Tail function invocation logs.
    Logs(invoke::LogsArgs),

    /// Function management commands.
    #[command(subcommand)]
    Functions(functions::FunctionsCommand),

    /// Model management commands.
    #[command(subcommand)]
    Models(models::ModelsCommand),

    /// Deployment history and rollback.
    #[command(subcommand)]
    Deployments(deployments::DeploymentsCommand),

    /// Billing, credits, and usage.
    #[command(subcommand)]
    Billing(billing::BillingCommand),

    /// Publish a function as an API, and call published APIs.
    #[command(subcommand)]
    Publish(publish::PublishCommand),

    /// Reserved GPUs.
    #[command(subcommand)]
    Reservations(reservations::ReservationsCommand),

    /// Saved logins for private container registries.
    #[command(subcommand)]
    Registry(registry::RegistryCommand),

    /// Secret management.
    #[command(subcommand)]
    Secrets(secrets::SecretsCommand),

    /// Show function metrics.
    Metrics(metrics::MetricsArgs),

    /// Serve Zylora to an AI agent over the Model Context Protocol (stdin and stdout).
    Mcp {
        /// Offer only tools that read: no calling, deploying or writing files.
        #[arg(long)]
        read_only: bool,
    },

    /// List GPU types with prices and availability.
    Gpus,

    /// Show the GPUs your functions are running on right now.
    Instances,

    /// Check async runs started with `zy invoke --async`.
    #[command(subcommand)]
    Jobs(jobs::JobsCommand),

    /// Print a guide for AI coding agents: auth, JSON output, exit codes, common flows.
    Agent,

    /// Print a shell completion script (bash, zsh, fish, powershell, elvish).
    Completions {
        /// Your shell.
        shell: clap_complete::Shell,
    },

    /// Make one authenticated API request and print the JSON (for scripts and agents).
    Api(api::ApiArgs),

    /// Print current auth token (for CI/CD piping).
    #[command(name = "auth")]
    Auth(auth::AuthArgs),
}

impl Cli {
    pub async fn execute(self) -> Result<()> {
        let format = self.output;
        let yes = self.yes;

        match self.command {
            Command::Login => auth::login().await,
            Command::Logout => auth::logout(format),
            Command::Whoami => auth::whoami(format).await,
            Command::Doctor => doctor::run(format).await,
            Command::Init(args) => init::run(args, format).await,
            Command::Templates(cmd) => templates::run(cmd, format),
            Command::Deploy(args) => deploy::run(args, format).await,
            Command::Invoke(args) => invoke::run(args, format).await,
            Command::Logs(args) => invoke::logs(args, format).await,
            Command::Functions(cmd) => functions::run(cmd, format, yes).await,
            Command::Models(cmd) => models::run(cmd, format, yes).await,
            Command::Deployments(cmd) => deployments::run(cmd, format).await,
            Command::Billing(cmd) => billing::run(cmd, format).await,
            Command::Publish(cmd) => publish::run(cmd, format, yes).await,
            Command::Reservations(cmd) => reservations::run(cmd, format, yes).await,
            Command::Registry(cmd) => registry::run(cmd, format, yes).await,
            Command::Secrets(cmd) => secrets::run(cmd, format, yes).await,
            Command::Metrics(args) => metrics::run(args, format).await,
            Command::Gpus => gpus::run(format).await,
            Command::Instances => instances::run(format).await,
            Command::Jobs(cmd) => jobs::run(cmd, format).await,
            Command::Agent => {
                agent::run();
                Ok(())
            }
            Command::Completions { shell } => {
                use clap::CommandFactory;
                // Build it in memory first: writing straight to a closed pipe would panic.
                let mut script = Vec::new();
                clap_complete::generate(shell, &mut Cli::command(), "zy", &mut script);
                use std::io::Write;
                let _ = std::io::stdout().write_all(&script);
                Ok(())
            }
            Command::Api(args) => api::run(args, format).await,
            Command::Auth(args) => auth::token(args),
            Command::Mcp { read_only } => crate::mcp::serve(read_only).await,
        }
    }
}
