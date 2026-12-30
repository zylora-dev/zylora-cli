use anyhow::{Context, Result};
use clap::Args;
use serde::Deserialize;

use crate::client::{ApiClient, segment};
use crate::config;
use crate::error::{ApiErrorDetail, CliError};
use crate::output::OutputFormat;
use crate::style;

#[derive(Debug, Args)]
pub struct DeployArgs {
    /// Function name (needed when zylora.toml has more than one).
    #[arg(long)]
    pub function: Option<String>,

    /// Override GPU type.
    #[arg(long)]
    pub gpu: Option<String>,

    /// Override timeout in seconds.
    #[arg(long)]
    pub timeout: Option<u32>,

    /// Override minimum instances.
    #[arg(long)]
    pub min_instances: Option<u32>,

    /// Upload `.env` files too. They are left out by default because they usually hold secrets.
    #[arg(long)]
    pub include_env_files: bool,
}

#[derive(Debug, Deserialize, serde::Serialize)]
struct DeployResponse {
    #[serde(rename = "id")]
    deployment_id: String,
    function_id: String,
    version: i32,
    status: String,
    #[serde(default)]
    endpoint: Option<String>,
}

impl std::fmt::Display for DeployResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "Deployment: {}", self.deployment_id)?;
        writeln!(f, "Function:   {}", self.function_id)?;
        writeln!(f, "Version:    v{}", self.version)?;
        writeln!(f, "Status:     {}", self.status)?;
        if let Some(ref ep) = self.endpoint {
            writeln!(f, "Endpoint:   {ep}")?;
        }
        Ok(())
    }
}

pub async fn run(args: DeployArgs, format: OutputFormat) -> Result<()> {
    let token = config::require_token()?;
    let project = config::load_project_config()?;
    let root = config::find_project_file()?
        .parent()
        .context("zylora.toml has no folder")?
        .to_path_buf();
    let client = ApiClient::new(token)?;

    // Resolve function name
    let (fn_name, fn_config) = resolve_function(&project, args.function.as_deref())?;
    segment(&fn_name, "function name")?;

    for note in crate::project::unsupported(fn_config) {
        if note.fatal {
            return Err(CliError::Usage(format!("Function '{fn_name}': {}", note.message)).into());
        }
        eprintln!("{}", style::warning(&note.message));
    }

    let gpu_type = args.gpu.as_deref().unwrap_or(&fn_config.gpu_type);
    let timeout = args
        .timeout
        .unwrap_or(fn_config.timeout_seconds.unwrap_or(300));

    let spinner = style::spinner();
    spinner.set_message(format!("Bundling {fn_name}..."));

    let mode = fn_config.mode.as_deref().unwrap_or("function");
    if !matches!(mode, "function" | "container" | "dockerfile") {
        return Err(CliError::Usage(format!(
            "Unknown mode \"{mode}\" for '{fn_name}' (expected function, container or dockerfile)"
        ))
        .into());
    }
    let is_container = mode == "container";
    let is_dockerfile = mode == "dockerfile";
    if is_container && fn_config.image.as_deref().unwrap_or("").is_empty() {
        return Err(CliError::Usage(format!(
            "Function '{fn_name}' has mode = \"container\" but no `image` in zylora.toml"
        ))
        .into());
    }

    // Bundle the project source (container mode runs a published image: nothing to upload)
    let bundle = if is_container {
        Vec::new()
    } else {
        let requirements = (mode == "function")
            .then_some(fn_config.requirements_file.as_deref())
            .flatten();
        bundle_project(&root, args.include_env_files, requirements)?
    };
    spinner.set_message("Uploading...");

    // Upload as multipart form
    let make_form = || -> anyhow::Result<reqwest::multipart::Form> {
        let mut form = reqwest::multipart::Form::new()
            .text("name", fn_name.clone())
            .text("entry_point", fn_config.entry_point.clone())
            .text("gpu_type", gpu_type.to_string())
            .text("timeout_seconds", timeout.to_string())
            .text(
                "min_instances",
                args.min_instances
                    .or(fn_config.min_instances)
                    .unwrap_or(0)
                    .to_string(),
            );
        if let Some(max) = fn_config.max_instances {
            form = form.text("max_instances", max.to_string());
        }
        if let Some(secrets) = &fn_config.secrets {
            form = form.text("secrets", serde_json::to_string(secrets)?);
        }
        if is_container || is_dockerfile {
            if let Some(concurrency) = fn_config.concurrency {
                form = form.text("concurrency", concurrency.to_string());
            }
            form = form
                .text("mode", mode.to_string())
                .text("port", fn_config.port.unwrap_or(8080).to_string())
                .text("command", serde_json::to_string(&fn_config.command)?)
                .text("model_cache", fn_config.model_cache.to_string());
            if let Some(path) = &fn_config.health_path {
                form = form.text("health_path", path.clone());
            }
            if let Some(path) = &fn_config.invoke_path {
                form = form.text("invoke_path", path.clone());
            }
            if is_container {
                form = form.text("image", fn_config.image.clone().unwrap_or_default());
                if let Some(name) = fn_config
                    .registry_credential
                    .as_deref()
                    .filter(|n| !n.is_empty())
                {
                    form = form.text("registry_credential", name.to_string());
                }
            } else {
                form = form.text(
                    "dockerfile",
                    fn_config
                        .dockerfile
                        .clone()
                        .unwrap_or_else(|| "Dockerfile".to_string()),
                );
            }
        }
        if !is_container {
            form = form.part(
                "bundle",
                reqwest::multipart::Part::bytes(bundle.clone())
                    .file_name("bundle.tar.gz")
                    .mime_str("application/gzip")?,
            );
        }
        if !fn_config.env.is_empty() {
            form = form.text("environment", serde_json::to_string(&fn_config.env)?);
        }
        // Always sent: a `model` line removed from zylora.toml removes the model.
        form = form.text("model", fn_config.model.clone().unwrap_or_default());
        if let Some(example) = &fn_config.example {
            form = form.text("example_input", serde_json::to_string(example)?);
        }
        Ok(form)
    };

    let deploy_resp: serde_json::Value = client
        .upload(&format!("/v1/functions/{fn_name}/deploy"), make_form)
        .await?;

    let deployment_id = deploy_resp["deployment_id"].as_str().unwrap_or("unknown");

    spinner.finish_and_clear();
    if is_dockerfile {
        eprintln!("{}", style::dim("Build output:"));
    } else if mode == "function" {
        eprintln!(
            "{}",
            style::dim("No build step: packages are installed when an instance starts.")
        );
    }

    // Wait for the deployment to settle (Dockerfile builds take minutes).
    let wait_started = std::time::Instant::now();
    let mut last_status = String::new();
    let mut shown = 0;
    let result: DeployResponse = loop {
        let current: DeployResponse = client
            .get(&format!("/v1/deployments/{deployment_id}"))
            .await?;
        if current.status != last_status {
            eprintln!("{}", style::dim(&format!("  status: {}", current.status)));
            last_status = current.status.clone();
        }
        if is_dockerfile {
            shown = print_new_output(&client, deployment_id, shown).await;
        }
        if !matches!(
            current.status.as_str(),
            "queued" | "building" | "pushing" | "deploying"
        ) {
            break current;
        }
        if wait_started.elapsed() > std::time::Duration::from_secs(30 * 60) {
            eprintln!(
                "{}",
                style::warning("Still building after 30 minutes; check `zy deployments` later.")
            );
            break current;
        }
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    };
    // Why it failed, when there was no build output to show on the way.
    if result.status == "failed" && shown == 0 {
        if let Ok(logs) = client
            .get::<serde_json::Value>(&format!("/v1/deployments/{deployment_id}/logs"))
            .await
        {
            if let Some(text) = logs["logs"].as_str().filter(|t| !t.is_empty()) {
                eprintln!("{text}");
            }
        }
    }

    match format {
        OutputFormat::Table => {
            if result.status == "active" {
                println!(
                    "{}",
                    style::success(&format!(
                        "Deployed {fn_name} v{} → {}",
                        result.version,
                        result.endpoint.as_deref().unwrap_or("(pending)")
                    ))
                );
            } else {
                println!(
                    "{}",
                    style::warning(&format!("Deployment {}: {}", deployment_id, result.status))
                );
            }
        }
        _ => crate::output::print_item(&result, format)?,
    }

    // A failed deployment must not look like success to a script.
    if result.status == "failed" {
        return Err(CliError::Api(ApiErrorDetail {
            status: 0,
            code: "build_failed".into(),
            message: format!("Deployment {deployment_id} of '{fn_name}' failed"),
            hint: Some(format!(
                "Read the build output: zy deployments logs {deployment_id}"
            )),
            request_id: None,
        })
        .into());
    }

    Ok(())
}

/// Which function to deploy: the named one, or the only one.
fn resolve_function<'a>(
    project: &'a config::ProjectConfig,
    name: Option<&str>,
) -> Result<(String, &'a config::FunctionConfig)> {
    let names = || {
        project
            .functions
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some(name) = name {
        let config = project.functions.get(name).ok_or_else(|| {
            CliError::NotFound(format!(
                "Function '{name}' is not in zylora.toml (it has: {})",
                names()
            ))
        })?;
        return Ok((name.to_string(), config));
    }
    let mut functions = project.functions.iter();
    match (functions.next(), functions.next()) {
        (Some((name, config)), None) => Ok((name.clone(), config)),
        (Some(_), Some(_)) => Err(CliError::Usage(format!(
            "zylora.toml has more than one function ({}): choose one with --function",
            names()
        ))
        .into()),
        (None, _) => Err(CliError::Usage("No functions defined in zylora.toml".into()).into()),
    }
}

/// Pack the project folder, saying which env files stayed behind.
fn bundle_project(
    root: &std::path::Path,
    include_env_files: bool,
    requirements: Option<&str>,
) -> Result<Vec<u8>> {
    let bundle = crate::bundle::build(root, include_env_files, requirements)?;
    if !bundle.skipped.is_empty() {
        eprintln!(
            "{}",
            style::warning(&format!(
                "Not uploaded, because they usually hold secrets: {}. Set values with `zy secrets set` \
                 or `[env]` in zylora.toml, or pass --include-env-files.",
                bundle.skipped.join(", ")
            ))
        );
    }
    if bundle.bytes.len() > crate::bundle::MAX_BYTES {
        return Err(CliError::Api(ApiErrorDetail {
            status: 413,
            code: "payload_too_large".into(),
            message: format!(
                "The project archive is {} MB; the limit is {} MB",
                bundle.bytes.len() / (1024 * 1024),
                crate::bundle::MAX_BYTES / (1024 * 1024)
            ),
            hint: Some("Leave data and model files out with .zyloraignore".into()),
            request_id: None,
        })
        .into());
    }
    Ok(bundle.bytes)
}

/// Print what the build has written since last time; returns how much has been shown.
async fn print_new_output(client: &ApiClient, deployment_id: &str, shown: usize) -> usize {
    let Ok(logs) = client
        .get::<serde_json::Value>(&format!("/v1/deployments/{deployment_id}/logs"))
        .await
    else {
        return shown;
    };
    let text = logs["logs"].as_str().unwrap_or_default();
    match new_output(text, shown) {
        Some(new) => {
            eprintln!("{}", new.trim_end());
            text.len()
        }
        None => shown,
    }
}

/// The part of `text` after the first `shown` bytes.
fn new_output(text: &str, shown: usize) -> Option<&str> {
    text.get(shown..).filter(|new| !new.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(functions: &str) -> config::ProjectConfig {
        crate::project::parse(&format!("[project]\nname='p'\n{functions}")).unwrap()
    }

    #[test]
    fn a_project_with_two_functions_needs_a_choice() {
        let two = project("[functions.b]\ngpu_type='l4'\n[functions.a]\ngpu_type='l4'\n");
        let error = resolve_function(&two, None).unwrap_err().to_string();
        assert!(error.contains("a, b"), "{error}");
        assert_eq!(resolve_function(&two, Some("b")).unwrap().0, "b");
        assert!(resolve_function(&two, Some("c")).is_err());
        let one = project("[functions.a]\ngpu_type='l4'\n");
        assert_eq!(resolve_function(&one, None).unwrap().0, "a");
    }

    #[test]
    fn only_new_build_output_is_printed() {
        assert_eq!(new_output("one\n", 0), Some("one\n"));
        assert_eq!(new_output("one\ntwo\n", 4), Some("two\n"));
        assert_eq!(new_output("one\n", 4), None);
        assert_eq!(new_output("x", 9), None);
    }
}
