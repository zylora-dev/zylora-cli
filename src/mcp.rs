//! `zy mcp`: a Model Context Protocol server on stdin and stdout, so an AI agent can use
//! Zylora with the login of the person running it.
//!
//! Each tool runs this same binary with `--output json`. That keeps one implementation of
//! every operation, with the same errors and exit codes a script gets. There is no tool to
//! delete anything, buy anything or read a secret.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::client::ApiClient;
use crate::config;

/// Protocol revisions this server speaks, newest first.
const PROTOCOLS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// Longest a tool may run; a Dockerfile build is the slow case.
const CALL_LIMIT: Duration = Duration::from_secs(35 * 60);
/// Longest tool result, so a long log does not fill the agent's context.
const MAX_RESULT: usize = 40_000;

const INSTRUCTIONS: &str = "Zylora runs GPU functions. Read a function (get_function) before calling it: \
`example_input` shows the body it accepts. invoke_function and deploy_project spend credits, so say what you are \
about to run. Failures carry a stable `code` and often a `hint`.";

/// What a tool does when called.
enum Action {
    /// Run `zy` with these arguments, optionally writing to its stdin, in this directory.
    Cli {
        args: Vec<String>,
        stdin: Option<String>,
        dir: Option<PathBuf>,
    },
    /// GPU types and their prices, which no command prints.
    Gpus,
}

struct Tool {
    name: &'static str,
    description: &'static str,
    /// Changes something or costs money; hidden with `--read-only`.
    writes: bool,
    /// `(name, description, required)`. All are strings unless the description says JSON.
    params: &'static [(&'static str, &'static str, bool)],
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "list_functions",
        description: "List your functions.",
        writes: false,
        params: &[],
    },
    Tool {
        name: "get_function",
        description: "One function's settings, endpoint and example input.",
        writes: false,
        params: &[("function", "Function name", true)],
    },
    Tool {
        name: "function_logs",
        description: "Recent runs of a function: status, duration, cost and error.",
        writes: false,
        params: &[
            ("function", "Function name", true),
            (
                "since",
                "How far back, such as 30m, 1h or 1d. Default 1h.",
                false,
            ),
            ("level", "Set to `error` to see only failed runs.", false),
        ],
    },
    Tool {
        name: "build_logs",
        description: "Build output of a function's newest deployment.",
        writes: false,
        params: &[("function", "Function name", true)],
    },
    Tool {
        name: "list_deployments",
        description: "A function's deployment history.",
        writes: false,
        params: &[("function", "Function name", true)],
    },
    Tool {
        name: "function_metrics",
        description: "Runs, errors and latency of a function.",
        writes: false,
        params: &[
            ("function", "Function name", true),
            ("period", "1h, 24h or 7d. Default 24h.", false),
        ],
    },
    Tool {
        name: "list_templates",
        description: "Built-in project templates to start from.",
        writes: false,
        params: &[],
    },
    Tool {
        name: "show_template",
        description: "A template's GPUs, parameters and example input.",
        writes: false,
        params: &[("template", "Template id, such as vllm", true)],
    },
    Tool {
        name: "list_gpus",
        description: "GPU types, their price per hour and whether they are available.",
        writes: false,
        params: &[],
    },
    Tool {
        name: "credits",
        description: "Credit balance and billing settings.",
        writes: false,
        params: &[],
    },
    Tool {
        name: "usage",
        description: "What you have spent in a period.",
        writes: false,
        params: &[("period", "current_month or last_month", false)],
    },
    Tool {
        name: "doctor",
        description: "Check the login, the project file and plan limits before deploying.",
        writes: false,
        params: &[("directory", "Absolute path of the project", false)],
    },
    Tool {
        name: "invoke_function",
        description: "Run a function and return its output. Spends credits.",
        writes: true,
        params: &[
            ("function", "Function name", true),
            ("input", "Request body as a JSON object", true),
            (
                "async",
                "Set to `true` to get a job id at once instead of waiting",
                false,
            ),
        ],
    },
    Tool {
        name: "init_project",
        description: "Write a new project into a directory from a built-in template.",
        writes: true,
        params: &[
            (
                "directory",
                "Absolute path of the directory to write into",
                true,
            ),
            ("template", "Template id", true),
            ("name", "Project name", false),
        ],
    },
    Tool {
        name: "deploy_project",
        description: "Deploy the project in a directory and wait for the build. Uploads that \
directory except .env files and what .zyloraignore lists, so check it holds no secrets. Spends credits once it runs.",
        writes: true,
        params: &[
            (
                "directory",
                "Absolute path of the project (holds zylora.toml)",
                true,
            ),
            (
                "function",
                "Which function, if the project has several",
                false,
            ),
        ],
    },
];

fn schema(tool: &Tool) -> Value {
    let properties: serde_json::Map<String, Value> = tool
        .params
        .iter()
        .map(|(name, description, _)| {
            let kind = if *name == "input" { "object" } else { "string" };
            (
                (*name).to_string(),
                json!({ "type": kind, "description": description }),
            )
        })
        .collect();
    let required: Vec<&str> = tool
        .params
        .iter()
        .filter(|(_, _, required)| *required)
        .map(|(name, _, _)| *name)
        .collect();
    json!({
        "name": tool.name,
        "description": tool.description,
        "inputSchema": { "type": "object", "properties": properties, "required": required },
        "annotations": { "readOnlyHint": !tool.writes, "destructiveHint": false },
    })
}

/// A string argument. One that begins with `-` is refused: it would be read as a flag.
fn text<'a>(args: &'a Value, name: &str) -> Result<Option<&'a str>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::String(s)) if s.starts_with('-') => {
            Err(format!("`{name}` must not start with a dash"))
        }
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("`{name}` must be a string")),
    }
}

fn required<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    text(args, name)?.ok_or_else(|| format!("`{name}` is required"))
}

fn directory(args: &Value, needed: bool) -> Result<Option<PathBuf>, String> {
    let Some(dir) = text(args, "directory")? else {
        return if needed {
            Err("`directory` is required".into())
        } else {
            Ok(None)
        };
    };
    let path = PathBuf::from(dir);
    if !path.is_absolute() || !path.is_dir() {
        return Err("`directory` must be the absolute path of an existing directory".into());
    }
    Ok(Some(path))
}

/// Turn a tool call into what to run.
fn action(name: &str, args: &Value) -> Result<Action, String> {
    let words = |list: &[&str]| list.iter().map(|w| (*w).to_string()).collect::<Vec<_>>();
    let mut stdin = None;
    let mut dir = None;
    let argv = match name {
        "list_functions" => words(&["functions", "list"]),
        "get_function" => words(&["functions", "info", required(args, "function")?]),
        "function_logs" => {
            let mut argv = words(&["logs", required(args, "function")?]);
            if let Some(since) = text(args, "since")? {
                argv.push(format!("--since={since}"));
            }
            if let Some(level) = text(args, "level")? {
                argv.push(format!("--level={level}"));
            }
            argv
        }
        "build_logs" => words(&["logs", required(args, "function")?, "--build"]),
        "list_deployments" => words(&["deployments", "list", required(args, "function")?]),
        "function_metrics" => {
            let mut argv = words(&["metrics", required(args, "function")?]);
            if let Some(period) = text(args, "period")? {
                argv.push(format!("--period={period}"));
            }
            argv
        }
        "list_templates" => words(&["templates", "list"]),
        "show_template" => words(&["templates", "show", required(args, "template")?]),
        "list_gpus" => return Ok(Action::Gpus),
        "credits" => words(&["billing", "status"]),
        "usage" => {
            let mut argv = words(&["billing", "usage"]);
            if let Some(period) = text(args, "period")? {
                argv.push(format!("--period={period}"));
            }
            argv
        }
        "doctor" => {
            dir = directory(args, false)?;
            words(&["doctor"])
        }
        "invoke_function" => {
            let input = args
                .get("input")
                .filter(|v| v.is_object())
                .ok_or("`input` must be a JSON object")?;
            // Through stdin: a large body would not fit on a command line.
            stdin = Some(input.to_string());
            let mut argv = words(&["invoke", required(args, "function")?]);
            if text(args, "async")? == Some("true") {
                argv.push("--async".into());
            }
            argv
        }
        "init_project" => {
            dir = directory(args, true)?;
            let mut argv = words(&["init"]);
            argv.push(format!("--template={}", required(args, "template")?));
            if let Some(name) = text(args, "name")? {
                argv.push(format!("--name={name}"));
            }
            argv
        }
        "deploy_project" => {
            dir = directory(args, true)?;
            if !dir
                .as_ref()
                .is_some_and(|d| d.join("zylora.toml").is_file())
            {
                return Err("No zylora.toml in that directory".into());
            }
            let mut argv = words(&["deploy"]);
            if let Some(function) = text(args, "function")? {
                argv.push(format!("--function={function}"));
            }
            argv
        }
        _ => return Err(format!("Unknown tool: {name}")),
    };
    Ok(Action::Cli {
        args: argv,
        stdin,
        dir,
    })
}

/// Keep the end of a long text: the newest log lines and the error are there.
fn tail(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.len() <= max {
        return text.to_string();
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("[earlier output cut]\n{}", &text[start..])
}

fn outcome(text: String, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

async fn run_cli(args: Vec<String>, input: Option<String>, dir: Option<PathBuf>) -> Result<Value> {
    let exe = std::env::current_exe().context("cannot find the zy executable")?;
    let mut command = Command::new(exe);
    command
        .args(["--output", "json", "--no-color"])
        .args(&args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let mut child = command.spawn().context("could not run zy")?;
    if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) {
        pipe.write_all(input.as_bytes()).await?;
    }
    let output = tokio::time::timeout(CALL_LIMIT, child.wait_with_output())
        .await
        .context("the command took too long")??;

    let stdout = String::from_utf8_lossy(&output.stdout);
    if output.status.success() {
        let shown = if stdout.trim().is_empty() {
            "Done.".to_string()
        } else {
            tail(&stdout, MAX_RESULT)
        };
        return Ok(outcome(shown, false));
    }
    // The error is on stderr, after any progress; a failed build also has a result on stdout.
    let stderr = String::from_utf8_lossy(&output.stderr);
    Ok(outcome(
        tail(&format!("{stdout}\n{stderr}"), MAX_RESULT),
        true,
    ))
}

async fn gpus() -> Result<Value> {
    let client = ApiClient::new(config::require_token()?)?;
    let gpus: Value = client.get("/v1/gpus").await?;
    Ok(outcome(gpus.to_string(), false))
}

async fn call(action: Action) -> Value {
    let result = match action {
        Action::Cli { args, stdin, dir } => run_cli(args, stdin, dir).await,
        Action::Gpus => gpus().await,
    };
    result.unwrap_or_else(|error| outcome(crate::contract::error_value(&error).to_string(), true))
}

fn reply(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn failure(id: &Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// What to do with one message: answer now, run a tool and answer later, or stay quiet.
enum Step {
    Reply(Value),
    Call(Value, Action),
    Cancel(Value),
    Nothing,
}

fn step(message: &Value, read_only: bool) -> Step {
    let method = message.get("method").and_then(Value::as_str);
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let Some(id) = message.get("id").cloned() else {
        // A notification gets no answer.
        return match method {
            Some("notifications/cancelled") => Step::Cancel(params["requestId"].clone()),
            _ => Step::Nothing,
        };
    };
    let offered = TOOLS.iter().filter(|t| !(read_only && t.writes));
    match method {
        Some("initialize") => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let protocol = PROTOCOLS
                .iter()
                .find(|p| **p == asked)
                .unwrap_or(&PROTOCOLS[0]);
            Step::Reply(reply(
                &id,
                json!({
                    "protocolVersion": protocol,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "zylora", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS,
                }),
            ))
        }
        Some("ping") => Step::Reply(reply(&id, json!({}))),
        Some("tools/list") => Step::Reply(reply(
            &id,
            json!({ "tools": offered.map(schema).collect::<Vec<_>>() }),
        )),
        Some("tools/call") => {
            let name = params["name"].as_str().unwrap_or_default();
            if !offered.into_iter().any(|t| t.name == name) {
                return Step::Reply(failure(&id, -32602, &format!("Unknown tool: {name}")));
            }
            match action(name, &params["arguments"]) {
                Ok(action) => Step::Call(id, action),
                // Bad arguments are a tool result, so the agent can read why and retry.
                Err(why) => Step::Reply(reply(&id, outcome(why, true))),
            }
        }
        // A response to something we did not ask is ignored.
        None => Step::Nothing,
        Some(_) => Step::Reply(failure(&id, -32601, "Method not found")),
    }
}

/// Serve until stdin closes.
pub async fn serve(read_only: bool) -> Result<()> {
    let (send, mut outgoing) = mpsc::unbounded_channel::<Value>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(message) = outgoing.recv().await {
            let line = format!("{message}\n");
            if stdout.write_all(line.as_bytes()).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    });

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut running: HashMap<String, AbortHandle> = HashMap::new();
    let mut tasks = tokio::task::JoinSet::new();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            send.send(failure(&Value::Null, -32700, "Parse error"))?;
            continue;
        };
        running.retain(|_, task| !task.is_finished());
        match step(&message, read_only) {
            Step::Reply(answer) => send.send(answer)?,
            // Run beside the read loop, so pings and cancellations still get through.
            Step::Call(id, action) => {
                let send = send.clone();
                let key = id.to_string();
                let task = tasks.spawn(async move {
                    let result = call(action).await;
                    // Fails only when the client has gone.
                    let _ = send.send(reply(&id, result));
                });
                running.insert(key, task);
            }
            Step::Cancel(id) => {
                if let Some(task) = running.remove(&id.to_string()) {
                    task.abort();
                }
            }
            Step::Nothing => {}
        }
    }

    // stdin closed: finish what was started, then flush.
    while tasks.join_next().await.is_some() {}
    drop(send);
    writer.await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
    }

    fn answer(message: &Value, read_only: bool) -> Value {
        match step(message, read_only) {
            Step::Reply(value) => value,
            _ => panic!("expected an immediate answer"),
        }
    }

    fn names(read_only: bool) -> Vec<String> {
        let list = answer(&request("tools/list", json!({})), read_only);
        list["result"]["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["name"].as_str().map(String::from))
            .collect()
    }

    #[test]
    fn read_only_hides_and_refuses_tools_that_change_things() {
        for name in ["invoke_function", "deploy_project", "init_project"] {
            assert!(names(false).iter().any(|n| n == name));
            assert!(!names(true).iter().any(|n| n == name));
            let call = request("tools/call", json!({ "name": name, "arguments": {} }));
            assert_eq!(answer(&call, true)["error"]["code"], -32602);
        }
    }

    #[test]
    fn nothing_deletes_or_buys() {
        for name in names(false) {
            for word in ["delete", "remove", "buy", "topup", "secret", "cancel"] {
                assert!(!name.contains(word), "{name}");
            }
        }
    }

    #[test]
    fn a_value_cannot_become_a_flag() {
        for bad in ["--yes", "-y"] {
            assert!(action("get_function", &json!({ "function": bad })).is_err());
            assert!(action("usage", &json!({ "period": bad })).is_err());
        }
    }

    #[test]
    fn input_goes_to_stdin_and_must_be_an_object() {
        let Ok(Action::Cli { args, stdin, .. }) = action(
            "invoke_function",
            &json!({ "function": "hello", "input": { "name": "world" } }),
        ) else {
            panic!("expected a command");
        };
        assert_eq!(args, ["invoke", "hello"]);
        assert_eq!(stdin.as_deref(), Some(r#"{"name":"world"}"#));
        assert!(action("invoke_function", &json!({ "function": "a", "input": "x" })).is_err());
    }

    #[test]
    fn handshake_and_notifications() {
        let hello = answer(
            &request("initialize", json!({ "protocolVersion": "2025-06-18" })),
            false,
        );
        assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
        let newer = answer(
            &request("initialize", json!({ "protocolVersion": "2099-01-01" })),
            false,
        );
        assert_eq!(newer["result"]["protocolVersion"], PROTOCOLS[0]);
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(matches!(step(&note, false), Step::Nothing));
        let unknown = answer(&request("resources/list", json!({})), false);
        assert_eq!(unknown["error"]["code"], -32601);
    }

    #[test]
    fn long_output_keeps_the_end() {
        let cut = tail(&format!("{}é END", "x".repeat(100)), 6);
        assert!(cut.ends_with("END") && cut.starts_with("[earlier"));
    }
}
