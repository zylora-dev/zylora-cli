use anyhow::Result;
use clap::Args;
use serde::{Deserialize, Serialize};

use crate::client::{ApiClient, segment};
use crate::config;
use crate::output::OutputFormat;
use crate::style;

#[derive(Debug, Args)]
pub struct MetricsArgs {
    /// Function name.
    pub function: String,

    /// Ignored. The API reports all runs of the function; kept so old scripts do not break.
    #[arg(long, hide = true)]
    pub period: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct MetricsResponse {
    function_id: String,
    total_invocations: u64,
    total_cost_cents: i64,
    avg_duration_ms: Option<i64>,
    p50_duration_ms: Option<i64>,
    p99_duration_ms: Option<i64>,
    error_rate: f64,
}

fn ms(value: Option<i64>) -> String {
    value.map_or_else(|| "n/a".to_string(), |v| format!("{v} ms"))
}

impl std::fmt::Display for MetricsResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "Runs:          {}", self.total_invocations)?;
        writeln!(f, "Errors:        {:.1}%", self.error_rate * 100.0)?;
        writeln!(f, "Latency avg:   {}", ms(self.avg_duration_ms))?;
        writeln!(f, "Latency p50:   {}", ms(self.p50_duration_ms))?;
        writeln!(f, "Latency p99:   {}", ms(self.p99_duration_ms))?;
        write!(
            f,
            "Total cost:    {}",
            style::format_credits(self.total_cost_cents)
        )
    }
}

pub async fn run(args: MetricsArgs, format: OutputFormat) -> Result<()> {
    segment(&args.function, "function name")?;
    let token = config::require_token()?;
    let client = ApiClient::new(token)?;

    let metrics: MetricsResponse = client
        .get(&format!("/v1/functions/{}/metrics", args.function))
        .await?;

    crate::output::print_item(&metrics, format)?;
    Ok(())
}
