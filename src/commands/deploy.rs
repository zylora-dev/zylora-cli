use anyhow::{Context, Result};
use clap::Args;
use futures_util::StreamExt;
use serde::Deserialize;

use crate::client::ApiClient;
use crate::config;
use crate::error::{ApiErrorDetail, CliError};
use crate::output::OutputFormat;
use crate::style;

#[derive(Debug, Args)]
pub struct DeployArgs {
    /// Function name (defaults to first function in zylora.toml).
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
    let client = ApiClient::new(token)?;

    // Resolve function name
    let (fn_name, fn_config) = resolve_function(&project, args.function.as_deref())?;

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
        bundle_project(args.include_env_files)?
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
        if is_container || is_dockerfile {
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
    eprintln!("{}", style::dim("Build logs:"));

    // Stream build logs via SSE
    stream_build_logs(&client, deployment_id).await?;

    // Wait for the deployment to settle (Dockerfile builds take minutes).
    let wait_started = std::time::Instant::now();
    let mut last_status = String::new();
    let result: DeployResponse = loop {
        let current: DeployResponse = client
            .get(&format!("/v1/deployments/{deployment_id}"))
            .await?;
        if current.status != last_status {
            eprintln!("{}", style::dim(&format!("  status: {}", current.status)));
            last_status = current.status.clone();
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
    if result.status == "failed" {
        if let Ok(logs) = client
            .get::<serde_json::Value>(&format!("/v1/deployments/{deployment_id}/logs"))
            .await
        {
            if let Some(text) = logs["logs"].as_str().filter(|t| !t.is_empty()) {
                eprintln!("{}", style::dim("Build output:"));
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

/// Resolve which function to deploy from the project config.
fn resolve_function<'a>(
    project: &'a config::ProjectConfig,
    name: Option<&str>,
) -> Result<(String, &'a config::FunctionConfig)> {
    if let Some(name) = name {
        let config = project
            .functions
            .get(name)
            .with_context(|| format!("Function '{name}' not found in zylora.toml"))?;
        return Ok((name.to_string(), config));
    }

    // Default to the first (or only) function
    let (name, config) = project
        .functions
        .iter()
        .next()
        .context("No functions defined in zylora.toml")?;

    if project.functions.len() > 1 {
        eprintln!(
            "{}",
            style::warning(&format!(
                "Multiple functions found. Deploying '{name}'. Use --function to specify."
            ))
        );
    }

    Ok((name.clone(), config))
}

/// Bundle the current project directory into a tar.gz byte vector.
fn bundle_project(include_env_files: bool) -> Result<Vec<u8>> {
    use flate2::Compression;
    use flate2::write::GzEncoder;

    let cwd = std::env::current_dir()?;
    let ignore_patterns = load_ignore_patterns(&cwd);

    let mut buf = Vec::new();
    let mut skipped = Vec::new();
    {
        let encoder = GzEncoder::new(&mut buf, Compression::fast());
        let mut archive = tar::Builder::new(encoder);

        let mut rules = Rules {
            ignores: &ignore_patterns,
            include_env_files,
            skipped: &mut skipped,
        };
        add_files_to_tar(&cwd, &cwd, &mut rules, &mut archive)?;

        let encoder = archive.into_inner()?;
        encoder.finish()?;
    }

    if !skipped.is_empty() {
        skipped.sort();
        eprintln!(
            "{}",
            style::warning(&format!(
                "Not uploaded, because they usually hold secrets: {}. Set values with `zy secrets set` \
                 or `[env]` in zylora.toml, or pass --include-env-files.",
                skipped.join(", ")
            ))
        );
    }

    Ok(buf)
}

/// What stays out of the bundle, and what was left out for being an env file.
struct Rules<'a> {
    ignores: &'a [String],
    include_env_files: bool,
    skipped: &'a mut Vec<String>,
}

/// `.env`, `.env.local`, `prod.env` and the like. Example files carry no real values.
fn is_env_file(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let example = [".example", ".sample", ".template"]
        .iter()
        .any(|suffix| name.ends_with(suffix));
    !example && (name == ".env" || name.starts_with(".env.") || name.ends_with(".env"))
}

/// Recursively add files to the tar archive, respecting ignore patterns.
fn add_files_to_tar(
    base: &std::path::Path,
    dir: &std::path::Path,
    rules: &mut Rules<'_>,
    archive: &mut tar::Builder<flate2::write::GzEncoder<&mut Vec<u8>>>,
) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let relative = path
            .strip_prefix(base)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");

        if should_ignore(&relative, rules.ignores) {
            continue;
        }
        if !rules.include_env_files && is_env_file(&entry.file_name().to_string_lossy()) {
            rules.skipped.push(relative);
            continue;
        }

        if path.is_dir() {
            add_files_to_tar(base, &path, rules, archive)?;
        } else {
            archive
                .append_path_with_name(&path, &relative)
                .with_context(|| format!("Failed to add {relative} to archive"))?;
        }
    }
    Ok(())
}

fn load_ignore_patterns(dir: &std::path::Path) -> Vec<String> {
    let ignore_file = dir.join(".zyloraignore");
    if let Ok(content) = std::fs::read_to_string(ignore_file) {
        content
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .map(|l| l.trim().trim_end_matches('/').to_string())
            .collect()
    } else {
        // Default ignores
        vec![
            ".git".into(),
            "__pycache__".into(),
            ".venv".into(),
            "node_modules".into(),
        ]
    }
}

fn should_ignore(path: &str, patterns: &[String]) -> bool {
    for pattern in patterns {
        // Simple prefix/contains matching
        if path.starts_with(pattern) || path.contains(&format!("/{pattern}")) {
            return true;
        }
        // Glob-like extension matching (e.g., *.pyc)
        if let Some(ext) = pattern.strip_prefix("*.") {
            if path.ends_with(&format!(".{ext}")) {
                return true;
            }
        }
    }
    false
}

/// Stream SSE build logs from the engine.
async fn stream_build_logs(client: &ApiClient, deployment_id: &str) -> Result<()> {
    let resp = client
        .get_stream(
            &format!("/v1/deployments/{deployment_id}/logs/stream"),
            "text/event-stream",
        )
        .await;

    let resp = match resp {
        Ok(r) if r.status().is_success() => r,
        _ => {
            // SSE not available — fall back to polling
            eprintln!(
                "{}",
                style::dim("  (build log streaming not available — waiting for completion)")
            );
            return Ok(());
        }
    };

    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.context("Stream error")?;
        buffer.push_str(&String::from_utf8_lossy(&chunk));

        // Process complete SSE events
        while let Some(pos) = buffer.find("\n\n") {
            let event = buffer[..pos].to_string();
            buffer = buffer[pos + 2..].to_string();

            for line in event.lines() {
                if let Some(data) = line.strip_prefix("data: ") {
                    if data == "[DONE]" {
                        return Ok(());
                    }
                    eprintln!("  {data}");
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_files_are_recognised() {
        for name in [".env", ".ENV", ".env.local", ".env.production", "prod.env"] {
            assert!(is_env_file(name), "{name}");
        }
        for name in [
            ".env.example",
            ".env.sample",
            "env.py",
            "environment.yml",
            ".envrc",
        ] {
            assert!(!is_env_file(name), "{name}");
        }
    }
}
