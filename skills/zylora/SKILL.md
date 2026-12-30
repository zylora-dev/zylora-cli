---
name: zylora
description: Deploy and run Python functions, containers and AI models on Zylora serverless GPUs with the `zy` CLI. Use when a project has a zylora.toml, or the user wants to deploy to Zylora, call a Zylora function, read its logs, or check GPU spend.
---

# Zylora with the `zy` CLI

Runs cost money. Deploying, invoking, keeping GPUs warm and reserving GPUs all spend the user's credits.

## Before you start

1. `zy --version` must be 0.8.0 or newer. Releases: https://github.com/zylora-dev/zylora-cli/releases
2. Credentials come from `ZYLORA_API_KEY`. Do not run `zy login`: it needs a person at a browser. Never print the key or write it to a file.
3. Pass `--output json`. Results are on stdout, progress on stderr, and errors are JSON on stderr with `code`, `message`, `hint` and `exit_code`.

## The loop

```sh
zy templates list --output json
zy init --template hello --name my-fn        # only in an empty or new project
zy doctor --output json                       # fix every "fail" before deploying
zy deploy --output json                       # waits; exits 8 if the build fails
zy invoke my-fn --input '{"name": "world"}' --output json
zy logs my-fn --since 1h --output json        # recent runs, with their ids
zy logs my-fn --run <id> --output json       # one run: output, error and what it printed
```

A first call starts a GPU and can take minutes. For long work use `zy invoke my-fn --async --input '...'`, which returns a `job_id`.

## Exit codes

| Code | Meaning | What to do |
|---|---|---|
| 0 | Success | |
| 2 | Wrong usage | Read `zy <command> --help` |
| 3 | Not signed in, or the key lacks permission | Ask the user for a suitable key |
| 4 | Not found | List first: `zy functions list` |
| 5 | Rejected as invalid | Fix what `message` names |
| 6 | Credits, spend cap or plan limit | Stop and tell the user. Do not work around it |
| 7 | No capacity or rate limited | Wait, then retry at most twice |
| 8 | The function, build or container failed | Read `zy logs my-fn --run <id>`, or `zy logs my-fn --build` for a Dockerfile |
| 9 | Network | Check connectivity, then retry |

## Ask the user first

Never do these without the user asking for that exact thing: `zy functions delete`, `zy secrets delete`,
`zy reservations create|update|cancel`, raising `min_instances` or `max_instances`, `zy models promote`,
`zy models delete`.
`--yes` answers the confirmation for you, so add it only after the user has agreed.

## zylora.toml

```toml
[project]
name = "my-fn"

[functions.my-fn]
entry_point = "main:handler"   # a Python function taking the request body
gpu_type = "l4"
timeout_seconds = 300
min_instances = 0              # above 0 is billed while idle
max_instances = 1

[functions.my-fn.example]      # a request the function accepts
name = "world"
```

For an existing image set `mode = "container"`, `image`, `port` and `invoke_path`; for your own Dockerfile set `mode = "dockerfile"`.
Both need a paid plan.
Model weights: `zy models push ./dir --name my-model`, then `model = "my-model"` in the function; the files are in `/models`. Secrets: `zy secrets set NAME` (value on stdin). Secrets arrive as environment variables: function and Dockerfile deployments get all of them unless `secrets = [...]` narrows it; container deployments get only the listed ones. With several functions, pass `--function`. Functions run on Python 3.12, and function deploys have no build output. `.env` files are not uploaded by `zy deploy`; do not add `--include-env-files` unless the user asks.

Full reference: https://docs.zylora.dev/llms.txt
