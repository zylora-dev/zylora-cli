//! `zy publish`: put a deployed function up as an API, and call published APIs.
//! Money actions (payouts, identity) are only in the dashboard: they need a person signed in.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Subcommand, ValueEnum};
use serde_json::Value;
use tabled::Tabled;

use crate::client::{ApiClient, segment};
use crate::config;
use crate::error::{ApiErrorDetail, CliError};
use crate::output::OutputFormat;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Policy {
    Sleep,
    Adaptive,
    Boost,
}

impl Policy {
    fn as_str(self) -> &'static str {
        match self {
            Self::Sleep => "sleep",
            Self::Adaptive => "adaptive",
            Self::Boost => "boost",
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum PublishCommand {
    /// Publish a deployed function from a JSON description of the listing.
    ///
    /// Fields: function, name, title, summary, category, input_schema, output_schema,
    /// example_input, model_name, model_licence, licence_confirmed.
    Submit {
        /// The listing file.
        file: PathBuf,
    },

    /// Your listings, their state and the last 30 days.
    List,

    /// Take a listing down. New calls stop at once.
    Withdraw {
        /// Listing name.
        name: String,
    },

    /// Search the public directory.
    Search {
        /// Words to look for.
        query: Option<String>,
    },

    /// Call a published API and wait for the answer. Paid from your credits.
    Call {
        /// `creator/name`.
        listing: String,

        /// The input as JSON, or `@file.json`.
        #[arg(long)]
        input: String,
    },

    /// The state and result of a call.
    Job {
        /// Job id.
        id: String,
    },

    /// Choose how long the GPU of your listing stays running.
    Warm {
        /// Listing name.
        name: String,

        /// `boost` keeps one running for `--hours` and is billed to you.
        policy: Policy,

        #[arg(long, default_value_t = 1)]
        hours: u32,
    },
}

#[derive(serde::Serialize, Tabled)]
struct Row {
    #[tabled(rename = "Listing")]
    name: String,
    #[tabled(rename = "State")]
    state: String,
    #[tabled(rename = "Version")]
    version: String,
    #[tabled(rename = "Calls, 30 days")]
    calls: String,
}

fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => "-".to_string(),
        Some(other) => other.to_string(),
    }
}

fn print(value: &Value, format: OutputFormat) -> Result<()> {
    match format {
        OutputFormat::Yaml => println!("{}", serde_yaml::to_string(value)?),
        OutputFormat::Json | OutputFormat::Table => {
            println!("{}", serde_json::to_string_pretty(value)?);
        }
    }
    Ok(())
}

/// `creator/name` as two safe path segments.
fn address(listing: &str) -> Result<(&str, &str)> {
    let Some((creator, name)) = listing.split_once('/') else {
        return Err(CliError::Usage(format!(
            "'{listing}' is not a listing: write it as creator/name"
        ))
        .into());
    };
    Ok((segment(creator, "creator")?, segment(name, "listing name")?))
}

/// The call's input: inline JSON or `@file`. It must be an object.
fn input_of(given: &str) -> Result<Value> {
    let text = match given.strip_prefix('@') {
        Some(path) => {
            std::fs::read_to_string(path).with_context(|| format!("Cannot read {path}"))?
        }
        None => given.to_string(),
    };
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| CliError::Usage(format!("--input is not JSON: {e}")))?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(CliError::Usage("--input must be a JSON object".into()).into())
    }
}

/// A call that ran and failed ends the command with the code a script checks.
fn failed(job: &Value) -> Result<()> {
    if job.get("status").and_then(Value::as_str) != Some("failed") {
        return Ok(());
    }
    Err(CliError::Api(ApiErrorDetail {
        status: 0,
        code: "function_error".to_string(),
        message: text(job, "error_message"),
        hint: None,
        request_id: None,
    })
    .into())
}

pub async fn run(cmd: PublishCommand, format: OutputFormat, yes: bool) -> Result<()> {
    let client = ApiClient::new(config::require_token()?)?;
    match cmd {
        PublishCommand::Submit { file } => {
            let body = std::fs::read_to_string(&file)
                .with_context(|| format!("Cannot read {}", file.display()))?;
            let body: Value = serde_json::from_str(&body)
                .map_err(|e| CliError::Usage(format!("{} is not JSON: {e}", file.display())))?;
            let sent: Value = client.post("/v1/publish/listings", &body).await?;
            print(&sent, format)?;
        }
        PublishCommand::List => {
            let list: Vec<Value> = client.get_list("/v1/publish/listings").await?;
            match format {
                OutputFormat::Table => {
                    let rows: Vec<Row> = list
                        .iter()
                        .map(|l| Row {
                            name: text(l, "name"),
                            state: text(l, "state"),
                            version: format!(
                                "{} ({})",
                                text(l, "version"),
                                text(l, "version_status")
                            ),
                            calls: text(l, "calls_30d"),
                        })
                        .collect();
                    crate::output::print_list(&rows, format)?;
                }
                _ => print(&Value::Array(list), format)?,
            }
        }
        PublishCommand::Withdraw { name } => {
            let name = segment(&name, "listing name")?;
            let prompt = format!("Take {name} down? New calls stop at once");
            if !crate::contract::confirm(yes, &prompt, false)? {
                eprintln!("Kept.");
                return Ok(());
            }
            client
                .delete(&format!("/v1/publish/listings/{name}"))
                .await?;
            eprintln!("Taken down.");
        }
        PublishCommand::Search { query } => {
            let found: Value = match query {
                Some(query) => {
                    client
                        .get_with_query("/v1/catalogue", &[("q", query.as_str())])
                        .await?
                }
                None => client.get("/v1/catalogue").await?,
            };
            print(&found, format)?;
        }
        PublishCommand::Call { listing, input } => {
            let (creator, name) = address(&listing)?;
            let input = input_of(&input)?;
            let job: Value = client
                .post(&format!("/v1/run/{creator}/{name}/sync"), &input)
                .await?;
            print(&job, format)?;
            failed(&job)?;
        }
        PublishCommand::Job { id } => {
            let id = segment(&id, "job id")?;
            let job: Value = client.get(&format!("/v1/run/jobs/{id}")).await?;
            print(&job, format)?;
            failed(&job)?;
        }
        PublishCommand::Warm {
            name,
            policy,
            hours,
        } => {
            let name = segment(&name, "listing name")?;
            if matches!(policy, Policy::Boost)
                && !crate::contract::confirm(
                    yes,
                    "A running GPU is charged to your credits while it runs. Go on?",
                    false,
                )?
            {
                eprintln!("Nothing was changed.");
                return Ok(());
            }
            let plan: Value = client
                .put(
                    &format!("/v1/publish/listings/{name}/warm"),
                    &serde_json::json!({ "policy": policy.as_str(), "hours": hours }),
                )
                .await?;
            print(&plan, format)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_address_is_two_safe_segments() {
        assert_eq!(
            address("asha/transcribe").ok(),
            Some(("asha", "transcribe"))
        );
        for bad in ["transcribe", "a/b/c", "../x", "a/", "a/b?x=1"] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn input_must_be_a_json_object() {
        assert!(input_of(r#"{"url":"x"}"#).is_ok());
        assert!(input_of("[1]").is_err());
        assert!(input_of("nope").is_err());
    }

    #[test]
    fn a_failed_job_is_an_error() {
        assert!(failed(&serde_json::json!({"status": "succeeded"})).is_ok());
        assert!(failed(&serde_json::json!({"status": "failed", "error_message": "x"})).is_err());
    }
}
