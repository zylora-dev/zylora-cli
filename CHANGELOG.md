# Changelog

## 0.10.0 (2027-01-02)

- `zy functions region NAME --set` now takes one country (`usa`, `ca`, `cz`, `fr`, `is`, `nl`, `no`, `ro`, `se`, `au`, `in`, `jp`) as well as a continent.
- Templates suggest newer models: `vllm` starts with Qwen 3.5 and now runs vLLM 0.36.0.

## 0.9.1 (2027-01-02)

- `zy gpus` shows the memory of the new `a40`, `rtx_a6000` and `rtx_pro_6000` GPUs.

## 0.9.0 (2027-01-01)

New:

- `zy publish`: publish a deployed function as an API (`submit`), manage your listings (`list`, `withdraw`, `warm`), find and call published APIs (`search`, `call`, `job`). Publishing is opening in stages; until your account is invited these answer "not found".

## 0.8.1 (2026-12-31)

- Fixed: `zy models list` and `zy models versions` with `--output json` or `yaml` print the API's objects (sizes in bytes), not the table's text.
- Fixed: `zy billing budget` exits 2 (wrong usage), not 1.

## 0.8.0 (2026-12-31)

Fixes from a full test of the CLI against the live service.

Changed, check your scripts:

- `zy deploy` with more than one function in `zylora.toml` now needs `--function`; it used to pick one at random.
- `zy jobs get` of a failed run exits 8. `zy api` exits with the same codes as other commands.
- Wrong usage exits 2 and a missing model, secret, registry login or template exits 4.

Fixed:

- `zylora.toml` settings were dropped by `zy deploy`: `max_instances`, `concurrency`, `secrets`, `requirements_file` and `[defaults]` are now applied. `gpu_count` above 1 is refused, and a Python version other than 3.12 is warned about.
- `.zyloraignore` matched prefixes, so `build/` also left out `builder.py`. It now follows `.gitignore` rules, and `--include-env-files` sends `.env` files even when the ignore file lists them.
- Deploying from a subfolder uploads the whole project, not only that folder.
- `zy init` wrote a `zylora.toml` that did not parse for names with accents, quotes or other scripts.
- `zy doctor` reports an unverified account, unsupported settings and missing secrets, and says why `zylora.toml` does not parse.
- `zy models download` retries, over IPv4 if need be.
- With `--output json`, mistakes in the command line are reported as JSON.
- `zy logs --since` and `--level` refuse values they do not understand.
- Names with `/` or `..` are refused instead of being put into the URL.
- A connection that cannot be opened gives up after 20 seconds.

New:

- `zy logs FUNCTION --run ID`: one run's output, error and printed lines. `zy logs` shows full run ids.

## 0.7.1 (2026-12-30)

- Fixed: the Linux x86_64 binary needed glibc 2.39, so it did not start on Ubuntu 22.04, Debian 12 and many Docker and CI images.
- New native build for Apple Silicon.
- New one-line install: `curl -fsSL https://zylora.dev/install.sh | sh`, or on Windows `irm https://zylora.dev/install.ps1 | iex`.

## 0.7.0 (2026-12-19)

Most list and info commands were broken against the live API; this release fixes them and adds a few commands.

- Fixed: `zy functions list`, `zy functions info`, `zy deployments list`, `zy metrics`, `zy secrets list`, `zy registry list` failed to read the API's response. `zy billing usage` failed with a 400 because timestamps were not URL-encoded. `zy secrets delete` used the name where the API wants an ID. The MCP tools `list_functions` and `get_function` hit the same bug.
- Fixed: a connection that fails (for example a flaky IPv6 route) is retried over IPv4. This now covers `zy deploy` uploads and build logs too.
- `--output json|yaml` on list commands now prints the API's own objects, with every field.
- Status words are coloured, times read "3m ago", and functions show the same status as the dashboard (Running, Ready, Scaled to zero, Deploy failed).
- `zy metrics` reports all runs of the function (the API has no time window); `--period` is ignored.
- Removed `zy org`: organizations are not available yet, and the route did not exist.
- New `zy gpus`: GPU types with prices and availability.
- New `zy instances`: the GPUs your functions use right now.
- New `zy jobs get FUNCTION JOB_ID [--wait]`: check a run started with `zy invoke --async`.
- New `zy api METHOD /v1/PATH [--data JSON]`: one authenticated request, printed as JSON.
- New `zy agent`: a guide for AI coding agents (auth, JSON output, exit codes, common flows).
- New `zy completions SHELL`: shell completion scripts.

## 0.6.0 (2026-12-19)

- New `zy functions region NAME [--set auto|us|eu|asia] [--mode prefer|only]`: show or choose where a function runs. Needs a paid plan or purchased credit. `prefer` uses the region first and then anywhere; `only` never leaves it.
- New `pytorch` template with a version picker (`--set torch_version=2.7.1`).
- Template parameters can list preset choices (the `vllm` template now offers Qwen, DeepSeek R1 distill, Phi and SmolLM models). Any other value still works with `--set`.

## 0.5.0 (2026-12-19)

- New `zy registry add | rotate | list | remove`: saved logins for private container registries. The token is read from a hidden prompt or stdin, never from an argument, and is never shown again.
- `registry_credential = "name"` in `zylora.toml` (container mode) deploys an image from a private registry. The platform copies it into its own registry first, so the login never reaches a GPU machine.

## 0.4.1 (unreleased)

- `zy deploy` no longer uploads `.env` files (`.env`, `.env.*`, `*.env`; example files still go). It lists what it left out. `--include-env-files` restores the old behaviour.
- `zy models` works: `push` (large files in parts), `list`, `versions`, `promote --traffic`, `download --dir`, `delete`. Before, it called routes that did not exist.
- `model = "name"` or `"name:v2"` in `zylora.toml` puts a model's files in `/models`.

## 0.4.0

- New `zy mcp`: a local MCP server so an AI agent can use your functions; `--read-only` for tools that only read.
- Exit codes now say what went wrong (see the README). Before, every failure exited 1.
- `--output json|yaml` covers errors, `doctor`, `logs` and every command that changes something; progress goes to stderr.
- Without a terminal, confirmation prompts fail and ask for `--yes`. Before, they printed "Cancelled" and exited 0.
- A failed deployment now exits with code 8.
- `zy invoke --stream` prints the function's output instead of raw events, and fails when the run fails.
- `zy invoke --async` (`--is-async` still works).
- `[functions.<name>.example]` in `zylora.toml` sets the example request the dashboard shows; templates include one.

## 0.3.2 (2026-12-16)

- `zy reservations attach` and `detach`: run a function on reserved GPUs.

## 0.3.1 (2026-12-16)

- New `image` template: image generation with Stable Diffusion XL.

## 0.3.0 (2026-12-16)

- Built-in templates: `zy templates list|show` and `zy init --template` (`hello`, `whisper`, `llama-cpp`, `vllm`, `embeddings`).
- Reserved GPUs: `zy reservations list|create|update|cancel`.

## 0.2.0 (2026-12-16)

- `zy init` defaults to the L4 GPU, which every plan includes.
- Container and Dockerfile modes in `zy init` and `zy deploy`; deploy waits and shows build output.
- `zy doctor`, error codes with hints, and `zy logs` showing real runs.
- `ZYLORA_API_KEY` is accepted for CI.
- No Apple Silicon build: the Intel build runs through Rosetta.

## 0.1.1 (2026-12-15)

- Maintenance release.
