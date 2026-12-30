use std::path::Path;

use anyhow::{Context, Result};
use clap::Args;

use crate::error::CliError;
use crate::output::OutputFormat;
use crate::{style, templates};

#[derive(Debug, Args)]
pub struct InitArgs {
    /// Project name (defaults to current directory name).
    #[arg(long)]
    pub name: Option<String>,

    /// Start from a built-in template (see `zy templates list`).
    #[arg(long, conflicts_with_all = ["image", "dockerfile", "entry_point"])]
    pub template: Option<String>,

    /// Set a template parameter, e.g. `--set model=org/name`. Repeatable.
    #[arg(long = "set", value_name = "NAME=VALUE", requires = "template")]
    pub set: Vec<String>,

    /// GPU type for the default function (default: l4, or the template's recommendation).
    #[arg(long)]
    pub gpu: Option<String>,

    /// Python entry point (e.g., main:handler).
    #[arg(long, default_value = "main:handler")]
    pub entry_point: String,

    /// Container mode: run this public image as-is instead of a Python function
    /// (e.g. ghcr.io/ggml-org/llama.cpp:server-cuda).
    #[arg(long)]
    pub image: Option<String>,

    /// Dockerfile mode: build the Dockerfile in this project instead of running a Python function.
    #[arg(long, conflicts_with = "image")]
    pub dockerfile: bool,

    /// Container mode: port the image listens on.
    #[arg(long, default_value_t = 8080)]
    pub port: u16,
}

pub async fn run(args: InitArgs, format: OutputFormat) -> Result<()> {
    let cwd = std::env::current_dir().context("Cannot determine current directory")?;

    // Check if already initialized
    if cwd.join("zylora.toml").exists() {
        anyhow::bail!("zylora.toml already exists in this directory. Remove it first to re-init.");
    }

    let project_name = args.name.unwrap_or_else(|| {
        cwd.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("my-project")
            .to_string()
    });

    if let Some(id) = &args.template {
        return init_from_template(
            &cwd,
            id,
            &project_name,
            args.gpu.as_deref(),
            &args.set,
            format,
        );
    }
    let gpu = args.gpu.as_deref().unwrap_or("l4");

    // Functions run on Python 3.12; another local version is worth saying out loud.
    let python_version = detect_python_version();
    let function_name = sanitize_name(&project_name);
    let quoted_name = quoted(&project_name);

    // Generate zylora.toml
    let toml_content = if args.dockerfile {
        format!(
            r#"[project]
name = {quoted_name}

[functions.{fn_name}]
mode = "dockerfile"
dockerfile = "Dockerfile"
gpu_type = {gpu}
port = {port}
health_path = "/health"
invoke_path = "/"
timeout_seconds = 300
min_instances = 0
max_instances = 1
"#,
            fn_name = function_name,
            gpu = quoted(gpu),
            port = args.port,
        )
    } else if let Some(image) = &args.image {
        format!(
            r#"[project]
name = {quoted_name}

[functions.{fn_name}]
mode = "container"
image = {image}
gpu_type = {gpu}
port = {port}
# Arguments passed to the image, e.g. for llama.cpp:
# command = ["--hf-repo", "Qwen/Qwen2.5-0.5B-Instruct-GGUF", "--hf-file", "qwen2.5-0.5b-instruct-q4_k_m.gguf", "--host", "0.0.0.0", "--port", "8080", "-ngl", "99"]
health_path = "/health"
invoke_path = "/v1/chat/completions"
model_cache = true
timeout_seconds = 300
min_instances = 0
max_instances = 1
"#,
            fn_name = function_name,
            image = quoted(image),
            gpu = quoted(gpu),
            port = args.port,
        )
    } else {
        format!(
            r#"[project]
name = {quoted_name}

[functions.{fn_name}]
entry_point = {entry_point}
gpu_type = {gpu}
runtime = "python312"
timeout_seconds = 300
min_instances = 0
max_instances = 10
"#,
            fn_name = function_name,
            entry_point = quoted(&args.entry_point),
            gpu = quoted(gpu),
        )
    };

    // A function needs code: give first-time users something that deploys as-is.
    if args.dockerfile && !cwd.join("Dockerfile").exists() {
        std::fs::write(
            cwd.join("Dockerfile"),
            "FROM python:3.12-slim\nWORKDIR /app\nCOPY . .\nEXPOSE 8080\nCMD [\"python\", \"-m\", \"http.server\", \"8080\"]\n",
        )
        .context("Failed to write Dockerfile")?;
    }
    if args.image.is_none() && !args.dockerfile && !cwd.join("main.py").exists() {
        std::fs::write(
            cwd.join("main.py"),
            "def handler(name: str = \"world\") -> dict:\n    return {\"hello\": name}\n",
        )
        .context("Failed to write main.py")?;
    }

    std::fs::write(cwd.join("zylora.toml"), &toml_content)
        .context("Failed to write zylora.toml")?;

    write_ignore_file(&cwd)?;

    if format != OutputFormat::Table {
        let summary = serde_json::json!({ "project": project_name, "function": function_name });
        return crate::output::print_json(&summary, format);
    }
    println!(
        "{}",
        style::success(&format!("Project initialized: {project_name}"))
    );
    println!();
    println!("Created:");
    println!("  zylora.toml     - project configuration");
    println!("  .zyloraignore   - files to exclude from deploy");
    println!();
    println!("Next steps:");
    println!("  1. Edit your function code");
    println!("  2. Run `zy deploy` to deploy");

    if let Some(version) = python_version.filter(|v| v != "3.12") {
        println!(
            "{}",
            style::dim(&format!(
                "  Your Python is {version}; functions run on Python 3.12."
            ))
        );
    }

    Ok(())
}

/// Add a `.zyloraignore` unless the project already has one.
fn write_ignore_file(cwd: &Path) -> Result<()> {
    let ignore_content = r#"# Zylora ignore file (like .dockerignore)
.git/
.venv/
__pycache__/
*.pyc
.mypy_cache/
.ruff_cache/
node_modules/
*.egg-info/
dist/
build/
.pytest_cache/
"#;

    if !cwd.join(".zyloraignore").exists() {
        std::fs::write(cwd.join(".zyloraignore"), ignore_content)
            .context("Failed to write .zyloraignore")?;
    }

    Ok(())
}

/// Write a built-in template's files. Files that already exist are left alone.
fn init_from_template(
    cwd: &Path,
    id: &str,
    project_name: &str,
    gpu: Option<&str>,
    set: &[String],
    format: OutputFormat,
) -> Result<()> {
    let template = templates::find(id)?;
    // The name goes into TOML, so only the sanitised form is used.
    let name = sanitize_name(project_name);
    let files = template
        .render(&name, &name, gpu, set)
        .map_err(|e| CliError::Usage(format!("{e:#}")))?;

    let mut created = Vec::new();
    let mut kept = Vec::new();
    for (path, contents) in files {
        let target = cwd.join(path);
        if target.exists() {
            kept.push(path);
            continue;
        }
        std::fs::write(&target, contents).with_context(|| format!("Failed to write {path}"))?;
        created.push(path);
    }
    write_ignore_file(cwd)?;

    if format != OutputFormat::Table {
        let summary = serde_json::json!({
            "project": name,
            "function": name,
            "template": id,
            "created": created,
            "kept": kept,
        });
        return crate::output::print_json(&summary, format);
    }
    println!(
        "{}",
        style::success(&format!("Project initialized from '{id}'"))
    );
    println!("Created: {}", created.join(", "));
    if !kept.is_empty() {
        println!(
            "{}",
            style::warning(&format!("Kept your existing {}", kept.join(", ")))
        );
    }
    if template.meta.mode != "function" {
        println!("This template needs the Hacker plan or higher.");
    }
    if !template.meta.gpu_tested {
        println!(
            "{}",
            style::warning("This template has not been tested on a real GPU yet.")
        );
    }
    println!("Next: run `zy deploy`.");
    Ok(())
}

/// Try to detect the Python version in the current environment.
fn detect_python_version() -> Option<String> {
    let output = std::process::Command::new("python3")
        .args(["--version"])
        .output()
        .or_else(|_| {
            std::process::Command::new("python")
                .args(["--version"])
                .output()
        })
        .ok()?;

    let version_str = String::from_utf8_lossy(&output.stdout);
    // "Python 3.12.4" → "3.12"
    let version = version_str.trim().strip_prefix("Python ")?;
    let parts: Vec<&str> = version.split('.').collect();
    if parts.len() >= 2 {
        Some(format!("{}.{}", parts[0], parts[1]))
    } else {
        None
    }
}

/// Sanitize a project name to a valid function name: ASCII letters, digits and single hyphens.
fn sanitize_name(name: &str) -> String {
    let words = name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let short: String = words.chars().take(48).collect();
    match short.trim_end_matches('-') {
        "" => "my-function".to_string(),
        name => name.to_string(),
    }
}

/// `value` as a TOML string, quotes included.
fn quoted(value: &str) -> String {
    toml::Value::String(value.to_string()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_project_name() {
        assert_eq!(sanitize_name("My Project"), "my-project");
        assert_eq!(sanitize_name("ml_pipeline_v2"), "ml-pipeline-v2");
        assert_eq!(sanitize_name("--test--"), "test");
        assert_eq!(sanitize_name("dep é 日本 space"), "dep-space");
        assert_eq!(sanitize_name("!!!"), "my-function");
        assert_eq!(sanitize_name("日本"), "my-function");
    }

    #[test]
    fn any_name_makes_a_project_file_that_parses() {
        for name in [r#"a "quoted" name"#, r"back\slash", "日本\nline"] {
            let text = format!(
                "[project]\nname = {}\n[functions.{}]\ngpu_type = 'l4'\n",
                quoted(name),
                sanitize_name(name)
            );
            let project = crate::project::parse(&text).unwrap();
            assert_eq!(project.project.name, name);
        }
    }
}
