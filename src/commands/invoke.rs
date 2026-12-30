use anyhow::{Context, Result};
use clap::Args;
use futures_util::StreamExt;
use serde::Deserialize;

use crate::client::{ApiClient, segment};
use crate::config;
use crate::error::{ApiErrorDetail, CliError};
use crate::output::OutputFormat;
use crate::style;

#[derive(Debug, Args)]
pub struct InvokeArgs {
    /// Function name or endpoint slug.
    pub function: String,

    /// JSON input (or pipe from stdin).
    #[arg(long)]
    pub input: Option<String>,

    /// Show queue progress while the run executes.
    #[arg(long)]
    pub stream: bool,

    /// Async invocation - returns job ID immediately.
    #[arg(long = "async", alias = "is-async")]
    pub is_async: bool,
}

#[derive(Debug, Args)]
pub struct LogsArgs {
    /// Function name.
    pub function: String,

    /// Show logs since duration (e.g., 1h, 30m, 1d).
    #[arg(long, default_value = "1h")]
    pub since: String,

    /// Only show failed runs (`--level error`).
    #[arg(long, value_parser = ["error"], ignore_case = true)]
    pub level: Option<String>,

    /// Show one run: its output, error and what it printed.
    #[arg(long, value_name = "ID", conflicts_with_all = ["follow", "build"])]
    pub run: Option<String>,

    /// Keep watching for new runs.
    #[arg(long, short = 'f')]
    pub follow: bool,

    /// Show the newest deployment's build output instead of runs.
    #[arg(long)]
    pub build: bool,
}

#[derive(Debug, Deserialize, serde::Serialize)]
struct InvokeResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    invocation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    output: serde_json::Value,
    duration_ms: Option<u64>,
    cost_cents: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gpu_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cold_start: Option<bool>,
}

#[derive(Debug, Deserialize, serde::Serialize)]
struct AsyncInvokeResponse {
    job_id: String,
}

pub async fn run(args: InvokeArgs, format: OutputFormat) -> Result<()> {
    let token = config::require_token()?;
    let client = ApiClient::new(token)?;

    segment(&args.function, "function name")?;

    // Read input from --input flag or stdin
    let input = resolve_input(args.input)?;

    if args.is_async {
        return invoke_async(&client, &args.function, &input, format).await;
    }

    if args.stream {
        return invoke_stream(&client, &args.function, &input, format).await;
    }

    // Sync invocation
    let spinner = style::spinner();
    spinner.set_message(format!("Invoking {}...", args.function));

    let resp: InvokeResponse = client
        .post(&format!("/v1/functions/{}/invoke", args.function), &input)
        .await?;

    spinner.finish_and_clear();

    match format {
        OutputFormat::Table => {
            println!("{}", serde_json::to_string_pretty(&resp.output)?);
            if let Some(ms) = resp.duration_ms {
                let cold = if resp.cold_start.unwrap_or(false) {
                    " | cold start"
                } else {
                    ""
                };
                println!(
                    "{}",
                    style::dim(&format!(
                        "Duration: {ms}ms | Cost: {}{}",
                        resp.cost_cents
                            .map(style::format_credits)
                            .unwrap_or_else(|| "-".into()),
                        cold,
                    ))
                );
            }
        }
        _ => {
            crate::output::print_json(&serde_json::to_value(&resp)?, format)?;
        }
    }

    Ok(())
}

/// Async invocation - fire and forget, return job ID.
async fn invoke_async(
    client: &ApiClient,
    function: &str,
    input: &serde_json::Value,
    format: OutputFormat,
) -> Result<()> {
    let resp: AsyncInvokeResponse = client
        .post(&format!("/v1/functions/{function}/invoke/async"), input)
        .await?;

    match format {
        OutputFormat::Table => {
            println!(
                "{}",
                style::success(&format!("Job submitted: {}", resp.job_id))
            );
        }
        _ => {
            crate::output::print_json(&serde_json::to_value(&resp)?, format)?;
        }
    }

    Ok(())
}

/// Streaming invocation: progress events go to stderr, the result to stdout.
async fn invoke_stream(
    client: &ApiClient,
    function: &str,
    input: &serde_json::Value,
    format: OutputFormat,
) -> Result<()> {
    let resp = client
        .post_raw(&format!("/v1/functions/{function}/invoke/stream"), input)
        .await?;

    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.context("Stream read error")?;
        buffer.push_str(&String::from_utf8_lossy(&chunk));

        while let Some(pos) = buffer.find("\n\n") {
            let event = buffer[..pos].to_string();
            buffer = buffer[pos + 2..].to_string();
            if handle_event(&event, format)? {
                return Ok(());
            }
        }
    }

    anyhow::bail!("The stream ended before the function returned a result")
}

/// Handle one SSE event; `true` once the result has been printed.
fn handle_event(event: &str, format: OutputFormat) -> Result<bool> {
    let mut name = "";
    let mut data = String::new();
    for line in event.lines() {
        if let Some(value) = line.strip_prefix("event:") {
            name = value.trim();
        } else if let Some(value) = line.strip_prefix("data:") {
            data.push_str(value.strip_prefix(' ').unwrap_or(value));
        }
    }
    if data.is_empty() {
        return Ok(false);
    }
    let body: serde_json::Value = serde_json::from_str(&data).unwrap_or_default();
    match name {
        "output" => {
            match format {
                OutputFormat::Table => {
                    println!("{}", serde_json::to_string_pretty(&body["output"])?);
                }
                _ => crate::output::print_json(&body, format)?,
            }
            Ok(true)
        }
        "error" => Err(CliError::Api(ApiErrorDetail {
            status: 0,
            code: body["code"].as_str().unwrap_or("function_error").into(),
            message: body["error"].as_str().unwrap_or("The run failed").into(),
            hint: None,
            request_id: None,
        })
        .into()),
        "queued" => {
            if let Some(position) = body["queue_position"].as_u64() {
                eprintln!(
                    "{}",
                    style::dim(&format!("Waiting for a GPU (position {position})"))
                );
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

/// Resolve input from --input flag or stdin.
fn resolve_input(input: Option<String>) -> Result<serde_json::Value> {
    let invalid =
        |from: &str, e: serde_json::Error| CliError::Usage(format!("Invalid JSON {from}: {e}"));
    if let Some(ref input_str) = input {
        return Ok(serde_json::from_str(input_str).map_err(|e| invalid("in --input", e))?);
    }

    // Check if stdin has data (not a terminal)
    if atty_is_not_terminal() {
        let mut buf = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)?;
        if !buf.trim().is_empty() {
            return Ok(serde_json::from_str(&buf).map_err(|e| invalid("on stdin", e))?);
        }
    }

    // No input provided - send empty object
    Ok(serde_json::json!({}))
}

/// Check if stdin is piped (not a terminal).
fn atty_is_not_terminal() -> bool {
    !std::io::IsTerminal::is_terminal(&std::io::stdin())
}

// ── zy logs ──────────────────────────────────────────────────────────────────

/// Parse `30m`, `1h` or `2d` into a duration.
fn parse_since(value: &str) -> Result<chrono::Duration> {
    let parsed = value
        .len()
        .checked_sub(1)
        .and_then(|at| value.split_at_checked(at))
        .and_then(|(digits, unit)| {
            let n: u32 = digits.parse().ok()?;
            let n = i64::from(n);
            match unit {
                "m" => Some(chrono::Duration::minutes(n)),
                "h" => Some(chrono::Duration::hours(n)),
                "d" => Some(chrono::Duration::days(n)),
                _ => None,
            }
        });
    parsed.ok_or_else(|| {
        CliError::Usage(format!(
            "'{value}' is not a duration: use minutes, hours or days, such as 30m, 1h or 2d"
        ))
        .into()
    })
}

fn print_run(run: &serde_json::Value) {
    let text = |key: &str| run.get(key).and_then(|v| v.as_str()).unwrap_or("");
    let status = text("status");
    let styled = match status {
        "completed" => console::style(status).green().to_string(),
        "failed" | "timeout" => console::style(status).red().to_string(),
        _ => console::style(status).yellow().to_string(),
    };
    let ms = run.get("duration_ms").and_then(serde_json::Value::as_u64);
    let mut line = format!("{} {} {}", text("created_at"), text("id"), styled);
    if let Some(ms) = ms {
        line.push_str(&format!(" {ms}ms"));
    }
    if run.get("cold_start").and_then(serde_json::Value::as_bool) == Some(true) {
        line.push_str(" cold-start");
    }
    println!("{line}");
    let message = text("error_message");
    if !message.is_empty() {
        println!("    {}: {message}", text("error_code"));
    }
}

pub async fn logs(args: LogsArgs, format: OutputFormat) -> Result<()> {
    let token = config::require_token()?;
    let client = ApiClient::new(token)?;
    segment(&args.function, "function name")?;
    if let Some(run) = args.run.as_deref() {
        let run = segment(run, "run id")?;
        return crate::commands::runs::show(&client, &args.function, run, format).await;
    }
    let path = format!("/v1/functions/{}/logs", args.function);
    let cutoff = chrono::Utc::now() - parse_since(&args.since)?;

    if args.build {
        return print_build_log(&client, &args.function, format).await;
    }

    let mut seen = std::collections::HashSet::new();
    let mut listed = Vec::new();
    loop {
        let body: serde_json::Value = client.get(&path).await?;
        let mut runs: Vec<&serde_json::Value> = body
            .get("data")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        runs.reverse(); // oldest first
        for run in runs {
            let id = run
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if !seen.insert(id) {
                continue;
            }
            let created = run
                .get("created_at")
                .and_then(|v| v.as_str())
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok());
            if created.is_some_and(|created| created < cutoff) {
                continue;
            }
            if args.level.is_some() {
                let failed = matches!(
                    run.get("status").and_then(|v| v.as_str()),
                    Some("failed" | "timeout")
                );
                if !failed {
                    continue;
                }
            }
            match format {
                OutputFormat::Table => print_run(run),
                // Following: one object per line as runs arrive.
                _ if args.follow => println!("{run}"),
                _ => listed.push(run.clone()),
            }
        }
        if !args.follow {
            if format != OutputFormat::Table {
                return crate::output::print_json(&serde_json::Value::Array(listed), format);
            }
            if seen.is_empty() {
                println!(
                    "{}",
                    style::dim("No runs yet. Invoke the function with `zy invoke`.")
                );
            }
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
}

/// Print the newest deployment's build output, or why it failed.
async fn print_build_log(client: &ApiClient, function: &str, format: OutputFormat) -> Result<()> {
    let list: serde_json::Value = client
        .get(&format!("/v1/functions/{function}/deployments"))
        .await?;
    let Some(latest) = list
        .get("data")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
    else {
        if format != OutputFormat::Table {
            return crate::output::print_json(&serde_json::Value::Null, format);
        }
        println!("{}", style::dim("No deployments yet. Run `zy deploy`."));
        return Ok(());
    };
    let id = latest
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let logs: serde_json::Value = client.get(&format!("/v1/deployments/{id}/logs")).await?;
    if format != OutputFormat::Table {
        return crate::output::print_json(&logs, format);
    }
    println!(
        "Deployment {} ({})",
        latest
            .get("version")
            .map(ToString::to_string)
            .unwrap_or_default(),
        logs.get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
    );
    match logs.get("logs").and_then(|v| v.as_str()) {
        Some(text) if !text.trim().is_empty() => println!("{text}"),
        _ => println!(
            "{}",
            style::dim(crate::commands::deployments::NO_BUILD_OUTPUT)
        ),
    }
    Ok(())
}
