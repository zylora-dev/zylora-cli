# Changelog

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
