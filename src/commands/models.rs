//! `zy models`: upload model files, share traffic between versions and fetch them back.
//! Files go straight to storage through signed links; the API never carries them.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use futures_util::{StreamExt, TryStreamExt, stream};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::client::ApiClient;
use crate::config;
use crate::error::CliError;
use crate::output::OutputFormat;
use crate::style;

/// Parts of a large file sent at the same time; each is held in memory while it is sent.
const PARTS_AT_ONCE: usize = 3;

#[derive(Debug, Subcommand)]
pub enum ModelsCommand {
    /// Upload a model (a directory or one file) as a new version.
    Push {
        /// Model directory or file.
        path: String,

        /// Model name; created when it does not exist yet.
        #[arg(long)]
        name: String,

        /// Upload every file, not only weights and their config and tokenizer files.
        #[arg(long)]
        all: bool,
    },

    /// List models.
    List,

    /// List a model's versions.
    Versions {
        /// Model name.
        name: String,
    },

    /// Give a version a share of new runs.
    Promote {
        /// Model name:version (e.g., my-model:v3).
        target: String,

        /// Percentage of new runs (1-100); the other live versions share the rest.
        #[arg(long, default_value_t = 100)]
        traffic: u8,
    },

    /// Download a version's files.
    Download {
        /// Model name:version.
        target: String,

        /// Directory to put the files in (default: the current one).
        #[arg(long, short)]
        dir: Option<String>,
    },

    /// Delete a model and its files.
    Delete {
        /// Model name.
        name: String,
    },
}

#[derive(Debug, Serialize, tabled::Tabled)]
struct ModelRow {
    name: String,
    versions: i64,
    live: String,
    size: String,
    created_at: String,
}

#[derive(Debug, Serialize, tabled::Tabled)]
struct VersionRow {
    version: String,
    size: String,
    format: String,
    traffic: String,
    created_at: String,
}

#[derive(Debug, Deserialize)]
struct Page<T> {
    data: Vec<T>,
}

#[derive(Debug, Deserialize)]
struct Model {
    id: String,
    name: String,
    created_at: String,
    #[serde(default)]
    usage: Option<Usage>,
}

#[derive(Debug, Deserialize)]
struct Usage {
    version_count: i64,
    total_size_bytes: i64,
    live_version: Option<i32>,
}

#[derive(Debug, Deserialize)]
struct Version {
    version: i32,
    size_bytes: i64,
    format: Option<String>,
    traffic_percentage: i32,
    created_at: String,
}

#[derive(Debug, Clone, Serialize)]
struct FileEntry {
    path: String,
    size_bytes: u64,
    sha256: String,
}

#[derive(Debug, Deserialize)]
struct Upload {
    upload_id: String,
    files: Vec<FileUpload>,
}

#[derive(Debug, Deserialize)]
struct FileUpload {
    path: String,
    skip: bool,
    url: Option<String>,
    multipart: Option<Multipart>,
}

#[derive(Debug, Deserialize)]
struct Multipart {
    upload_id: String,
    part_size: u64,
    part_urls: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Download {
    files: Vec<DownloadFile>,
}

#[derive(Debug, Deserialize)]
struct DownloadFile {
    path: String,
    size_bytes: u64,
    sha256: String,
    url: String,
}

pub async fn run(cmd: ModelsCommand, format: OutputFormat, yes: bool) -> Result<()> {
    let token = config::require_token()?;
    let client = ApiClient::new(token)?;

    match cmd {
        ModelsCommand::Push { path, name, all } => push(&client, &path, &name, all, format).await,
        ModelsCommand::List => list(&client, format).await,
        ModelsCommand::Versions { name } => versions(&client, &name, format).await,
        ModelsCommand::Promote { target, traffic } => {
            promote(&client, &target, traffic, yes, format).await
        }
        ModelsCommand::Download { target, dir } => {
            download(&client, &target, dir.as_deref(), format).await
        }
        ModelsCommand::Delete { name } => delete(&client, &name, yes, format).await,
    }
}

async fn find(client: &ApiClient, name: &str) -> Result<Option<Model>> {
    let page: Page<Model> = client.get("/v1/models?per_page=200").await?;
    Ok(page.data.into_iter().find(|model| model.name == name))
}

async fn existing(client: &ApiClient, name: &str) -> Result<Model> {
    find(client, name).await?.ok_or_else(|| {
        CliError::NotFound(format!(
            "You have no model named \"{name}\" (see `zy models list`)"
        ))
        .into()
    })
}

/// Signed links carry their own permission: the API token must not go with them. A large file may
/// take longer than any fixed limit, so there is no overall timeout.
fn storage_client() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .tcp_keepalive(Duration::from_secs(60))
}

async fn push(
    client: &ApiClient,
    path: &str,
    name: &str,
    all: bool,
    format: OutputFormat,
) -> Result<()> {
    let files = scan(Path::new(path), all)?;
    if files.is_empty() {
        bail!("No model files found in {path} (--all uploads every file)");
    }

    let spinner = style::spinner();
    spinner.set_message("Computing checksums...");
    let mut entries = Vec::with_capacity(files.len());
    let mut sources: HashMap<String, PathBuf> = HashMap::new();
    for (relative, source) in files {
        let (sha256, size_bytes) = sha256_file(&source)?;
        if size_bytes == 0 {
            continue;
        }
        sources.insert(relative.clone(), source);
        entries.push(FileEntry {
            path: relative,
            size_bytes,
            sha256,
        });
    }
    spinner.finish_and_clear();

    let model_id = match find(client, name).await? {
        Some(model) => model.id,
        None => {
            let created: Model = client.post("/v1/models", &json!({ "name": name })).await?;
            created.id
        }
    };
    let upload: Upload = client
        .post(
            &format!("/v1/models/{model_id}/uploads"),
            &json!({ "files": entries }),
        )
        .await?;

    let total: u64 = entries.iter().map(|file| file.size_bytes).sum();
    let sizes: HashMap<&str, u64> = entries
        .iter()
        .map(|file| (file.path.as_str(), file.size_bytes))
        .collect();
    let new_bytes: u64 = upload
        .files
        .iter()
        .filter(|file| !file.skip)
        .filter_map(|file| sizes.get(file.path.as_str()))
        .sum();
    eprintln!(
        "{} files ({}), {} to upload",
        entries.len(),
        human_size(total),
        human_size(new_bytes)
    );

    // No read timeout: on a slow line the answer to a large part comes many minutes later.
    let http = storage_client().build()?;
    let bar = style::progress_bar(new_bytes);
    let mut finished = Vec::new();
    for file in &upload.files {
        if file.skip {
            continue;
        }
        let source = sources
            .get(&file.path)
            .with_context(|| format!("The server asked for an unknown file: {}", file.path))?;
        let size = sizes[file.path.as_str()];
        bar.set_message(file.path.clone());
        if let Some(url) = &file.url {
            put(&http, url, source, 0, size).await?;
            bar.inc(size);
        } else if let Some(multipart) = &file.multipart {
            let parts: Vec<Value> = stream::iter(multipart.part_urls.iter().enumerate())
                .map(|(index, url)| {
                    let (http, bar) = (&http, &bar);
                    async move {
                        let offset = index as u64 * multipart.part_size;
                        let length = multipart.part_size.min(size.saturating_sub(offset));
                        let etag = put(http, url, source, offset, length).await?;
                        bar.inc(length);
                        anyhow::Ok(json!({ "number": index + 1, "etag": etag }))
                    }
                })
                .buffered(PARTS_AT_ONCE)
                .try_collect()
                .await?;
            finished.push(json!({
                "path": file.path,
                "upload_id": multipart.upload_id,
                "parts": parts,
            }));
        }
    }
    bar.finish_and_clear();

    let version: Version = client
        .post(
            &format!(
                "/v1/models/{model_id}/uploads/{}/complete",
                upload.upload_id
            ),
            &json!({ "multipart": finished }),
        )
        .await?;

    let live = if version.traffic_percentage > 0 {
        "live".to_string()
    } else {
        format!(
            "not live yet: zy models promote {name}:v{}",
            version.version
        )
    };
    crate::output::done(
        format,
        &format!(
            "Pushed {name} v{} ({} files, {}), {live}",
            version.version,
            entries.len(),
            human_size(total)
        ),
        json!({
            "model": name,
            "version": version.version,
            "files": entries.len(),
            "bytes": total,
            "traffic_percentage": version.traffic_percentage,
        }),
    )
}

/// `PUT` part of a file, three tries. Returns the `ETag` storage gave it.
async fn put(
    http: &reqwest::Client,
    url: &str,
    source: &Path,
    offset: u64,
    length: u64,
) -> Result<String> {
    let mut failure = String::new();
    for attempt in 1..=3 {
        let mut bytes = vec![0; usize::try_from(length)?];
        let mut file = std::fs::File::open(source)
            .with_context(|| format!("Cannot open {}", source.display()))?;
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut bytes)
            .with_context(|| format!("{} changed while uploading", source.display()))?;
        // The URL is a credential: errors are reported without it.
        match http.put(url).body(bytes).send().await {
            Ok(response) if response.status().is_success() => {
                return Ok(response
                    .headers()
                    .get("etag")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or_default()
                    .to_string());
            }
            Ok(response) => failure = format!("HTTP {}", response.status()),
            Err(error) => failure = error.without_url().to_string(),
        }
        tokio::time::sleep(Duration::from_secs(attempt * 2)).await;
    }
    bail!("Upload of {} failed: {failure}", source.display())
}

async fn list(client: &ApiClient, format: OutputFormat) -> Result<()> {
    let page: Page<Value> = client.get("/v1/models?per_page=200").await?;
    // Scripts get the API's own objects; the table gets readable sizes.
    if format != OutputFormat::Table {
        return crate::output::print_json(&Value::Array(page.data), format);
    }
    let rows: Vec<ModelRow> = parsed::<Model>(page.data)?
        .into_iter()
        .map(|model| {
            let usage = model.usage;
            ModelRow {
                name: model.name,
                versions: usage.as_ref().map_or(0, |u| u.version_count),
                live: usage
                    .as_ref()
                    .and_then(|u| u.live_version)
                    .map_or_else(|| "-".to_string(), |v| format!("v{v}")),
                size: human_size(
                    usage.map_or(0, |u| u64::try_from(u.total_size_bytes).unwrap_or(0)),
                ),
                created_at: model.created_at,
            }
        })
        .collect();
    crate::output::print_list(&rows, format)
}

async fn versions(client: &ApiClient, name: &str, format: OutputFormat) -> Result<()> {
    let model = existing(client, name).await?;
    let page: Page<Value> = client
        .get(&format!("/v1/models/{}/versions", model.id))
        .await?;
    if format != OutputFormat::Table {
        return crate::output::print_json(&Value::Array(page.data), format);
    }
    let rows: Vec<VersionRow> = parsed::<Version>(page.data)?
        .into_iter()
        .map(|v| VersionRow {
            version: format!("v{}", v.version),
            size: human_size(u64::try_from(v.size_bytes).unwrap_or(0)),
            format: v.format.unwrap_or_else(|| "-".to_string()),
            traffic: format!("{}%", v.traffic_percentage),
            created_at: v.created_at,
        })
        .collect();
    crate::output::print_list(&rows, format)
}

fn parsed<T: serde::de::DeserializeOwned>(items: Vec<Value>) -> Result<Vec<T>> {
    items
        .into_iter()
        .map(|item| serde_json::from_value(item).context("Failed to parse response"))
        .collect()
}

async fn promote(
    client: &ApiClient,
    target: &str,
    traffic: u8,
    yes: bool,
    format: OutputFormat,
) -> Result<()> {
    let (name, version) = parse_target(target)?;
    let model = existing(client, name).await?;

    let question = format!("Send {traffic}% of new runs to {name}:v{version}?");
    if !crate::contract::confirm(yes, &question, true)? {
        eprintln!("Cancelled.");
        return Ok(());
    }

    client
        .post_no_response(
            &format!("/v1/models/{}/versions/{version}/promote", model.id),
            &json!({ "traffic_percentage": traffic }),
        )
        .await?;

    crate::output::done(
        format,
        &format!("{name}:v{version} → {traffic}% of new runs"),
        json!({ "model": name, "version": version, "traffic_percentage": traffic }),
    )
}

async fn download(
    client: &ApiClient,
    target: &str,
    dir: Option<&str>,
    format: OutputFormat,
) -> Result<()> {
    let (name, version) = parse_target(target)?;
    let model = existing(client, name).await?;
    let out_dir = dir.unwrap_or(".");
    let info: Download = client
        .get(&format!(
            "/v1/models/{}/versions/{version}/download",
            model.id
        ))
        .await?;

    let downloads = || storage_client().read_timeout(Duration::from_secs(600));
    let http = downloads().build()?;
    // For a network whose IPv6 route fails, like the API client.
    let http_v4 = downloads()
        .local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
        .build()?;
    let bar = style::progress_bar(info.files.iter().map(|f| f.size_bytes).sum());
    for file in &info.files {
        let destination = Path::new(out_dir).join(safe_path(&file.path)?);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        bar.set_message(file.path.clone());
        let partial = destination.with_extension("part");
        let digest = fetch(&[&http, &http_v4], &file.url, &partial, &bar)
            .await
            .with_context(|| format!("Download of {} failed", file.path))?;
        if digest != file.sha256 {
            std::fs::remove_file(&partial)?;
            bail!("{} does not match its checksum", file.path);
        }
        std::fs::rename(&partial, &destination)?;
    }
    bar.finish_and_clear();

    crate::output::done(
        format,
        &format!(
            "Downloaded {name}:v{version} to {out_dir} ({} files)",
            info.files.len()
        ),
        json!({ "model": name, "version": version, "directory": out_dir, "files": info.files.len() }),
    )
}

/// Download `url` into `target`, three tries, the later ones over the other client.
/// Returns the file's checksum.
async fn fetch(
    clients: &[&reqwest::Client],
    url: &str,
    target: &Path,
    bar: &indicatif::ProgressBar,
) -> Result<String> {
    let before = bar.position();
    let mut attempt = 0;
    loop {
        attempt += 1;
        bar.set_position(before);
        let http = clients[usize::from(attempt > 1).min(clients.len() - 1)];
        match fetch_once(http, url, target, bar).await {
            Ok(digest) => return Ok(digest),
            Err(error) if attempt >= 3 => return Err(error),
            Err(_) => tokio::time::sleep(Duration::from_secs(attempt * 2)).await,
        }
    }
}

async fn fetch_once(
    http: &reqwest::Client,
    url: &str,
    target: &Path,
    bar: &indicatif::ProgressBar,
) -> Result<String> {
    // The URL is a credential: errors are reported without it, but with their cause.
    let response = http
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(reqwest::Error::without_url)?;
    let mut body = response.bytes_stream();
    let mut out = tokio::fs::File::create(target).await?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(reqwest::Error::without_url)?;
        hasher.update(&chunk);
        out.write_all(&chunk).await?;
        bar.inc(chunk.len() as u64);
    }
    out.flush().await?;
    Ok(hex(&hasher.finalize()))
}

async fn delete(client: &ApiClient, name: &str, yes: bool, format: OutputFormat) -> Result<()> {
    let model = existing(client, name).await?;
    let question = format!("Delete {name} and all its versions?");
    if !crate::contract::confirm(yes, &question, false)? {
        eprintln!("Cancelled.");
        return Ok(());
    }
    client.delete(&format!("/v1/models/{}", model.id)).await?;
    crate::output::done(
        format,
        &format!("Deleted {name}"),
        json!({ "model": name, "deleted": true }),
    )
}

// ── Helpers ──────────────────────────────────────────────────────────────────

/// Extensions of weights and of the config and tokenizer files that go with them.
const MODEL_EXTENSIONS: &[&str] = &[
    "safetensors",
    "gguf",
    "bin",
    "onnx",
    "pt",
    "pth",
    "h5",
    "pb",
    "ckpt",
    "json",
    "txt",
    "model",
    "jinja",
    "tiktoken",
];

/// The files to upload as `(path inside the model, file on disk)`. Hidden files and folders are
/// never taken: that is where keys and `.env` files live.
fn scan(root: &Path, all: bool) -> Result<Vec<(String, PathBuf)>> {
    if root.is_file() {
        let name = root
            .file_name()
            .and_then(|n| n.to_str())
            .context("The file name is not text")?;
        return Ok(vec![(name.to_string(), root.to_path_buf())]);
    }
    if !root.is_dir() {
        bail!("Not a file or directory: {}", root.display());
    }
    let mut files = Vec::new();
    scan_dir(root, root, all, &mut files)?;
    files.sort();
    Ok(files)
}

fn scan_dir(base: &Path, dir: &Path, all: bool, files: &mut Vec<(String, PathBuf)>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') || name.ends_with(".env") || name == "__pycache__" {
            continue;
        }
        if path.is_dir() {
            scan_dir(base, &path, all, files)?;
            continue;
        }
        let wanted = all
            || path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| MODEL_EXTENSIONS.contains(&e));
        if wanted {
            let relative = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            files.push((relative, path));
        }
    }
    Ok(())
}

/// A path from the server, kept inside the output directory.
fn safe_path(path: &str) -> Result<&Path> {
    let parsed = Path::new(path);
    if path.is_empty()
        || !parsed
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        bail!("Unsafe file path from the server: {path}");
    }
    Ok(parsed)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_file(path: &Path) -> Result<(String, u64)> {
    let mut file =
        std::fs::File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut size = 0;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hasher.update(&buffer[..read]);
    }
    Ok((hex(&hasher.finalize()), size))
}

fn human_size(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.1} MB")
    }
}

/// `name:v3` or `name:3`.
fn parse_target(target: &str) -> Result<(&str, u32)> {
    let parsed = target.split_once(':').and_then(|(name, version)| {
        let number = version.strip_prefix('v').unwrap_or(version);
        Some((name, number.parse().ok()?))
    });
    parsed.ok_or_else(|| {
        CliError::Usage("Invalid target format. Expected name:version (e.g., my-model:v3)".into())
            .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_name_a_version() {
        assert_eq!(parse_target("my-model:v3").unwrap(), ("my-model", 3));
        assert_eq!(parse_target("my-model:3").unwrap(), ("my-model", 3));
        assert!(parse_target("no-version").is_err());
        assert!(parse_target("m:latest").is_err());
    }

    #[tokio::test]
    async fn a_dropped_download_is_tried_again() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        tokio::spawn(async move {
            // The first connection is dropped, the second is answered.
            drop(listener.accept().await.unwrap());
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1024];
            let _ = socket.read(&mut request).await;
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi")
                .await;
        });
        let target = std::env::temp_dir().join(format!("zy-fetch-{}", std::process::id()));
        let http = reqwest::Client::new();
        let digest = fetch(&[&http], &url, &target, &indicatif::ProgressBar::hidden())
            .await
            .unwrap();
        assert_eq!(digest, hex(&Sha256::digest(b"hi")));
        std::fs::remove_file(target).unwrap();
    }

    #[test]
    fn downloads_stay_inside_the_output_folder() {
        assert!(safe_path("sub/model.bin").is_ok());
        for bad in ["", "../x", "a/../../x", "/etc/passwd"] {
            assert!(safe_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hidden_and_env_files_are_never_uploaded() {
        let dir = std::env::temp_dir().join(format!("zy-models-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::create_dir_all(dir.join("tokenizer")).unwrap();
        for file in [
            "model.safetensors",
            "tokenizer/vocab.json",
            ".env",
            "prod.env",
            ".git/config.json",
            "notes.py",
        ] {
            std::fs::write(dir.join(file), "x").unwrap();
        }
        let names = |all| -> Vec<String> {
            scan(&dir, all)
                .unwrap()
                .into_iter()
                .map(|(n, _)| n)
                .collect()
        };
        assert_eq!(names(false), ["model.safetensors", "tokenizer/vocab.json"]);
        assert_eq!(
            names(true),
            ["model.safetensors", "notes.py", "tokenizer/vocab.json"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
