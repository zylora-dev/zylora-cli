use std::path::Path;

use anyhow::{Context, Result};
use clap::Args;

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

pub async fn run(args: InitArgs) -> Result<()> {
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
        return init_from_template(&cwd, id, &project_name, args.gpu.as_deref(), &args.set);
    }
    let gpu = args.gpu.as_deref().unwrap_or("l4");

    // Detect Python environment
    let python_version = detect_python_version();
    let runtime = python_version
        .as_ref()
        .map(|v| clamp_runtime(v))
        .unwrap_or_else(|| "python312".into());

    // Generate zylora.toml
    let toml_content = if args.dockerfile {
        format!(
            r#"[project]
name = "{project_name}"

[functions.{fn_name}]
mode = "dockerfile"
dockerfile = "Dockerfile"
gpu_type = "{gpu}"
port = {port}
health_path = "/health"
invoke_path = "/"
timeout_seconds = 300
min_instances = 0
max_instances = 1
"#,
            fn_name = sanitize_name(&project_name),
            gpu = gpu,
            port = args.port,
        )
    } else if let Some(image) = &args.image {
        format!(
            r#"[project]
name = "{project_name}"

[functions.{fn_name}]
mode = "container"
image = "{image}"
gpu_type = "{gpu}"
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
            fn_name = sanitize_name(&project_name),
            gpu = gpu,
            port = args.port,
        )
    } else {
        format!(
            r#"[project]
name = "{project_name}"

[functions.{fn_name}]
entry_point = "{entry_point}"
gpu_type = "{gpu}"
runtime = "{runtime}"
timeout_seconds = 300
min_instances = 0
max_instances = 10
"#,
            fn_name = sanitize_name(&project_name),
            entry_point = args.entry_point,
            gpu = gpu,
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

    if let Some(version) = &python_version {
        let msg = if runtime == format!("python{version}")
            || runtime == format!("python3.{}", version.split('.').nth(1).unwrap_or(""))
        {
            format!("  Detected Python {version}")
        } else {
            format!("  Detected Python {version} → using runtime {runtime} (latest supported)")
        };
        println!("{}", style::dim(&msg));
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
.env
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
) -> Result<()> {
    let template = templates::find(id)?;
    // The name goes into TOML, so only the sanitised form is used.
    let name = sanitize_name(project_name);
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        anyhow::bail!("Pass --name using letters, digits and hyphens.");
    }
    let files = template.render(&name, &name, gpu, set)?;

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

/// Map a detected Python version string ("3.12", "3.14", …) to the closest
/// supported Zylora runtime identifier. Versions newer than the latest
/// supported runtime are clamped down to avoid a 400 from the engine.
fn clamp_runtime(version: &str) -> String {
    const SUPPORTED: &[(&str, &str)] = &[
        ("3.10", "python310"),
        ("3.11", "python311"),
        ("3.12", "python312"),
        ("3.13", "python313"),
    ];
    // Exact match first
    for (v, rt) in SUPPORTED {
        if version == *v {
            return rt.to_string();
        }
    }
    // Unknown / future version - clamp to latest supported
    "python313".to_string()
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

/// Sanitize a project name to a valid function name (lowercase, hyphens).
fn sanitize_name(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_project_name() {
        assert_eq!(sanitize_name("My Project"), "my-project");
        assert_eq!(sanitize_name("ml_pipeline_v2"), "ml-pipeline-v2");
        assert_eq!(sanitize_name("--test--"), "test");
    }
}
