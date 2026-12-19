//! `zy api`: one authenticated request, printed as JSON. For scripts and AI agents, and for
//! reaching an endpoint the CLI has no command for yet.

use anyhow::{Context, Result, bail};
use clap::Args;
use reqwest::Method;

use crate::client::ApiClient;
use crate::config;
use crate::output::OutputFormat;

#[derive(Debug, Args)]
pub struct ApiArgs {
    /// HTTP method: GET, POST, PUT, PATCH or DELETE.
    pub method: String,

    /// Path on the API, for example /v1/functions.
    pub path: String,

    /// JSON request body, or @file.json to read it from a file.
    #[arg(long, short)]
    pub data: Option<String>,
}

pub async fn run(args: ApiArgs, format: OutputFormat) -> Result<()> {
    let method = Method::from_bytes(args.method.to_uppercase().as_bytes())
        .ok()
        .filter(|m| matches!(m.as_str(), "GET" | "POST" | "PUT" | "PATCH" | "DELETE"))
        .ok_or_else(|| {
            crate::error::CliError::Usage(format!(
                "Unsupported method '{}'. Use GET, POST, PUT, PATCH or DELETE.",
                args.method
            ))
        })?;
    // Accept `v1/functions` too: some shells rewrite a leading `/` into a local file path.
    let path = if args.path.starts_with('/') {
        args.path.clone()
    } else {
        format!("/{}", args.path)
    };
    if !path.starts_with("/v1/") {
        return Err(crate::error::CliError::Usage(
            "The path must start with /v1/, for example /v1/functions.".into(),
        )
        .into());
    }
    let body = match args.data.as_deref() {
        None => None,
        Some(raw) => {
            let text = match raw.strip_prefix('@') {
                Some(file) => {
                    std::fs::read_to_string(file).with_context(|| format!("Cannot read {file}"))?
                }
                None => raw.to_string(),
            };
            Some(
                serde_json::from_str::<serde_json::Value>(&text)
                    .context("--data is not valid JSON")?,
            )
        }
    };

    let client = ApiClient::new(config::require_token()?)?;
    let (status, value) = client.raw(method, &path, body.as_ref()).await?;
    let format = if format == OutputFormat::Table {
        OutputFormat::Json
    } else {
        format
    };
    crate::output::print_json(&value, format)?;
    if !status.is_success() {
        bail!("HTTP {status}");
    }
    Ok(())
}
