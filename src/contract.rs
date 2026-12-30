//! What a script or an agent can rely on: exit codes, machine-readable errors, and no
//! hidden prompts when there is no terminal to answer them.

use std::io::IsTerminal;

use anyhow::Result;

use crate::error::{ApiErrorDetail, CliError};
use crate::output::OutputFormat;

pub const GENERAL: u8 = 1;
pub const USAGE: u8 = 2;
pub const AUTH: u8 = 3;
pub const NOT_FOUND: u8 = 4;
pub const INVALID: u8 = 5;
pub const PAYMENT_OR_PLAN: u8 = 6;
pub const TRY_LATER: u8 = 7;
pub const FUNCTION_FAILED: u8 = 8;
pub const NETWORK: u8 = 9;

/// The exit code for an error. The server's error code decides; the status is the fallback.
pub fn exit_code(error: &anyhow::Error) -> u8 {
    for cause in error.chain() {
        if let Some(cli) = cause.downcast_ref::<CliError>() {
            return match cli {
                CliError::Api(api) => api_exit_code(api),
                CliError::NotAuthenticated => AUTH,
                CliError::ConfigNotFound { .. }
                | CliError::ProjectNotInitialized
                | CliError::NotFound(_) => NOT_FOUND,
                CliError::Usage(_) => USAGE,
                CliError::Other(_) => GENERAL,
            };
        }
        if let Some(http) = cause.downcast_ref::<reqwest::Error>() {
            if http.is_connect() || http.is_timeout() || http.is_request() {
                return NETWORK;
            }
        }
    }
    GENERAL
}

fn api_exit_code(api: &ApiErrorDetail) -> u8 {
    match api.code.as_str() {
        "tier_limit" | "insufficient_credits" | "spend_cap_reached" | "verification_required" => {
            PAYMENT_OR_PLAN
        }
        "function_error" | "oom" | "timeout" | "build_failed" | "bootstrap_failed" => {
            FUNCTION_FAILED
        }
        "rate_limited" | "capacity_unavailable" | "provider_error" | "payment_unavailable" => {
            TRY_LATER
        }
        _ => match api.status {
            401 | 403 => AUTH,
            402 => PAYMENT_OR_PLAN,
            404 => NOT_FOUND,
            400 | 409 | 413 | 422 => INVALID,
            429 | 502 | 503 | 504 => TRY_LATER,
            _ => GENERAL,
        },
    }
}

/// The error as data, for `--output json` and `--output yaml`.
pub fn error_value(error: &anyhow::Error) -> serde_json::Value {
    let exit = exit_code(error);
    let api = error.chain().find_map(|cause| match cause.downcast_ref() {
        Some(CliError::Api(api)) => Some(api),
        _ => None,
    });
    let mut body = serde_json::Map::new();
    match api {
        Some(api) => {
            body.insert("code".into(), api.code.clone().into());
            body.insert("message".into(), api.message.clone().into());
            if api.status != 0 {
                body.insert("status".into(), api.status.into());
            }
            if let Some(hint) = &api.hint {
                body.insert("hint".into(), hint.clone().into());
            }
            if let Some(id) = &api.request_id {
                body.insert("request_id".into(), id.clone().into());
            }
        }
        None => {
            let code = match exit {
                USAGE => "usage",
                AUTH => "not_authenticated",
                NOT_FOUND => "not_found",
                NETWORK => "network_error",
                _ => "cli_error",
            };
            body.insert("code".into(), code.into());
            body.insert("message".into(), format!("{error:#}").into());
        }
    }
    body.insert("exit_code".into(), exit.into());
    serde_json::json!({ "error": body })
}

/// Write the error to stderr, so stdout only ever carries results.
pub fn report(error: &anyhow::Error, format: OutputFormat) {
    let text = match format {
        OutputFormat::Table => crate::style::error_message(error),
        OutputFormat::Json => error_value(error).to_string(),
        OutputFormat::Yaml => serde_yaml::to_string(&error_value(error))
            .unwrap_or_else(|_| error_value(error).to_string()),
    };
    let _ = console::Term::stderr().write_line(&text);
}

/// Whether a person is there to answer a question.
pub fn interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// Ask before something that cannot be undone. Without a terminal it fails and says to pass
/// `--yes`, instead of silently doing nothing.
pub fn confirm(yes: bool, prompt: &str, default: bool) -> Result<bool> {
    if yes {
        return Ok(true);
    }
    if !interactive() {
        return Err(CliError::Usage(
            "This needs confirmation and there is no terminal to ask: pass --yes".into(),
        )
        .into());
    }
    Ok(dialoguer::Confirm::new()
        .with_prompt(prompt)
        .default(default)
        .interact()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api(status: u16, code: &str) -> anyhow::Error {
        CliError::Api(ApiErrorDetail {
            status,
            code: code.into(),
            message: "nope".into(),
            hint: None,
            request_id: Some("req-1".into()),
        })
        .into()
    }

    #[test]
    fn exit_codes_follow_the_server_code_then_the_status() {
        assert_eq!(exit_code(&api(401, "unauthorized")), AUTH);
        assert_eq!(exit_code(&api(403, "forbidden")), AUTH);
        assert_eq!(exit_code(&api(403, "tier_limit")), PAYMENT_OR_PLAN);
        assert_eq!(
            exit_code(&api(403, "verification_required")),
            PAYMENT_OR_PLAN
        );
        assert_eq!(exit_code(&api(413, "payload_too_large")), INVALID);
        assert_eq!(
            exit_code(&CliError::NotFound("no model".into()).into()),
            NOT_FOUND
        );
        assert_eq!(
            exit_code(&api(402, "insufficient_credits")),
            PAYMENT_OR_PLAN
        );
        assert_eq!(exit_code(&api(404, "not_found")), NOT_FOUND);
        assert_eq!(exit_code(&api(422, "validation_error")), INVALID);
        assert_eq!(exit_code(&api(422, "function_error")), FUNCTION_FAILED);
        assert_eq!(exit_code(&api(503, "capacity_unavailable")), TRY_LATER);
        // A streamed failure has a code but no status.
        assert_eq!(exit_code(&api(0, "oom")), FUNCTION_FAILED);
        assert_eq!(exit_code(&anyhow::anyhow!("boom")), GENERAL);
    }

    #[test]
    fn errors_keep_their_code_through_added_context() {
        let error = api(404, "not_found").context("while looking it up");
        let value = error_value(&error);
        assert_eq!(value["error"]["code"], "not_found");
        assert_eq!(value["error"]["request_id"], "req-1");
        assert_eq!(value["error"]["exit_code"], NOT_FOUND);
    }
}
