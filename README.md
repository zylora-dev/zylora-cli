# zy, the Zylora CLI

Deploy Python functions and containers to serverless GPUs from your terminal.

## Install

Download the archive for your platform from the [releases page](https://github.com/zylora-dev/zylora-cli/releases), unpack it and put `zy` on your `PATH`.

- Linux: x86_64 and aarch64
- Windows: x86_64
- macOS: x86_64 (Apple Silicon runs it through Rosetta)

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
| `zy invoke` / `zy logs` | Run a function and read its logs |
| `zy functions`, `zy deployments` | Manage functions, roll back |
| `zy billing` | Credits and usage |
| `zy reservations` | Reserved GPUs |
| `zy secrets` | Secrets your functions read |
| `zy doctor` | Check your login, project file and plan limits |

`zy <command> --help` lists every option.

Guides and the full command reference are at [docs.zylora.dev](https://docs.zylora.dev/docs/cli). Changes per release are in [CHANGELOG.md](CHANGELOG.md).

## In CI

Set `ZYLORA_TOKEN` to your token and pass `--yes` to skip confirmation prompts.

## License

MIT
