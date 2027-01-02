use anyhow::{Context, Result};
use serde::Deserialize;

use crate::client::ApiClient;
use crate::config;
use crate::output::OutputFormat;
use crate::style;

#[derive(Debug, Deserialize)]
struct Gpu {
    gpu_type: String,
    hourly_rate_cents: i64,
    #[serde(default)]
    available: bool,
}

#[derive(tabled::Tabled)]
struct Row {
    #[tabled(rename = "GPU")]
    gpu: String,
    #[tabled(rename = "Memory")]
    memory: String,
    #[tabled(rename = "Price per hour")]
    hourly: String,
    #[tabled(rename = "Right now")]
    available: String,
}

/// GPU memory in GB, for the types we know.
fn memory_gb(gpu: &str) -> Option<u32> {
    Some(match gpu {
        "t4" => 16,
        "l4" | "rtx4090" => 24,
        "l40s" | "a40" | "rtx_a6000" => 48,
        "rtx_pro_6000" => 96,
        "a100_40gb" => 40,
        "a100_80gb" | "h100" => 80,
        "h200" => 141,
        "b200" => 180,
        "mi300x" => 192,
        _ => return None,
    })
}

/// `zy gpus`: every GPU type, what it costs, and whether it can be started now.
pub async fn run(format: OutputFormat) -> Result<()> {
    let client = ApiClient::new(config::require_token()?)?;
    let raw: Vec<serde_json::Value> = client.get_list("/v1/gpus").await?;
    if format != OutputFormat::Table {
        return crate::output::print_json(&serde_json::Value::Array(raw), format);
    }
    let rows = raw
        .into_iter()
        .map(|v| serde_json::from_value::<Gpu>(v).context("Failed to parse response"))
        .collect::<Result<Vec<_>>>()?
        .iter()
        .map(|g| Row {
            gpu: g.gpu_type.to_uppercase().replace('_', " "),
            memory: memory_gb(&g.gpu_type).map_or_else(|| "-".into(), |m| format!("{m} GB")),
            hourly: style::format_credits(g.hourly_rate_cents),
            available: if g.available {
                style::status("Available")
            } else {
                style::status("Busy")
            },
        })
        .collect::<Vec<_>>();
    crate::output::print_table(&rows);
    println!(
        "{}",
        style::dim(
            "Billed per second while a run is active. Your plan decides which GPUs you can use."
        )
    );
    Ok(())
}
