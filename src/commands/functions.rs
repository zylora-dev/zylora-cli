use anyhow::{Context, Result};
use clap::Subcommand;
use serde::{Deserialize, Serialize};

use crate::client::{ApiClient, segment};
use crate::config;
use crate::output::OutputFormat;
use crate::style;

#[derive(Debug, Subcommand)]
pub enum FunctionsCommand {
    /// List all functions.
    List,

    /// Show function details.
    Info {
        /// Function name or ID.
        name: String,
    },

    /// Show or choose where a function runs (paid plans or purchased credit).
    Region {
        /// Function name or ID.
        name: String,

        /// auto, a continent (us, eu, asia) or a country (usa, ca, cz, fr, is, nl, no, ro, se, au,
        /// in, jp). Leave out to show the current setting.
        #[arg(long, value_parser = [
            "auto", "us", "eu", "asia", "usa", "ca", "cz", "fr", "is", "nl", "no", "ro", "se",
            "au", "in", "jp",
        ])]
        set: Option<String>,

        /// prefer: use the region first, then anywhere. only: never leave it.
        #[arg(long, value_parser = ["prefer", "only"], requires = "set")]
        mode: Option<String>,
    },

    /// Delete a function (soft delete).
    Delete {
        /// Function name or ID.
        name: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RegionSetting {
    pub region: String,
    pub region_mode: String,
    pub can_choose: bool,
}

impl std::fmt::Display for RegionSetting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "Region:     {}", self.region)?;
        writeln!(f, "Mode:       {}", self.region_mode)?;
        if !self.can_choose {
            writeln!(
                f,
                "Choosing a region needs a paid plan or purchased credit."
            )?;
        }
        Ok(())
    }
}

/// A function as the API returns it. Only what the CLI shows; everything else is ignored.
#[derive(Debug, Deserialize)]
struct ApiFunction {
    id: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    gpu_type: String,
    #[serde(default = "one")]
    gpu_count: u32,
    runtime: String,
    entry_point: String,
    min_instances: u32,
    max_instances: u32,
    timeout_seconds: u32,
    #[serde(default)]
    active_deployment_id: Option<String>,
    created_at: String,
    updated_at: String,
    #[serde(default)]
    activity: Activity,
}

fn one() -> u32 {
    1
}

#[derive(Debug, Default, Deserialize)]
struct Activity {
    #[serde(default)]
    instances_up: u32,
    #[serde(default)]
    in_flight: u32,
    #[serde(default)]
    runs_24h: u64,
    #[serde(default)]
    errors_24h: u64,
    #[serde(default)]
    cost_cents_24h: i64,
    #[serde(default)]
    last_deployment_status: Option<String>,
}

impl ApiFunction {
    /// The same words the dashboard uses.
    fn state(&self) -> &'static str {
        let last = self
            .activity
            .last_deployment_status
            .as_deref()
            .unwrap_or("");
        let deploying = matches!(last, "pending" | "building" | "deploying" | "starting");
        if self.active_deployment_id.is_none() {
            return if deploying {
                "Deploying"
            } else if last == "failed" {
                "Deploy failed"
            } else {
                "Not deployed"
            };
        }
        if self.activity.in_flight > 0 {
            "Running"
        } else if self.activity.instances_up > 0 {
            "Ready"
        } else {
            "Scaled to zero"
        }
    }
}

#[derive(tabled::Tabled)]
struct FunctionRow {
    #[tabled(rename = "Name")]
    name: String,
    #[tabled(rename = "Status")]
    status: String,
    #[tabled(rename = "GPU")]
    gpu: String,
    #[tabled(rename = "Instances")]
    instances: String,
    #[tabled(rename = "Runs 24h")]
    runs: u64,
    #[tabled(rename = "Errors 24h")]
    errors: u64,
    #[tabled(rename = "Cost 24h")]
    cost: String,
}

impl From<&ApiFunction> for FunctionRow {
    fn from(f: &ApiFunction) -> Self {
        Self {
            name: f.name.clone(),
            status: style::status(f.state()),
            gpu: format!("{} x{}", f.gpu_type.to_uppercase(), f.gpu_count),
            instances: format!("{} of {}", f.activity.instances_up, f.max_instances),
            runs: f.activity.runs_24h,
            errors: f.activity.errors_24h,
            cost: style::format_credits(f.activity.cost_cents_24h),
        }
    }
}

impl std::fmt::Display for ApiFunction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "Name:        {}", self.name)?;
        writeln!(f, "ID:          {}", self.id)?;
        writeln!(f, "Status:      {}", style::status(self.state()))?;
        if let Some(d) = self.description.as_deref().filter(|d| !d.is_empty()) {
            writeln!(f, "About:       {d}")?;
        }
        writeln!(
            f,
            "GPU:         {} x{}",
            self.gpu_type.to_uppercase(),
            self.gpu_count
        )?;
        writeln!(f, "Runtime:     {}", self.runtime)?;
        writeln!(f, "Entry point: {}", self.entry_point)?;
        writeln!(
            f,
            "Scaling:     {} to {} instances ({} up now)",
            self.min_instances, self.max_instances, self.activity.instances_up
        )?;
        writeln!(f, "Timeout:     {}s", self.timeout_seconds)?;
        writeln!(
            f,
            "Last 24h:    {} runs, {} errors, {}",
            self.activity.runs_24h,
            self.activity.errors_24h,
            style::format_credits(self.activity.cost_cents_24h)
        )?;
        writeln!(f, "Created:     {}", style::ago(&self.created_at))?;
        write!(f, "Updated:     {}", style::ago(&self.updated_at))
    }
}

pub async fn run(cmd: FunctionsCommand, format: OutputFormat, yes: bool) -> Result<()> {
    let token = config::require_token()?;
    let client = ApiClient::new(token)?;

    match cmd {
        FunctionsCommand::List => {
            let raw: Vec<serde_json::Value> = client.get_list("/v1/functions").await?;
            if format == OutputFormat::Table {
                let functions = raw
                    .iter()
                    .map(|v| serde_json::from_value::<ApiFunction>(v.clone()))
                    .collect::<Result<Vec<_>, _>>()
                    .context("Failed to parse response")?;
                let rows: Vec<FunctionRow> = functions.iter().map(FunctionRow::from).collect();
                crate::output::print_table(&rows);
            } else {
                crate::output::print_json(&serde_json::Value::Array(raw), format)?;
            }
        }

        FunctionsCommand::Info { name } => {
            segment(&name, "function name")?;
            let raw: serde_json::Value = client.get(&format!("/v1/functions/{name}")).await?;
            if format == OutputFormat::Table {
                let detail: ApiFunction =
                    serde_json::from_value(raw).context("Failed to parse response")?;
                println!("{detail}");
            } else {
                crate::output::print_json(&raw, format)?;
            }
        }

        FunctionsCommand::Region { name, set, mode } => {
            segment(&name, "function name")?;
            let path = format!("/v1/functions/{name}/region");
            let setting: RegionSetting = match set {
                None => client.get(&path).await?,
                Some(region) => {
                    let mut body = serde_json::json!({ "region": region });
                    if let Some(mode) = mode {
                        body["region_mode"] = serde_json::Value::String(mode);
                    }
                    client.put(&path, &body).await?
                }
            };
            crate::output::print_item(&setting, format)?;
        }

        FunctionsCommand::Delete { name } => {
            segment(&name, "function name")?;
            let question = format!("Delete function '{name}'? This cannot be undone.");
            if !crate::contract::confirm(yes, &question, false)? {
                eprintln!("Cancelled.");
                return Ok(());
            }

            client.delete(&format!("/v1/functions/{name}")).await?;
            crate::output::done(
                format,
                &format!("Function '{name}' deleted."),
                serde_json::json!({ "deleted": name }),
            )?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(active: bool, last: &str, up: u32, in_flight: u32) -> ApiFunction {
        serde_json::from_value(serde_json::json!({
            "id": "1", "name": "f", "gpu_type": "l4", "runtime": "python312",
            "entry_point": "main:handler", "min_instances": 0, "max_instances": 1,
            "timeout_seconds": 60, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
            "active_deployment_id": if active { Some("d") } else { None },
            "activity": { "instances_up": up, "in_flight": in_flight, "last_deployment_status": last }
        }))
        .unwrap()
    }

    #[test]
    fn state_matches_the_dashboard() {
        assert_eq!(function(false, "failed", 0, 0).state(), "Deploy failed");
        assert_eq!(function(false, "building", 0, 0).state(), "Deploying");
        assert_eq!(function(false, "", 0, 0).state(), "Not deployed");
        assert_eq!(function(true, "active", 0, 0).state(), "Scaled to zero");
        assert_eq!(function(true, "active", 1, 0).state(), "Ready");
        assert_eq!(function(true, "active", 1, 2).state(), "Running");
    }
}
