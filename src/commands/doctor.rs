//! `zy doctor` - checks the setup before a deploy fails for a reason that is easy to fix.

use anyhow::{Result, bail};

use crate::client::ApiClient;
use crate::config::{self, FunctionConfig};
use crate::output::OutputFormat;

struct Report {
    problems: usize,
    /// Print each line as it is found; otherwise they are collected for JSON or YAML.
    text: bool,
    checks: Vec<serde_json::Value>,
}

impl Report {
    fn ok(&mut self, msg: &str) {
        self.add("ok", "  ok   ", msg);
    }
    fn warn(&mut self, msg: &str) {
        self.add("warn", "  warn ", msg);
    }
    fn fail(&mut self, msg: &str) {
        self.problems += 1;
        self.add("fail", "  FAIL ", msg);
    }
    fn section(&mut self, title: &str) {
        if self.text {
            println!("{title}");
        }
    }
    fn add(&mut self, level: &str, prefix: &str, msg: &str) {
        if self.text {
            println!("{prefix}{msg}");
        }
        self.checks
            .push(serde_json::json!({ "level": level, "message": msg }));
    }
}

pub async fn run(format: OutputFormat) -> Result<()> {
    let mut report = Report {
        problems: 0,
        text: format == OutputFormat::Table,
        checks: Vec::new(),
    };

    report.section("Account");
    let client = match config::require_token().and_then(ApiClient::new) {
        Ok(client) => Some(client),
        Err(_) => {
            report.fail("not logged in: run `zy login`");
            None
        }
    };
    let mut limits: Option<serde_json::Value> = None;
    if let Some(client) = &client {
        if let Ok(status) = client.get::<serde_json::Value>("/v1/account/status").await {
            if let Some(problem) = account_problem(&status) {
                report.fail(problem);
            }
        }
        match client.get::<serde_json::Value>("/v1/auth/me").await {
            Ok(_) => report.ok(&format!(
                "signed in, API reachable at {}",
                client.base_url()
            )),
            Err(e) => report.fail(&format!("API call failed: {e}")),
        }
        if let Ok(plan) = client.get::<serde_json::Value>("/v1/billing/plan").await {
            if let Some(tier) = plan.get("tier").and_then(|v| v.as_str()) {
                report.ok(&format!("plan: {tier}"));
            }
            limits = plan.get("limits").cloned();
        }
    }

    report.section("Project");
    let project = match config::load_project_config() {
        Ok(project) => {
            report.ok(&format!(
                "zylora.toml found (project {})",
                project.project.name
            ));
            Some(project)
        }
        Err(e) => {
            report.fail(&format!("{e:#}"));
            None
        }
    };

    let secrets: Option<Vec<String>> = match &client {
        Some(client) => client
            .get_list::<serde_json::Value>("/v1/secrets")
            .await
            .ok()
            .map(|list| {
                list.iter()
                    .filter_map(|s| s["name"].as_str().map(String::from))
                    .collect()
            }),
        None => None,
    };

    if let Some(project) = project {
        let dir = config::find_project_file()
            .ok()
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        if project.functions.is_empty() {
            report.fail("no [functions.*] section in zylora.toml");
        }
        let mut names: Vec<_> = project.functions.keys().collect();
        names.sort();
        for name in names {
            report.section(&format!("Function {name}"));
            let function = &project.functions[name];
            check_function(&mut report, &dir, function, limits.as_ref());
            if let (Some(listed), Some(stored)) = (&function.secrets, &secrets) {
                for secret in listed.iter().filter(|s| !stored.contains(s)) {
                    report.fail(&format!(
                        "no secret named {secret}: add it with `zy secrets set {secret}`"
                    ));
                }
            }
        }
    }

    if format != OutputFormat::Table {
        let summary = serde_json::json!({
            "checks": report.checks,
            "problems": report.problems,
        });
        crate::output::print_json(&summary, format)?;
    }
    if report.problems > 0 {
        bail!("{} problem(s) found", report.problems);
    }
    if format == OutputFormat::Table {
        println!("\nAll checks passed.");
    }
    Ok(())
}

/// What about the account itself stops runs from starting.
fn account_problem(status: &serde_json::Value) -> Option<&'static str> {
    if status["state"].as_str().is_some_and(|s| s != "active") {
        return Some("the account is suspended: see https://app.zylora.dev");
    }
    (status["verification_required"].as_bool() == Some(true)).then_some(
        "runs are refused until a card or UPI is verified: https://app.zylora.dev/billing",
    )
}

fn check_function(
    report: &mut Report,
    dir: &std::path::Path,
    f: &FunctionConfig,
    limits: Option<&serde_json::Value>,
) {
    let mode = f.mode.as_deref().unwrap_or("function");
    match mode {
        "function" => match f.entry_point.split_once(':') {
            Some((module, func)) if !module.is_empty() && !func.is_empty() => {
                let file = dir.join(format!("{}.py", module.replace('.', "/")));
                if file.exists() {
                    let source = std::fs::read_to_string(&file).unwrap_or_default();
                    if source.contains(&format!("def {func}")) {
                        report.ok(&format!("entry point {} found", f.entry_point));
                    } else {
                        report.fail(&format!(
                            "entry point {}: no `def {func}` in {}",
                            f.entry_point,
                            file.display()
                        ));
                    }
                } else {
                    report.fail(&format!(
                        "entry point {}: {} does not exist",
                        f.entry_point,
                        file.display()
                    ));
                }
            }
            _ => report.fail("entry_point must look like `main:handler`"),
        },
        "container" => {
            if f.image.as_deref().unwrap_or("").is_empty() {
                report.fail("mode = \"container\" needs `image`");
            } else {
                report.ok("image set");
            }
        }
        "dockerfile" => {
            let name = f.dockerfile.as_deref().unwrap_or("Dockerfile");
            if dir.join(name).exists() {
                report.ok(&format!("{name} found"));
            } else {
                report.fail(&format!("{name} not found in the project"));
            }
        }
        other => report.fail(&format!(
            "unknown mode \"{other}\" (function, container, dockerfile)"
        )),
    }

    for note in crate::project::unsupported(f) {
        if note.fatal {
            report.fail(&note.message);
        } else {
            report.warn(&note.message);
        }
    }
    if let Some(file) = f.requirements_file.as_deref() {
        if mode == "function" && !dir.join(file).is_file() {
            report.fail(&format!(
                "requirements_file {file} not found in the project"
            ));
        }
    }

    let Some(limits) = limits else {
        report.warn("plan limits unavailable; skipped plan checks");
        return;
    };
    let allowed = limits
        .get("gpus")
        .and_then(|v| v.as_array())
        .map(|g| g.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>())
        .unwrap_or_default();
    if allowed.contains(&f.gpu_type.as_str()) {
        report.ok(&format!("GPU {} is included in your plan", f.gpu_type));
    } else {
        report.fail(&format!(
            "GPU {} is not in your plan (allowed: {})",
            f.gpu_type,
            allowed.join(", ")
        ));
    }
    if let (Some(timeout), Some(max)) = (
        f.timeout_seconds,
        limits.get("max_timeout_seconds").and_then(|v| v.as_u64()),
    ) {
        if u64::from(timeout) > max {
            report.fail(&format!(
                "timeout_seconds {timeout} is above your plan's {max}"
            ));
        }
    }
    if mode != "function" && limits.get("custom_images").and_then(|v| v.as_bool()) == Some(false) {
        report.fail(&format!("{mode} mode is not included in your plan"));
    }
    if f.model_cache && limits.get("model_cache").and_then(|v| v.as_bool()) == Some(false) {
        report.fail("model_cache is not included in your plan");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unverified_account_does_not_pass() {
        let status = |v: serde_json::Value| account_problem(&v);
        assert!(
            status(serde_json::json!({"state": "active", "verification_required": true})).is_some()
        );
        assert!(status(serde_json::json!({"state": "suspended"})).is_some());
        assert!(
            status(serde_json::json!({"state": "active", "verification_required": false}))
                .is_none()
        );
    }
}
