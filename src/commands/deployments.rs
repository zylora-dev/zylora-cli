use anyhow::{Context, Result};
use clap::Subcommand;
use serde::Deserialize;

use crate::client::{ApiClient, segment};
use crate::config;
use crate::output::OutputFormat;
use crate::style;

pub const NO_BUILD_OUTPUT: &str = "No build output. Function deploys have no build step: \
packages are installed when an instance starts. What a run printed: zy logs <function> --run <id>";

#[derive(Debug, Subcommand)]
pub enum DeploymentsCommand {
    /// List deployment history for a function.
    List {
        /// Function name.
        function: String,
    },

    /// View build logs for a specific deployment.
    Logs {
        /// Deployment ID.
        deployment_id: String,
    },

    /// Rollback a function to a previous deployment.
    Rollback {
        /// Function name.
        function: String,

        /// Target version number to rollback to.
        #[arg(long)]
        to: u32,
    },
}

#[derive(Debug, Deserialize)]
struct ApiDeployment {
    id: String,
    version: u32,
    status: String,
    #[serde(default)]
    traffic_percentage: u32,
    #[serde(default)]
    created_at: String,
}

#[derive(tabled::Tabled)]
struct DeploymentRow {
    #[tabled(rename = "Version")]
    version: String,
    #[tabled(rename = "Status")]
    status: String,
    #[tabled(rename = "Traffic")]
    traffic: String,
    #[tabled(rename = "Created")]
    created: String,
    #[tabled(rename = "Deployment ID")]
    id: String,
}

impl From<&ApiDeployment> for DeploymentRow {
    fn from(d: &ApiDeployment) -> Self {
        Self {
            version: format!("v{}", d.version),
            status: style::status(&d.status),
            traffic: format!("{}%", d.traffic_percentage),
            created: style::ago(&d.created_at),
            id: d.id.clone(),
        }
    }
}

pub async fn run(cmd: DeploymentsCommand, format: OutputFormat) -> Result<()> {
    let token = config::require_token()?;
    let client = ApiClient::new(token)?;

    match cmd {
        DeploymentsCommand::List { function } => {
            segment(&function, "function name")?;
            let raw: Vec<serde_json::Value> = client
                .get_list(&format!("/v1/functions/{function}/deployments"))
                .await?;
            if format == OutputFormat::Table {
                let rows = raw
                    .iter()
                    .map(|v| {
                        serde_json::from_value::<ApiDeployment>(v.clone())
                            .map(|d| DeploymentRow::from(&d))
                    })
                    .collect::<Result<Vec<_>, _>>()
                    .context("Failed to parse response")?;
                crate::output::print_table(&rows);
            } else {
                crate::output::print_json(&serde_json::Value::Array(raw), format)?;
            }
        }

        DeploymentsCommand::Logs { deployment_id } => {
            segment(&deployment_id, "deployment id")?;
            let logs: serde_json::Value = client
                .get(&format!("/v1/deployments/{deployment_id}/logs"))
                .await?;

            match (
                format,
                logs["logs"].as_str().filter(|t| !t.trim().is_empty()),
            ) {
                (OutputFormat::Table, Some(text)) => println!("{text}"),
                (OutputFormat::Table, None) => println!("{}", style::dim(NO_BUILD_OUTPUT)),
                _ => crate::output::print_json(&logs, format)?,
            }
        }

        DeploymentsCommand::Rollback { function, to } => {
            segment(&function, "function name")?;
            let spinner = style::spinner();
            spinner.set_message(format!("Rolling back {function} to v{to}..."));

            let resp: serde_json::Value = client
                .post(
                    &format!("/v1/functions/{function}/rollback"),
                    &serde_json::json!({ "target_version": to }),
                )
                .await?;

            spinner.finish_and_clear();

            let new_deployment = resp["deployment_id"].as_str().unwrap_or("?");
            crate::output::done(
                format,
                &format!("Rolled back {function} to v{to} (deployment: {new_deployment})"),
                serde_json::json!({
                    "function": function,
                    "version": to,
                    "deployment_id": new_deployment,
                }),
            )?;
        }
    }

    Ok(())
}
