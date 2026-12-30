use std::time::Duration;

use anyhow::{Result, bail};
use clap::Subcommand;

use crate::client::{ApiClient, segment};
use crate::config;
use crate::error::{ApiErrorDetail, CliError};
use crate::output::OutputFormat;
use crate::style;

#[derive(Debug, Subcommand)]
pub enum JobsCommand {
    /// Show an async run (from `zy invoke --async`): its status and, when finished, its output.
    Get {
        /// Function name.
        function: String,

        /// Job ID printed by `zy invoke --async`.
        job_id: String,

        /// Keep checking until the job finishes (up to 10 minutes).
        #[arg(long)]
        wait: bool,
    },
}

fn finished(status: &str) -> bool {
    matches!(status, "completed" | "failed" | "timeout" | "cancelled")
}

/// The error a failed job ends the command with.
fn failure(job: &serde_json::Value) -> Option<CliError> {
    let status = job["status"].as_str()?;
    if !matches!(status, "failed" | "timeout") {
        return None;
    }
    let code = match job["error"]["code"].as_str() {
        Some("oom") => "oom",
        _ if status == "timeout" => "timeout",
        _ => "function_error",
    };
    Some(CliError::Api(ApiErrorDetail {
        status: 0,
        code: code.into(),
        message: job["error"]["message"]
            .as_str()
            .unwrap_or("The run failed")
            .into(),
        hint: None,
        request_id: None,
    }))
}

pub async fn run(cmd: JobsCommand, format: OutputFormat) -> Result<()> {
    let client = ApiClient::new(config::require_token()?)?;
    match cmd {
        JobsCommand::Get {
            function,
            job_id,
            wait,
        } => {
            let path = format!(
                "/v1/functions/{}/invoke/{}",
                segment(&function, "function name")?,
                segment(&job_id, "job id")?
            );
            let deadline = std::time::Instant::now() + Duration::from_secs(600);
            let spinner = (wait && format == OutputFormat::Table).then(style::spinner);
            let job: serde_json::Value = loop {
                let job: serde_json::Value = client.get(&path).await?;
                let status = job["status"].as_str().unwrap_or("unknown").to_string();
                if !wait || finished(&status) {
                    break job;
                }
                if std::time::Instant::now() > deadline {
                    bail!(
                        "Still {status} after 10 minutes. Check again with `zy jobs get {function} {job_id}`."
                    );
                }
                if let Some(s) = &spinner {
                    s.set_message(format!("Job is {status}..."));
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            };
            if let Some(s) = spinner {
                s.finish_and_clear();
            }
            if format == OutputFormat::Table {
                let status = job["status"].as_str().unwrap_or("unknown");
                println!("Status:   {}", style::status(status));
                if let Some(ms) = job["duration_ms"].as_i64().filter(|m| *m > 0) {
                    println!("Duration: {ms} ms");
                }
                if let Some(pos) = job["queue_position"].as_i64() {
                    println!("Queue:    place {pos}");
                }
                if !job["output"].is_null() {
                    println!("Output:\n{}", serde_json::to_string_pretty(&job["output"])?);
                }
                if let Some(err) = job["error"]["message"].as_str() {
                    println!("Error:    {err}");
                }
            } else {
                crate::output::print_json(&job, format)?;
            }
            // A run that failed must not look like success to a script.
            if let Some(error) = failure(&job) {
                return Err(error.into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_job_fails_the_command() {
        let job =
            serde_json::json!({"status": "failed", "error": {"code": "x", "message": "boom"}});
        let error: anyhow::Error = failure(&job).unwrap().into();
        assert_eq!(
            crate::contract::exit_code(&error),
            crate::contract::FUNCTION_FAILED
        );
        assert!(failure(&serde_json::json!({"status": "completed"})).is_none());
        assert!(failure(&serde_json::json!({"status": "cancelled"})).is_none());
    }
}
