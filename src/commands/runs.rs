//! One run in full: what it returned, what it printed and why it failed.

use anyhow::Result;
use serde_json::Value;

use crate::client::ApiClient;
use crate::output::OutputFormat;

/// Why the output of a finished run is not shown.
fn missing_output(state: &str) -> Option<&'static str> {
    match state {
        "too_large" => Some("The output was too large to keep."),
        "off" => Some("Saving results is off for this function."),
        "deleted" => Some("The output was deleted."),
        "expired" => Some("The output has expired."),
        _ => None,
    }
}

fn text(run: &Value) -> String {
    let field = |key: &str| run[key].as_str().unwrap_or_default();
    let mut out = format!("Run:      {}\nStatus:   {}\n", field("id"), field("status"));
    if let Some(ms) = run["duration_ms"].as_i64() {
        out.push_str(&format!("Duration: {ms} ms\n"));
    }
    if !field("error_message").is_empty() {
        out.push_str(&format!("Error:    {}\n", field("error_message")));
    }
    if !run["output"].is_null() {
        let output = serde_json::to_string_pretty(&run["output"]).unwrap_or_default();
        out.push_str(&format!("Output:\n{output}\n"));
    } else if let Some(why) = missing_output(field("output_state")) {
        out.push_str(&format!("{why}\n"));
    }
    match run["logs"].as_str().filter(|logs| !logs.is_empty()) {
        Some(logs) => out.push_str(&format!("Logs:\n{}\n", logs.trim_end())),
        None => out.push_str("Logs:     none kept for this run\n"),
    }
    out
}

/// `zy logs <function> --run <id>`.
pub async fn show(
    client: &ApiClient,
    function: &str,
    run: &str,
    format: OutputFormat,
) -> Result<()> {
    let detail: Value = client
        .get(&format!("/v1/functions/{function}/runs/{run}"))
        .await?;
    match format {
        OutputFormat::Table => print!("{}", text(&detail)),
        _ => crate::output::print_json(&detail, format)?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_shows_what_it_printed() {
        let shown = text(&serde_json::json!({
            "id": "r1", "status": "completed", "output": {"a": 1}, "logs": "hello\n"
        }));
        assert!(shown.contains("Logs:\nhello"), "{shown}");
        let off =
            text(&serde_json::json!({"id": "r1", "status": "completed", "output_state": "off"}));
        assert!(off.contains("Saving results is off"));
    }
}
