//! The project archive `zy deploy` uploads.

use std::path::Path;

use anyhow::{Context, Result};
use flate2::Compression;
use flate2::write::GzEncoder;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// The largest archive the API takes.
pub const MAX_BYTES: usize = 100 * 1024 * 1024;

/// Left out when the project has no `.zyloraignore`.
const DEFAULT_IGNORES: &[&str] = &[".git/", "__pycache__/", ".venv/", "node_modules/"];

pub struct Bundle {
    pub bytes: Vec<u8>,
    /// Env files left out, for a warning.
    pub skipped: Vec<String>,
}

/// `.env`, `.env.local`, `prod.env` and the like. Example files carry no real values.
pub fn is_env_file(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let example = [".example", ".sample", ".template"]
        .iter()
        .any(|suffix| name.ends_with(suffix));
    !example && (name == ".env" || name.starts_with(".env.") || name.ends_with(".env"))
}

/// The rules of `.zyloraignore`, which reads like a `.gitignore`.
fn ignore_rules(root: &Path) -> Result<Gitignore> {
    let mut builder = GitignoreBuilder::new(root);
    let file = root.join(".zyloraignore");
    if file.is_file() {
        if let Some(error) = builder.add(&file) {
            return Err(error).context("Cannot read .zyloraignore");
        }
    } else {
        for line in DEFAULT_IGNORES {
            builder.add_line(None, line)?;
        }
    }
    builder.build().context("Invalid .zyloraignore")
}

struct Walk<'a> {
    root: &'a Path,
    rules: Gitignore,
    include_env_files: bool,
    /// Stands in for `requirements.txt`, so that file is not added from the project.
    replaced: bool,
    skipped: Vec<String>,
}

/// Pack the project at `root`. `requirements` is sent as `requirements.txt` when it names
/// another file.
pub fn build(root: &Path, include_env_files: bool, requirements: Option<&str>) -> Result<Bundle> {
    let requirements = requirements
        .map(|name| name.trim_start_matches("./"))
        .filter(|name| *name != "requirements.txt");
    let mut walk = Walk {
        root,
        rules: ignore_rules(root)?,
        include_env_files,
        replaced: requirements.is_some(),
        skipped: Vec::new(),
    };
    let mut bytes = Vec::new();
    {
        let mut archive = tar::Builder::new(GzEncoder::new(&mut bytes, Compression::fast()));
        walk.add(root, &mut archive)?;
        if let Some(name) = requirements {
            archive
                .append_path_with_name(root.join(name), "requirements.txt")
                .with_context(|| format!("Cannot read requirements_file '{name}'"))?;
        }
        archive.into_inner()?.finish()?;
    }
    walk.skipped.sort();
    Ok(Bundle {
        bytes,
        skipped: walk.skipped,
    })
}

impl Walk<'_> {
    fn add(
        &mut self,
        dir: &Path,
        archive: &mut tar::Builder<GzEncoder<&mut Vec<u8>>>,
    ) -> Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let relative = path
                .strip_prefix(self.root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let is_dir = path.is_dir();

            if is_env_file(&entry.file_name().to_string_lossy()) {
                if !self.include_env_files {
                    self.skipped.push(relative);
                    continue;
                }
                // Asked for: an ignore rule does not hold a file back. A folder named like one
                // (a virtualenv called `.env`) still follows the rules.
                if is_dir && self.rules.matched(&relative, true).is_ignore() {
                    continue;
                }
            } else if self.rules.matched(&relative, is_dir).is_ignore() {
                continue;
            }

            if is_dir {
                self.add(&path, archive)?;
            } else if !(self.replaced && relative == "requirements.txt") {
                archive
                    .append_path_with_name(&path, &relative)
                    .with_context(|| format!("Failed to add {relative} to archive"))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn project(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("zy-bundle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, contents) in files {
            let target = root.join(path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, contents).unwrap();
        }
        root
    }

    fn contents(bundle: &Bundle) -> std::collections::BTreeMap<String, String> {
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(&bundle.bytes[..]));
        archive
            .entries()
            .unwrap()
            .map(|entry| {
                let mut entry = entry.unwrap();
                let name = entry.path().unwrap().to_string_lossy().into_owned();
                let mut text = String::new();
                entry.read_to_string(&mut text).unwrap();
                (name, text)
            })
            .collect()
    }

    fn names(bundle: &Bundle) -> Vec<String> {
        contents(bundle).into_keys().collect()
    }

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

    #[test]
    fn a_rule_matches_names_not_prefixes() {
        let kept = [
            "builder.py",
            "build_model.py",
            "distance.py",
            "dist_utils/a.py",
            "build_tools/a.py",
            "sub/distributed.py",
            ".env.example",
            ".gitignore",
            ".github/ci.yml",
        ];
        let dropped = [
            "build/x.o",
            "sub/build/x.o",
            "dist/x.whl",
            ".git/config",
            "a.pyc",
        ];
        let mut files: Vec<(&str, &str)> = kept.iter().chain(&dropped).map(|f| (*f, "x")).collect();
        files.push((".zyloraignore", ".git/\nbuild/\ndist/\n*.pyc\n.env\n"));
        let root = project("rules", &files);

        let sent = names(&build(&root, false, None).unwrap());
        for name in kept {
            assert!(
                sent.iter().any(|s| s == name),
                "{name} missing from {sent:?}"
            );
        }
        for name in dropped {
            assert!(!sent.iter().any(|s| s == name), "{name} sent");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn include_env_files_sends_them_despite_the_ignore_file() {
        let root = project(
            "env",
            &[
                (".env", "A=1"),
                ("sub/.env", "B=1"),
                (".env.local", "C=1"),
                (".zyloraignore", ".env\n"),
            ],
        );
        let without = build(&root, false, None).unwrap();
        assert_eq!(without.skipped, [".env", ".env.local", "sub/.env"]);
        let sent = names(&build(&root, true, None).unwrap());
        for name in [".env", ".env.local", "sub/.env"] {
            assert!(sent.iter().any(|s| s == name), "{name}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_named_requirements_file_is_the_one_installed() {
        let root = project(
            "req",
            &[
                ("requirements.txt", "old"),
                ("requirements-gpu.txt", "new"),
                ("main.py", "x"),
            ],
        );
        let bundle = build(&root, false, Some("requirements-gpu.txt")).unwrap();
        assert_eq!(contents(&bundle)["requirements.txt"], "new");
        assert!(build(&root, false, Some("nope.txt")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
