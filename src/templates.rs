//! Project templates shipped inside the CLI.
//!
//! Each directory under `cli/templates/` holds a `zylora.template.toml` manifest and the files
//! it lists. Files use `{{name}}` placeholders for the project and the template's parameters.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Longest accepted parameter value.
const MAX_VALUE_LEN: usize = 200;

/// `(manifest, [(path, contents)])` for one built-in template.
type Source = (&'static str, &'static [(&'static str, &'static str)]);

macro_rules! template {
    ($dir:literal, [$($file:literal),+ $(,)?]) => {
        (
            include_str!(concat!("../templates/", $dir, "/zylora.template.toml")),
            &[$(($file, include_str!(concat!("../templates/", $dir, "/", $file)))),+],
        )
    };
}

const SOURCES: &[Source] = &[
    template!("hello", ["zylora.toml", "main.py"]),
    template!("llama-cpp", ["zylora.toml", "README.md"]),
    template!("vllm", ["zylora.toml", "README.md"]),
    template!("embeddings", ["zylora.toml", "README.md"]),
    template!(
        "pytorch",
        ["zylora.toml", "main.py", "requirements.txt", "README.md"]
    ),
    template!(
        "whisper",
        ["zylora.toml", "main.py", "requirements.txt", "README.md"]
    ),
    template!(
        "image",
        ["zylora.toml", "main.py", "requirements.txt", "README.md"]
    ),
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestFile {
    template: Meta,
    requirements: Requirements,
    #[serde(default)]
    params: Vec<Param>,
    files: Vec<FileEntry>,
}

/// Descriptive fields of a template.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    pub id: String,
    pub version: String,
    pub title: String,
    pub summary: String,
    pub category: String,
    /// `function`, `container` or `dockerfile`.
    pub mode: String,
    /// Whether this version has been deployed and called on a real GPU.
    pub gpu_tested: bool,
    /// A request the deployed function accepts, as JSON.
    #[serde(default, skip_serializing)]
    #[allow(dead_code)]
    pub example: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Requirements {
    gpu: Vec<String>,
}

/// A value the user can change with `--set name=value`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Param {
    pub name: String,
    pub description: String,
    /// `string` (default) or `int`.
    #[serde(rename = "type", default = "string_type")]
    pub kind: String,
    pub default: String,
    /// Curated choices the dashboard offers in a list. Any other value is still accepted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ParamOption>,
}

/// One curated choice for a template parameter.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ParamOption {
    pub value: String,
    pub label: String,
    /// One line on size, fit or caveats.
    #[serde(default)]
    pub note: String,
    /// Smallest GPU memory that runs it, in GB.
    #[serde(default)]
    pub min_vram_gb: u32,
}

fn string_type() -> String {
    "string".to_string()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileEntry {
    path: String,
}

/// A parsed built-in template.
#[derive(Debug, Serialize)]
pub struct Template {
    #[serde(flatten)]
    pub meta: Meta,
    /// Allowed GPU types, the recommended one first.
    pub gpus: Vec<String>,
    pub params: Vec<Param>,
    #[serde(skip)]
    files: Vec<(&'static str, &'static str)>,
}

/// Every built-in template.
pub fn all() -> Result<Vec<Template>> {
    SOURCES.iter().map(parse).collect()
}

/// The template called `id`, or an error listing the ones that exist.
pub fn find(id: &str) -> Result<Template> {
    let mut templates = all()?;
    let ids: Vec<String> = templates.iter().map(|t| t.meta.id.clone()).collect();
    let index = templates
        .iter()
        .position(|t| t.meta.id == id)
        .ok_or_else(|| {
            crate::error::CliError::NotFound(format!(
                "Unknown template '{id}' (available: {})",
                ids.join(", ")
            ))
        })?;
    Ok(templates.swap_remove(index))
}

fn parse((manifest, files): &Source) -> Result<Template> {
    let parsed: ManifestFile = toml::from_str(manifest).context("Invalid template manifest")?;
    let listed = parsed
        .files
        .iter()
        .map(|entry| {
            files
                .iter()
                .find(|(path, _)| *path == entry.path)
                .copied()
                .with_context(|| format!("Template file '{}' is not embedded", entry.path))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Template {
        meta: parsed.template,
        gpus: parsed.requirements.gpu,
        params: parsed.params,
        files: listed,
    })
}

impl Template {
    /// Produce the project files as `(path, contents)`.
    ///
    /// `project` and `function` must already be sanitised names. `gpu` defaults to the
    /// template's recommended type; `overrides` are `name=value` pairs.
    pub fn render(
        &self,
        project: &str,
        function: &str,
        gpu: Option<&str>,
        overrides: &[String],
    ) -> Result<Vec<(&'static str, String)>> {
        let gpu = match gpu {
            Some(gpu) if self.gpus.iter().any(|g| g == gpu) => gpu.to_string(),
            Some(gpu) => bail!(
                "Template '{}' does not support GPU '{gpu}' (supported: {})",
                self.meta.id,
                self.gpus.join(", ")
            ),
            None => self
                .gpus
                .first()
                .context("Template lists no GPU type")?
                .clone(),
        };

        let mut values: BTreeMap<&str, String> = self
            .params
            .iter()
            .map(|p| (p.name.as_str(), p.default.clone()))
            .collect();
        for pair in overrides {
            let (name, value) = pair
                .split_once('=')
                .with_context(|| format!("--set expects name=value, got '{pair}'"))?;
            let Some(param) = self.params.iter().find(|p| p.name == name) else {
                let names: Vec<&str> = self.params.iter().map(|p| p.name.as_str()).collect();
                bail!(
                    "Template '{}' has no parameter '{name}' (parameters: {})",
                    self.meta.id,
                    if names.is_empty() {
                        "none".to_string()
                    } else {
                        names.join(", ")
                    }
                );
            };
            param.check(value)?;
            values.insert(param.name.as_str(), value.to_string());
        }
        values.insert("project", project.to_string());
        values.insert("function", function.to_string());
        values.insert("gpu", gpu);

        Ok(self
            .files
            .iter()
            .map(|(path, contents)| {
                let rendered = values.iter().fold((*contents).to_string(), |text, (k, v)| {
                    text.replace(&format!("{{{{{k}}}}}"), v)
                });
                (*path, rendered)
            })
            .collect())
    }
}

impl Param {
    /// Values are pasted into TOML strings and shell examples, so quoting characters are refused.
    fn check(&self, value: &str) -> Result<()> {
        if value.is_empty() || value.len() > MAX_VALUE_LEN {
            bail!(
                "'{}' must be between 1 and {MAX_VALUE_LEN} characters",
                self.name
            );
        }
        if self.kind == "int" {
            if value.parse::<u32>().map_or(true, |n| n == 0) {
                bail!("'{}' must be a positive whole number", self.name);
            }
        } else if !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:".contains(c))
        {
            bail!(
                "'{}' may only contain letters, digits and - _ . / :",
                self.name
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ProjectConfig;

    fn file<'a>(files: &'a [(&str, String)], path: &str) -> &'a str {
        files
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, c)| c.as_str())
            .unwrap_or_default()
    }

    #[test]
    fn every_template_renders_a_deployable_project() {
        let templates = all().expect("manifests parse");
        assert!(!templates.is_empty());
        for template in templates {
            let files = template
                .render("demo", "demo", None, &[])
                .expect("defaults render");
            for (path, contents) in &files {
                // `{{` followed by a lowercase letter is an unfilled placeholder.
                let unfilled = contents
                    .split("{{")
                    .skip(1)
                    .any(|rest| rest.starts_with(|c: char| c.is_ascii_lowercase()));
                assert!(!unfilled, "{}: {path}", template.meta.id);
            }
            let config: ProjectConfig =
                toml::from_str(file(&files, "zylora.toml")).expect("valid zylora.toml");
            let function = config.functions.get("demo").expect("function table");
            assert_eq!(function.gpu_type, template.gpus[0]);
            assert_eq!(
                function.mode.as_deref().unwrap_or("function"),
                template.meta.mode
            );
            if template.meta.mode == "container" {
                assert!(function.image.is_some());
                assert!(function.port.is_some());
            } else {
                assert!(!function.entry_point.is_empty());
            }
        }
    }

    #[test]
    fn defaults_pass_their_own_validation() {
        for template in all().expect("manifests parse") {
            for param in &template.params {
                param.check(&param.default).expect("valid default");
            }
        }
    }

    #[test]
    fn set_and_gpu_override_the_defaults() {
        let files = find("vllm")
            .expect("template")
            .render("demo", "demo", Some("l40s"), &["model=org/m-1".to_string()])
            .expect("render");
        let toml = file(&files, "zylora.toml");
        assert!(toml.contains("\"org/m-1\""));
        assert!(toml.contains("gpu_type = \"l40s\""));
    }

    #[test]
    fn bad_input_is_refused() {
        let template = find("vllm").expect("template");
        for pair in [
            "model=a\", \"--trust-remote-code",
            "model=",
            "max_model_len=0",
            "max_model_len=many",
            "nope=1",
            "model",
        ] {
            assert!(
                template
                    .render("demo", "demo", None, &[pair.to_string()])
                    .is_err(),
                "{pair}"
            );
        }
        assert!(template.render("demo", "demo", Some("t4"), &[]).is_err());
        assert!(find("missing").is_err());
    }
}
