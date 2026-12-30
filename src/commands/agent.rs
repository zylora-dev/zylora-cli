//! `zy agent`: a guide written for AI coding agents, printed to stdout. An agent can run it once
//! and know how to drive the CLI without reading the website.

pub fn run() {
    print!("{GUIDE}");
}

const GUIDE: &str = r#"# Using the Zylora CLI (`zy`) from an AI agent

Zylora runs Python functions and containers on serverless GPUs, billed per second, scaling to zero.

## Authenticate
- Interactive: `zy login` (opens a browser; a person must do this once).
- Non-interactive: set `ZYLORA_API_KEY` (create a key in the dashboard under Settings > API keys).
- Check with `zy whoami`, and `zy doctor` before deploying.

## Make output easy to parse
- Add `--output json` (or `yaml`) to any command. Lists print the API objects as an array.
- Add `-y` so nothing waits for a confirmation. Without a terminal, prompts are never shown.
- Errors in JSON mode are one object on stderr: `{"error":{"code","message","exit_code",...}}`.

## Exit codes
1 general, 2 usage, 3 not signed in, 4 not found, 5 invalid input, 6 payment or plan limit,
7 try again later (busy), 8 the function itself failed, 9 network.

## Everyday flow
```
zy templates list                      # ready-made projects (vLLM, llama.cpp, Whisper, embeddings, PyTorch)
zy init --template hello --name my-fn  # writes zylora.toml and main.py
zy deploy                              # uploads and builds; free until a run uses a GPU
zy invoke my-fn --input '{"name":"x"}' # run it and print the result
zy invoke my-fn --async --input '{}'   # returns a job id
zy jobs get my-fn <job-id> --wait      # poll an async run
zy logs my-fn                          # recent runs
zy logs my-fn --run <id>               # one run: output, error, what it printed
zy functions list | info <name> | region <name> | delete <name>
zy deployments list <name>             # versions; `zy deployments rollback <name> --to 3`
zy metrics <name>                      # runs, error rate, latency, cost
zy gpus                                # GPU types, prices, availability
zy instances                           # GPUs running now
zy secrets set NAME VALUE              # environment variables in functions; containers must list them in `secrets`
zy billing status | usage              # credits and spend
zy models push ./dir --name m          # versioned model files, mounted into functions
```

## Rules worth knowing
- A function is configured in `zylora.toml`; `zy doctor` checks it against your plan.
- With several functions in one project, pass `zy deploy --function <name>`.
- GPUs available depend on the plan. `zy gpus` shows prices; a 403 from deploy says what the plan lacks.
- On a busy pool a run can be refused with exit code 7 and is not billed. Retry after a minute.
- Never print or store secret values. `zy secrets list` shows names only.
- `zy api GET /v1/functions` makes any authenticated API request and prints the JSON.

## Give an agent tools instead of shell access
`zy mcp` serves Zylora over the Model Context Protocol on stdin and stdout.
Add `--read-only` to offer only tools that read. Example for an MCP client config:
`{"command": "zy", "args": ["mcp", "--read-only"]}`

Docs: https://docs.zylora.dev  |  API: https://docs.zylora.dev/api
"#;
