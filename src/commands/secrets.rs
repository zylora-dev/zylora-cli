use anyhow::Result;
use clap::Subcommand;
use serde::{Deserialize, Serialize};

use crate::client::ApiClient;
use crate::config;
use crate::output::OutputFormat;

#[derive(Debug, Subcommand)]
pub enum SecretsCommand {
    /// Create or update a secret.
    Set {
        /// Secret name.
        name: String,

        /// Secret value (or pipe from stdin).
        value: Option<String>,
    },

    /// List secret names (values are never shown).
    List,

    /// Delete a secret.
    Delete {
        /// Secret name.
        name: String,
    },
}

#[derive(Debug, Serialize, Deserialize, tabled::Tabled)]
pub struct SecretRow {
    #[tabled(skip)]
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
}

pub async fn run(cmd: SecretsCommand, format: OutputFormat, yes: bool) -> Result<()> {
    let token = config::require_token()?;
    let client = ApiClient::new(token)?;

    match cmd {
        SecretsCommand::Set { name, value } => {
            let secret_value = resolve_secret_value(value)?;

            client
                .post_no_response(
                    "/v1/secrets",
                    &serde_json::json!({
                        "name": name,
                        "value": secret_value,
                    }),
                )
                .await?;

            crate::output::done(
                format,
                &format!("Secret '{name}' set."),
                serde_json::json!({ "set": name }),
            )?;
        }

        SecretsCommand::List => {
            let secrets: Vec<SecretRow> = client.get_list("/v1/secrets").await?;
            crate::output::print_list(&secrets, format)?;
        }

        SecretsCommand::Delete { name } => {
            if !crate::contract::confirm(yes, &format!("Delete secret '{name}'?"), false)? {
                eprintln!("Cancelled.");
                return Ok(());
            }

            // The API deletes by ID, so find the account-wide secret with this name first.
            let secrets: Vec<SecretRow> = client.get_list("/v1/secrets").await?;
            let secret = secrets.iter().find(|s| s.name == name).ok_or_else(|| {
                crate::error::CliError::NotFound(format!(
                    "No secret named '{name}'. Run `zy secrets list`."
                ))
            })?;
            client.delete(&format!("/v1/secrets/{}", secret.id)).await?;
            crate::output::done(
                format,
                &format!("Secret '{name}' deleted."),
                serde_json::json!({ "deleted": name }),
            )?;
        }
    }

    Ok(())
}

/// Resolve secret value from argument or stdin.
fn resolve_secret_value(value: Option<String>) -> Result<String> {
    if let Some(v) = value {
        return Ok(v);
    }

    // Read from stdin if piped
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let mut buf = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)?;
        let trimmed = buf.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }

    if !crate::contract::interactive() {
        return Err(crate::error::CliError::Usage(
            "No secret value: give it after the name or pipe it on stdin".into(),
        )
        .into());
    }

    // Interactive prompt (hidden input)
    let value = dialoguer::Password::new()
        .with_prompt("Secret value")
        .interact()?;

    Ok(value)
}
