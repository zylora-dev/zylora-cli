//! Reading `zylora.toml`, and what in it cannot be honoured.

use anyhow::{Context, Result};

use crate::config::{FunctionConfig, ProjectConfig};

/// The keys `[defaults]` may give to every function.
const DEFAULT_KEYS: &[&str] = &[
    "gpu_type",
    "runtime",
    "timeout_seconds",
    "min_instances",
    "max_instances",
];

/// Parse a project file, giving every function what `[defaults]` sets and it does not.
pub fn parse(contents: &str) -> Result<ProjectConfig> {
    let mut table: toml::Table = toml::from_str(contents)?;
    let defaults = table
        .get("defaults")
        .and_then(toml::Value::as_table)
        .cloned()
        .unwrap_or_default();
    if let Some(functions) = table.get_mut("functions").and_then(|f| f.as_table_mut()) {
        for (_, function) in functions.iter_mut() {
            let Some(function) = function.as_table_mut() else {
                continue;
            };
            for key in DEFAULT_KEYS {
                if let Some(value) = defaults.get(*key) {
                    function
                        .entry((*key).to_string())
                        .or_insert_with(|| value.clone());
                }
            }
        }
    }
    table
        .try_into()
        .context("A setting has the wrong type or is missing")
}

/// Something in a function's settings that will not work as written.
#[derive(Debug, PartialEq, Eq)]
pub struct Note {
    /// The deploy cannot go ahead.
    pub fatal: bool,
    pub message: String,
}

/// Settings Zylora cannot honour. Said out loud instead of being dropped.
pub fn unsupported(f: &FunctionConfig) -> Vec<Note> {
    let mut notes = Vec::new();
    let mode = f.mode.as_deref().unwrap_or("function");
    if f.gpu_count.is_some_and(|n| n != 1) {
        notes.push(Note {
            fatal: true,
            message: "gpu_count must be 1: multi-GPU functions are not available yet".into(),
        });
    }
    if mode == "function" {
        let other = [f.runtime.as_deref(), f.python_version.as_deref()]
            .into_iter()
            .flatten()
            .find(|v| !matches!(*v, "python312" | "3.12"));
        if let Some(version) = other {
            notes.push(Note {
                fatal: false,
                message: format!(
                    "functions run on Python 3.12, not {version}; use mode = \"dockerfile\" for another version"
                ),
            });
        }
        if f.concurrency.is_some_and(|n| n > 1) {
            notes.push(Note {
                fatal: false,
                message:
                    "concurrency is ignored in function mode: one instance takes one run at a time"
                        .into(),
            });
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
[project]
name = "p"

[defaults]
gpu_type = "l4"
max_instances = 2

[functions.a]
entry_point = "main:handler"

[functions.b]
entry_point = "main:handler"
gpu_type = "t4"
max_instances = 5
"#;

    #[test]
    fn defaults_fill_what_a_function_leaves_out() {
        let project = parse(FILE).unwrap();
        assert_eq!(project.functions["a"].gpu_type, "l4");
        assert_eq!(project.functions["a"].max_instances, Some(2));
        assert_eq!(project.functions["b"].gpu_type, "t4");
        assert_eq!(project.functions["b"].max_instances, Some(5));
    }

    #[test]
    fn settings_that_cannot_work_are_named() {
        let project = parse(
            "[project]\nname='p'\n[functions.a]\ngpu_type='l4'\ngpu_count=2\npython_version='3.13'\nconcurrency=4\n",
        )
        .unwrap();
        let notes = unsupported(&project.functions["a"]);
        assert_eq!(notes.len(), 3);
        assert_eq!(notes.iter().filter(|n| n.fatal).count(), 1);
        assert!(unsupported(&parse(FILE).unwrap().functions["a"]).is_empty());
    }
}
