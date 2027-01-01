# zy, the Zylora CLI

Deploy Python functions and containers to serverless GPUs from your terminal.

## Install

macOS and Linux:

```sh
curl -fsSL https://zylora.dev/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://zylora.dev/install.ps1 | iex
```

With Rust installed, `cargo install zy-cli` also works (the binary is `zy`). Or download an archive from the [releases page](https://github.com/zylora-dev/zylora-cli/releases).

## Quick start

```sh
zy login
zy init --template hello --name my-first-function
zy deploy
zy invoke my-first-function --input '{"name": "world"}'
```

## Commands

| Command | What it does |
|---|---|
| `zy templates list` | Browse built-in project templates |
| `zy init` | Create a project, optionally from a template |
| `zy deploy` | Deploy the current project |
| `zy invoke` / `zy logs` | Run a function and read its runs. `zy logs NAME --run ID` shows what one run printed |
| `zy functions`, `zy deployments` | Manage functions, choose a region, roll back |
| `zy models` | Upload models, split traffic between versions |
| `zy billing` | Credits and usage |
| `zy publish` | Publish a function as an API, and call published APIs |
| `zy reservations` | Reserved GPUs |
| `zy secrets` | Secrets your functions read |
| `zy registry` | Saved logins for private container registries (`add`, `rotate`, `list`, `remove`). Set `registry_credential = "name"` next to `image` in `zylora.toml` for a private image. The token is read from a hidden prompt or stdin, never from an argument. |
| `zy gpus` | GPU types with prices and availability |
| `zy instances` | The GPUs your functions use right now |
| `zy jobs get FUNCTION JOB_ID --wait` | Result of a run started with `zy invoke --async` |
| `zy api GET /v1/functions` | One authenticated API request, printed as JSON |
| `zy agent` | A guide for AI coding agents: auth, JSON output, exit codes, flows |
| `zy completions powershell` | Shell completion script (bash, zsh, fish, powershell, elvish) |
| `zy doctor` | Check your login, project file and plan limits |

`zy <command> --help` lists every option.

## zylora.toml

A project with more than one function needs `zy deploy --function NAME`. What `[defaults]` sets applies to every function that does not set it.

`secrets = ["HF_TOKEN"]` limits a function to those secrets. Without it, a function or Dockerfile deployment reads all your secrets, and a container deployment reads none. Secrets arrive as environment variables when an instance starts. Functions run on Python 3.12.

`.zyloraignore` follows `.gitignore` rules. The project folder is the one holding `zylora.toml`, wherever in it you run `zy deploy`.

`zy deploy` leaves `.env` files (`.env`, `.env.*`, `*.env`, except `.example`, `.sample` and `.template`) out of the upload, because they usually hold secrets. Use `zy secrets set` or `[env]` in `zylora.toml`, or pass `--include-env-files`.

Guides and the full command reference are at [docs.zylora.dev](https://docs.zylora.dev/docs/cli). Changes per release are in [CHANGELOG.md](CHANGELOG.md).

## Models

```sh
zy models push ./my-model --name llama      # uploads only what is not stored yet
zy models promote llama:v2 --traffic 10     # 10% of new runs, the rest stays
zy models download llama:v2 --dir ./copy
```

Name the model in `zylora.toml` (`model = "llama"`, or `"llama:v2"` to pin) and deploy: the files are in `/models` when your function starts. `push` takes weights with their config and tokenizer files (`--all` takes everything) and never takes hidden or `.env` files. Deleting a model needs `zy login` or a full-access API key.

## Scripts, CI and AI agents

Set `ZYLORA_API_KEY` to an API key. `zy login` needs a browser, so it is not used here. A key is taken from `ZYLORA_TOKEN` first, then `ZYLORA_API_KEY`, then your `zy login`.

- `--output json` (or `yaml`): results go to stdout as data; progress and build logs go to stderr.
- Errors go to stderr. With `--output json` they look like `{"error":{"code","message","status","hint","request_id","exit_code"}}`.
- Nothing waits for an answer without a terminal. Commands that ask for confirmation fail unless you pass `--yes`.

| Exit code | Meaning |
|---|---|
| 0 | Success |
| 1 | Other error |
| 2 | Wrong usage, including a missing `--yes` |
| 3 | Not signed in, or the key is not allowed to do this |
| 4 | Not found |
| 5 | The request was rejected as invalid or conflicting |
| 6 | Credits, spend cap or plan limit |
| 7 | Capacity or rate limit: try again later |
| 8 | Your function, build or container failed |
| 9 | Could not reach the API |

`skills/zylora/SKILL.md` teaches a coding agent how to use `zy`; copy the `skills/zylora` folder into the agent's skills directory.

### MCP server

`zy mcp` serves the [Model Context Protocol](https://modelcontextprotocol.io) on stdin and stdout, using your CLI login (or `ZYLORA_API_KEY`). Add it to your agent's MCP configuration:

```json
{ "mcpServers": { "zylora": { "command": "zy", "args": ["mcp"] } } }
```

It can list and read functions, runs, build logs, metrics, templates, GPU prices and credits, call a function, start a project from a template and deploy it. `zy mcp --read-only` offers only the tools that read. No tool deletes, buys or reads secrets.

## Example request

Add one to `zylora.toml` and the dashboard shows it next to the invoke snippets:

```toml
[functions.my-first-function.example]
name = "world"
```

## License

MIT
