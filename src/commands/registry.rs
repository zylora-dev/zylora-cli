//! `zy registry`: saved logins for private container registries (spec 022).
//!
//! The secret is read from a hidden prompt or stdin, never from an argument, so it stays out of
//! shell history and process lists. The server checks it against the registry and never returns it.

use anyhow::Result;
use clap::Subcommand;
use serde::{Deserialize, Serialize};

use crate::client::ApiClient;
use crate::config;
use crate::output::OutputFormat;

#[derive(Debug, Subcommand)]
pub enum RegistryCommand {
    /// Save a login for a private registry (use a read-only token).
    Add {
        /// Name to refer to it by (`registry_credential` in zylora.toml).
        name: String,

        /// Registry host, e.g. ghcr.io or registry-1.docker.io.
        #[arg(long)]
        host: String,

        /// Registry user name.
        #[arg(long)]
        username: String,
    },

    /// Replace the secret of a saved login.
    Rotate {
        /// Login name.
        name: String,
    },

    /// List saved logins (secrets are never shown).
    List,

    /// Delete a saved login.
    Remove {
        /// Login name.
        name: String,
    },
}

#[derive(Debug, Serialize, Deserialize, tabled::Tabled)]
pub struct CredentialRow {
    pub id: String,
    pub name: String,
    pub registry_host: String,
    pub username: String,
    #[tabled(display = "display_option")]
    pub last_used_at: Option<String>,
}

fn display_option(value: &Option<String>) -> String {
    value.clone().unwrap_or_else(|| "never".to_string())
}

pub async fn run(cmd: RegistryCommand, format: OutputFormat, yes: bool) -> Result<()> {
    let token = config::require_token()?;
    let client = ApiClient::new(token)?;

    match cmd {
        RegistryCommand::Add {
            name,
            host,
            username,
        } => {
            let secret = read_secret("Registry token or password")?;
            let _: serde_json::Value = client
                .post(
                    "/v1/registry-credentials",
                    &serde_json::json!({
                        "name": name,
                        "registry_host": host,
                        "username": username,
                        "secret": secret,
                    }),
                )
                .await?;
            crate::output::done(
                format,
                &format!(
                    "Registry login '{name}' saved. Use it with registry_credential = \"{name}\" in zylora.toml."
                ),
                serde_json::json!({ "saved": name }),
            )?;
        }

        RegistryCommand::Rotate { name } => {
            let id = find_id(&client, &name).await?;
            let secret = read_secret("New registry token or password")?;
            let _: serde_json::Value = client
                .put(
                    &format!("/v1/registry-credentials/{id}"),
                    &serde_json::json!({ "secret": secret }),
                )
                .await?;
            crate::output::done(
                format,
                &format!("Registry login '{name}' updated."),
                serde_json::json!({ "rotated": name }),
            )?;
        }

        RegistryCommand::List => {
            let rows: Vec<CredentialRow> = client.get_list("/v1/registry-credentials").await?;
            crate::output::print_list(&rows, format)?;
        }

        RegistryCommand::Remove { name } => {
            if !crate::contract::confirm(yes, &format!("Delete registry login '{name}'?"), false)? {
                eprintln!("Cancelled.");
                return Ok(());
            }
            let id = find_id(&client, &name).await?;
            client
                .delete(&format!("/v1/registry-credentials/{id}"))
                .await?;
            crate::output::done(
                format,
                &format!("Registry login '{name}' deleted."),
                serde_json::json!({ "deleted": name }),
            )?;
        }
    }
    Ok(())
}

async fn find_id(client: &ApiClient, name: &str) -> Result<String> {
    let rows: Vec<CredentialRow> = client.get_list("/v1/registry-credentials").await?;
    rows.into_iter()
        .find(|r| r.name == name)
        .map(|r| r.id)
        .ok_or_else(|| {
            crate::error::CliError::NotFound(format!(
                "no registry login named '{name}' (see: zy registry list)"
            ))
            .into()
        })
}

/// The secret from stdin (when piped) or a hidden prompt.
fn read_secret(prompt: &str) -> Result<String> {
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
            "No secret: pipe it on stdin (it is never taken as an argument)".into(),
        )
        .into());
    }
    Ok(dialoguer::Password::new().with_prompt(prompt).interact()?)
}
