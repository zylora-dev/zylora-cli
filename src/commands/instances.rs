use anyhow::{Context, Result};
use serde::Deserialize;

use crate::client::ApiClient;
use crate::config;
use crate::output::OutputFormat;
use crate::style;

#[derive(Debug, Deserialize)]
struct Instance {
    #[serde(default)]
    function_name: Option<String>,
    gpu_type: String,
    #[serde(default)]
    gpu_count: Option<u32>,
    status: String,
    #[serde(default)]
    keep_reason: Option<String>,
    #[serde(default)]
    region: Option<String>,
    #[serde(default)]
    gpu_util: Option<u32>,
    #[serde(default)]
    cost_per_second_cents: Option<f64>,
    started_at: String,
}

#[derive(tabled::Tabled)]
struct Row {
    #[tabled(rename = "Function")]
    function: String,
    #[tabled(rename = "GPU")]
    gpu: String,
    #[tabled(rename = "State")]
    state: String,
    #[tabled(rename = "GPU use")]
    util: String,
    #[tabled(rename = "Region")]
    region: String,
    #[tabled(rename = "Started")]
    started: String,
    #[tabled(rename = "Per hour")]
    hourly: String,
}

/// A coarse place name. The exact zone names a cloud provider, so it is never shown.
fn region_label(region: Option<&str>) -> String {
    match region {
        Some(r) if r.starts_with("us") || r.starts_with("northamerica") => "US".into(),
        Some(r) if r.starts_with("europe") || r.starts_with("eu") => "Europe".into(),
        Some(r) if r.starts_with("asia") || r.starts_with("australia") => "Asia Pacific".into(),
        Some(_) => "Other".into(),
        None => "-".into(),
    }
}

fn state(i: &Instance) -> &'static str {
    if matches!(i.status.as_str(), "provisioning" | "starting") {
        return "Starting";
    }
    match i.keep_reason.as_deref().unwrap_or("idle") {
        "running" => "Running",
        "warm" => "Warm",
        "reserved" => "Reserved",
        "stopping" => "Stopping",
        _ => "Idle",
    }
}

/// `zy instances`: the GPUs your functions are running on right now.
pub async fn run(format: OutputFormat) -> Result<()> {
    let client = ApiClient::new(config::require_token()?)?;
    let raw: Vec<serde_json::Value> = client.get_list("/v1/instances").await?;
    if format != OutputFormat::Table {
        return crate::output::print_json(&serde_json::Value::Array(raw), format);
    }
    let instances = raw
        .into_iter()
        .map(|v| serde_json::from_value::<Instance>(v).context("Failed to parse response"))
        .collect::<Result<Vec<_>>>()?;
    if instances.is_empty() {
        println!(
            "No instances running. Functions start one when they get a run, and scale to zero when idle."
        );
        return Ok(());
    }
    let rows: Vec<Row> = instances
        .iter()
        .map(|i| Row {
            function: i.function_name.clone().unwrap_or_else(|| "-".into()),
            gpu: format!(
                "{} x{}",
                i.gpu_type.to_uppercase(),
                i.gpu_count.unwrap_or(1)
            ),
            state: style::status(state(i)),
            util: i.gpu_util.map_or_else(|| "-".into(), |u| format!("{u}%")),
            region: region_label(i.region.as_deref()),
            started: style::ago(&i.started_at),
            hourly: i.cost_per_second_cents.map_or_else(
                || "-".into(),
                |c| style::format_credits((c * 3600.0).round() as i64),
            ),
        })
        .collect();
    crate::output::print_table(&rows);
    Ok(())
}
